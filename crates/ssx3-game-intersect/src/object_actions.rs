//! Small actions on the modifier and animation objects, native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-object-actions`): the spline modifier's speed
//! (`SplineModifier_SetSpeed`), the texture flip modifier's frame (`TexFlipModifier_SetFrame`,
//! `TexFlipModifier_ApplyFrame`), the animation object's end script
//! (`AnimObject_FireEndScript`) and the move node's matrix at an index (`ModObj_GetMatrixAt`).
//!
//! The spline modifier is typed (`transform_modifiers::SplineModifier`: the speed is its
//! `velocity`); the other objects stay in guest RAM where the register-level code still reads
//! them, through the named offsets below. Every field the old bodies read is read where they read it: the flip
//! modifier's loop reads the count, the owner, its list, the item, the item's table and the frame
//! again in every round (a store of the previous round can land on any of them), the end script's
//! list is read before the call and again after it, the matrix table after the (optional) call.
//!
//! The speed's scale is the word at `gp - 0x2a60`, read at every call (a patched word is
//! honoured; no rate conversion of its own). The frame passed to `TexFlipModifier_SetFrame` is
//! compared whole (the
//! old body compares the 64-bit register against the sign-extended count, so a frame with its
//! upper half set is "less" or "more" as a 64-bit value); only its low word is stored. The
//! matrix function's index is used by its low word. `AnimObject_FireEndScript` answers 0 or 1;
//! `ModObj_GetMatrixAt` answers the sign-extended 32-bit address.
//!
//! Not reproduced on purpose: cycle charges and the event check the old loop makes on every
//! round, the old frames and the saved registers, the `v0`, `f0` and `f12` leftovers (`v0` of the
//! void functions, `f0`/`f12` of the speed setter), the stale `a1`..`a3` the old bodies leave for
//! callees that take fewer arguments (the table below).
//!
//! The callees by address and what each reads (the generated twins of the callees; the slot-51
//! implementers read `a0` only):
//!
//! | callee | address | reads |
//! |---|---|---|
//! | `TexFlipModifier_ApplyFrame(this)` | 0x35f3a8 | `a0` (writes `a1`..`a3` before it reads them) |
//! | `WScriptMan_RunObjScript5Hook(list)` | 0x2d1ac8 | `a0` (moves it to `a1`, loads `a0` from `gp + 0xce8`, calls 0x30a688, which sets `a2 = 5` and reads `a0`/`a1` only; the stale `a2`/`a3` reach 0x3a6b78, which writes `a3 = 0xc` before any read and never reads `a2`) |
//! | slot 51 of the base v-table, `AnimObject_v51(this)` | 0x34dc90 | `a0` |
//! | slot 51, `ModObj_v51(this)` | 0x360dd8 | `a0` |
//! | slot 51, `Floating_v51(this)` | 0x361858 | `a0` |
//! | slot 51, `GameProcess_PostUpdate(this)` | 0x360728 | `a0` |
//!
//! The matrix function sets `a1 = base` before the v-table call (the compiler's intermediate); it
//! is passed on, the four implementers ignore it. `a2`/`a3` are what the caller left: not passed.
//!
//! The boundary tests' fixture and journal words live in `DATA + 0x7_0000 ..= DATA + 0x7_5fff`;
//! the fakes' gate is the word at `DATA + 0x8340` (magic `0x5e0a_0034`).

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::transform_modifiers::with_spline_modifier;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_flags, node_instance, read_anim_node};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `TexFlipModifier_ApplyFrame(this)`.
const TEX_FLIP_APPLY_FRAME: u32 = 0x0035_f3a8;
/// `WScriptMan_RunObjScript5Hook(list)`: runs the end script of the object's list.
const WSCRIPT_RUN_OBJ_SCRIPT5_HOOK: u32 = 0x002d_1ac8;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The speed's scale (`gp - 0x2a60`).
const GP_SPEED_SCALE: u32 = 0x2a60;
/// The flip modifier: the current frame, its owner, the number of flipped items, the number of
/// frames, and the halfword outputs (`FLIP_OUT`, `FLIP_OUT_STRIDE` apart).
const FLIP_FRAME: u32 = 0x14;
const FLIP_OWNER: u32 = 0x18;
const FLIP_ITEMS: u32 = 0x1c;
const FLIP_FRAMES: u32 = 0x20;
const FLIP_OUT: u32 = 0x48;
const FLIP_OUT_STRIDE: u32 = 0x14;
/// The owner's item list, the list's items (a word per item behind a word), the item's table of
/// frames (`ITEM_TABLE`) and the table's entries (a halfword every 4 bytes behind a word).
const OWNER_LIST: u32 = 0x94;
const LIST_ITEMS: u32 = 4;
const ITEM_TABLE: u32 = 0x10;
const TABLE_ENTRIES: u32 = 4;
/// The animation object's link node (`this + 0x14`), the link's list pointer (`link + 0x18`: the
/// word at `this + 0x2c`) and the list's head word.
const ANIM_LINK: u32 = 0x14;
#[cfg(test)]
const ANIM_SCRIPT_LIST: u32 = 0x2c;
const LIST_HEAD: u32 = 0xc;
/// The move node: its base sub-object (`this + 0x14`), the base's v-table word (`this + 0x20`),
/// the flags halfword (bit 0: ask the base first; `NodePart::flags` of the base), the matrix table; and slot 51 of the base's
/// v-table (a halfword `this` adjustment, then the method at +4; 8 bytes per slot).
const MOD_BASE: u32 = 0x14;
const MOD_BASE_VTABLE: u32 = 0x20;
#[cfg(test)]
const MOD_FLAGS: u32 = 0x26;
#[cfg(test)]
const MOD_MATRICES: u32 = 0x44;
const VTABLE_SLOT_51: u32 = 0x198;
const MATRIX_SHIFT: u32 = 6;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Spline modifier. --------------------------------------------------------------------------

/// `SplineModifier_SetSpeed(this; f12 = speed)`: the speed times the scale (the `.sdata` word at
/// `gp - 0x2a60`), stored as the modifier's `velocity` (+0x48).
pub fn spline_modifier_set_speed(c: &mut Cpu, this: u32, speed: FpuF32) {
    let gp = c.g[GP][0] as u32;
    let scale = FpuF32(rd32(c, gp.wrapping_sub(GP_SPEED_SCALE)));
    let velocity = (speed * scale).to_f32();
    with_spline_modifier(c, this, |m| m.velocity = velocity);
}

// --- Texture flip modifier. --------------------------------------------------------------------

/// `TexFlipModifier_SetFrame(this, frame)`: the frame, or the last one (`frames - 1`) when the
/// whole `frame` is not below the number of frames; then the new frame is applied.
pub fn tex_flip_modifier_set_frame(c: &mut Cpu, this: u64, frame: i64) -> R<()> {
    let this32 = this as u32;
    let frames = rd32(c, at(this32, FLIP_FRAMES)) as i32;
    let current = if frame < frames as i64 {
        frame as u32
    } else {
        frames.wrapping_sub(1) as u32
    };
    wr32(c, at(this32, FLIP_FRAME), current);
    call64(c, TEX_FLIP_APPLY_FRAME, [this, 0, 0, 0])?;
    Ok(())
}

/// `TexFlipModifier_ApplyFrame(this)`: for each flipped item, the halfword of the item's table at
/// the current frame goes to the item's output; an item without a table is left as it is.
pub fn tex_flip_modifier_apply_frame(c: &mut Cpu, this: u32) {
    let mut items = rd32(c, at(this, FLIP_ITEMS)) as i32;
    if items <= 0 {
        return;
    }
    let mut i: i32 = 0;
    let mut out = at(this, FLIP_OUT);
    loop {
        let owner = rd32(c, at(this, FLIP_OWNER));
        let list = rd32(c, at(owner, OWNER_LIST));
        let item = rd32(c, at(at(list, (i as u32) << 2), LIST_ITEMS));
        let table = rd32(c, at(item, ITEM_TABLE));
        if table != 0 {
            let frame = rd32(c, at(this, FLIP_FRAME));
            let entry = c.lhu(at(at(table, frame << 2), TABLE_ENTRIES));
            c.sh(out, entry);
        }
        items = rd32(c, at(this, FLIP_ITEMS)) as i32;
        i = i.wrapping_add(1);
        out = at(out, FLIP_OUT_STRIDE);
        if i >= items {
            return;
        }
    }
}

// --- Animation object. -------------------------------------------------------------------------

/// `AnimObject_FireEndScript(this)`: the end script of the object's list (the list pointer is
/// passed sign-extended); 1 if the list's head is the object's link afterwards, else 0.
pub fn anim_object_fire_end_script(c: &mut Cpu, this: u32) -> R<u32> {
    let link = at(this, ANIM_LINK);
    let list = node_instance(c, link);
    call64(c, WSCRIPT_RUN_OBJ_SCRIPT5_HOOK, [sx(list), 0, 0, 0])?;
    let list = node_instance(c, link);
    let head = rd32(c, at(list, LIST_HEAD));
    Ok((head == link) as u32)
}

// --- Move node. --------------------------------------------------------------------------------

/// `ModObj_GetMatrixAt(this, index)`: with flag bit 0, the base's slot 51 is called first (with
/// the base adjusted by the slot's halfword); then the address of the `index`th 64-byte matrix
/// of the matrix table (read after the call).
pub fn mod_obj_get_matrix_at(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let base = at(this, MOD_BASE);
    let flags = node_flags(c, base);
    if flags & 1 != 0 {
        let vtable = rd32(c, at(this, MOD_BASE_VTABLE));
        let adjust = c.lh(at(vtable, VTABLE_SLOT_51)) as u32;
        let method = rd32(c, at(vtable, VTABLE_SLOT_51 + 4));
        call64(c, method, [sx(at(base, adjust)), sx(base), 0, 0])?;
    }
    let matrices = read_anim_node(c, this, |a| a.anim_mats);
    Ok(matrices.wrapping_add(index << MATRIX_SHIFT))
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a function that made calls and answers a 32-bit value (sign-extended into `v0`).
fn done32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spline_modifier_set_speed(c: &mut Cpu) {
    spline_modifier_set_speed(c, arg(c, 0), farg(c, 0));
    ret(c);
}

fn a_tex_flip_modifier_set_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_set_frame(c, arg64(c, 0), arg64(c, 1) as i64);
    done_void(c, ra, r);
}

fn a_tex_flip_modifier_apply_frame(c: &mut Cpu) {
    tex_flip_modifier_apply_frame(c, arg(c, 0));
    ret(c);
}

fn a_anim_object_fire_end_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_fire_end_script(c, arg(c, 0));
    done32(c, ra, r);
}

fn a_mod_obj_get_matrix_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_matrix_at(c, arg(c, 0), arg(c, 1));
    done32(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_9688,
        a_spline_modifier_set_speed,
        "SplineModifier_SetSpeed",
    ),
    (
        0x0035_f378,
        a_tex_flip_modifier_set_frame,
        "TexFlipModifier_SetFrame",
    ),
    (
        0x0035_f3a8,
        a_tex_flip_modifier_apply_frame,
        "TexFlipModifier_ApplyFrame",
    ),
    (
        0x0034_eba0,
        a_anim_object_fire_end_script,
        "AnimObject_FireEndScript",
    ),
    (0x0036_10e0, a_mod_obj_get_matrix_at, "ModObj_GetMatrixAt"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::transform_modifiers::SplineModifier;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8340;
    const MAGIC: u32 = 0x5e0a_0034;
    const STACK: u32 = crate::difftest::SP;
    /// The call counter, the call index the fakes unwind at (none: all ones), the mutation word
    /// (`FireEndScript`: byte 0 = the list the call stores in the object, byte 1 = the list whose
    /// head the call flips; 1 or 2, zero for none), the script of answers (8 whole registers), the
    /// fixture's words (16), the word the wrappers store the outcome in, and the journal: one
    /// 0x40-byte slot per fake call (a tag, the whole registers the callee reads at +0x08).
    const COUNTER: u32 = DATA + 0x7_0000;
    const UNWIND_AT: u32 = DATA + 0x7_0004;
    const MUTATE: u32 = DATA + 0x7_0008;
    const SCRIPT: u32 = DATA + 0x7_0040;
    const WORDS: u32 = DATA + 0x7_0100;
    const RESULT: u32 = DATA + 0x7_0200;
    const JOURNAL: u32 = DATA + 0x7_0400;
    /// Fixture data (all 16-aligned): the object under test (0x100 bytes; the flip modifier's
    /// owner, item list, items and tables, or the end-script lists, or the move node's base
    /// v-table).
    const THIS: u32 = DATA + 0x7_1000;
    const OWNER: u32 = DATA + 0x7_1200;
    const FLIP_LIST: u32 = DATA + 0x7_1400;
    /// A second list and item at once (items in reverse order, a table pointer at +0x10), whose
    /// low half the aliasing fixtures store as a table entry.
    const ALIAS: u32 = DATA + 0x7_1600;
    const ALIAS_LOW: u32 = ALIAS & 0xffff;
    const FIRE_LISTS: [u32; 2] = [DATA + 0x7_1800, DATA + 0x7_1900];
    const ITEMS: [u32; 3] = [DATA + 0x7_1a00, DATA + 0x7_1a40, DATA + 0x7_1a80];
    const TABLES: [u32; 3] = [DATA + 0x7_2100, DATA + 0x7_2180, DATA + 0x7_2200];
    const VTABLE: u32 = DATA + 0x7_5000;
    /// The real implementations of slot 51 the fixture's v-table points at (the module doc has
    /// the registers each reads).
    const TARGETS: [u32; 4] = [0x0034_dc90, 0x0036_0dd8, 0x0036_1858, 0x0036_0728];
    /// The `this` adjustments of slot 51 as halfwords (the real one, zero, small, large, the
    /// sign bit, negative).
    const ADJUSTMENTS: [u32; 6] = [0xffec, 0, 4, 0x7ffc, 0x8000, 0xfff8];
    /// Answers whose whole register matters.
    const WIDE: [u64; 8] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the common values, sometimes an edge case.
    fn fpick(r: &mut Rng) -> u32 {
        const OF: [f32; 6] = [1.0 / 60.0, 1.0 / 30.0, 0.0, 1.0, -0.5, 0.25];
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => OF[r.next_u32() as usize % OF.len()].to_bits(),
        }
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    /// The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The fake callees. -----------------------------------------------------------------------

    /// Open the journal slot of this call (the tag and the whole registers the callee reads); the
    /// call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        n
    }

    /// Answer call `n` with the next scripted whole `v0`; return, or unwind when it is the call
    /// the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    /// The end script's runner: it can store another list in the object and flip a list's head
    /// (the head becomes the link if it was not, else something else): the object's list and the
    /// head must be read after the call.
    fn effect_fire_script(c: &mut Cpu, _: u32) {
        let m = c.bus.read32(MUTATE);
        let (to, flip) = (m & 0xff, (m >> 8) & 0xff);
        if to != 0 {
            put32(c, THIS + ANIM_SCRIPT_LIST, FIRE_LISTS[to as usize - 1]);
        }
        if flip != 0 {
            let head = FIRE_LISTS[flip as usize - 1] + LIST_HEAD;
            let link = THIS + ANIM_LINK;
            let now = c.bus.read32(head);
            put32(c, head, if now == link { link ^ 0x10 } else { link });
        }
    }

    /// A slot-51 implementation: the move node's matrix table changes (to the fixture's word):
    /// the table must be read after the call.
    fn effect_matrices(c: &mut Cpu, _: u32) {
        let table = c.bus.read32(WORDS + 0x20);
        put32(c, THIS + MOD_MATRICES, table);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    finish(c, n);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_apply_frame s12 OVERRIDE_0035F3A8 f_0035f3a8__generated 1 [A0] effect_none;
        fake_run_script s09 OVERRIDE_002D1AC8 f_002d1ac8__generated 2 [A0] effect_fire_script;
        fake_anim_v51 s11 OVERRIDE_0034DC90 f_0034dc90__generated 3 [A0] effect_matrices;
        fake_mod_v51 s12 OVERRIDE_00360DD8 f_00360dd8__generated 4 [A0] effect_matrices;
        fake_floating_v51 s12 OVERRIDE_00361858 f_00361858__generated 5 [A0] effect_matrices;
        fake_post_update s12 OVERRIDE_00360728 f_00360728__generated 6 [A0] effect_matrices;
    }

    // --- The machine. ----------------------------------------------------------------------------

    /// The world the bodies run in: the scripted answers (whole registers), the fixture's words,
    /// the stack window zeroed; on one seed in seven the call numbered `(seed / 7) % calls`
    /// unwinds (`calls`: the most calls the function makes; none if zero).
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, MUTATE, 0);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, WORDS, 16);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    /// A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`. All five
    /// functions are called through `boundary_mapped`: the leaves make no calls, the others only
    /// the armed fakes' targets.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                world(c, &mut r, seed, calls);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store the outcome the oracle compares (it compares RAM, not registers): where the function
    /// went and, once it returned, the stack and return registers and (for the functions with a
    /// result) the whole `v0`.
    fn outcome(c: &mut Cpu, ra: u32, whole_v0: bool) {
        let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
            if whole_v0 {
                put64(c, RESULT, v0);
            }
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr, $whole_v0:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra, $whole_v0);
            }
        };
    }

    // --- SplineModifier_SetSpeed. ----------------------------------------------------------------

    wrapped!(old_set_speed, ssx3_ee::s11::f_00359688__generated, false);
    wrapped!(typed_set_speed, a_spline_modifier_set_speed, false);

    // Branches: the speed in `f12` (common and edge floats) times the word at `gp - 0x2a60` (the
    // real scale, the scale at other rates: half and double, 1.0, and edge floats), the product
    // stored at +0x48 of `this` (`velocity`: a live spline modifier on half of the seeds), whose
    // upper half is random on one seed in four; nothing else of the object changes. The scale is read at every call, so a patched word is honoured (the
    // function has no rate conversion of its own, so no rate test).
    #[test]
    fn spline_modifier_set_speed_boundary() {
        run(
            old_set_speed,
            typed_set_speed,
            0x0035_9688,
            0,
            &|c, r, _| {
                fill(c, r, THIS, 0x40);
                let real = 1000.0f32 / 36.0;
                let scale = match r.next_u32() % 6 {
                    0 => real.to_bits(),
                    1 => (real * 0.5).to_bits(),
                    2 => (real * 2.0).to_bits(),
                    3 => 1.0f32.to_bits(),
                    _ => r.edge_f32(),
                };
                put32(c, GAME_GP - GP_SPEED_SCALE, scale);
                args64(c, &[junk(r, THIS)]);
                c.f[12] = fpick(r);
                maybe_stale::<SplineModifier>(c, r, THIS);
            },
        );
    }

    // --- TexFlipModifier_SetFrame. ---------------------------------------------------------------

    wrapped!(old_set_frame, ssx3_ee::s12::f_0035f378__generated, false);
    wrapped!(typed_set_frame, a_tex_flip_modifier_set_frame, false);

    // Branches: the number of frames (zero, one, small, the largest, the sign bit, all ones) at
    // +0x20 against twelve whole frames (small, -1, low word 3 with the upper half set both ways,
    // 2^31, -2^31, 2^31 - 1, 2^32 - 1, the 64-bit extremes) and the count's neighbours: below
    // (the frame stored) and not below (`frames - 1` stored) as a 64-bit signed compare (the
    // frames with an upper half and 2^31 against the largest count differ from a 32-bit
    // compare); `this` with a random upper half on one seed in four (the low word is used) and
    // the apply call with `this` whole; one seed in seven unwinds in the call (the store has
    // happened).
    #[test]
    fn tex_flip_modifier_set_frame_boundary() {
        const FRAMES: [u64; 12] = [
            0,
            1,
            !0,
            0x1_0000_0003,
            0xffff_ffff_0000_0003,
            0x8000_0000,
            0xffff_ffff_8000_0000,
            0x7fff_ffff,
            0x1_ffff_ffff,
            i64::MAX as u64,
            i64::MIN as u64,
            2,
        ];
        const FRAME_COUNTS: [u32; 8] = [0, 1, 2, 5, 100, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
        run(
            old_set_frame,
            typed_set_frame,
            0x0035_f378,
            1,
            &|c, r, seed| {
                fill(c, r, THIS, 0x40);
                let frames = FRAME_COUNTS[seed as usize % FRAME_COUNTS.len()];
                put32(c, THIS + FLIP_FRAMES, frames);
                let k = (seed / 8) as usize % 15;
                let frame = match k {
                    0..=11 => FRAMES[k],
                    12 => sx(frames.wrapping_sub(1)),
                    13 => sx(frames),
                    _ => sx(frames.wrapping_add(1)),
                };
                args64(c, &[junk(r, THIS), frame]);
            },
        );
    }

    // --- TexFlipModifier_ApplyFrame. -------------------------------------------------------------

    wrapped!(old_apply_frame, ssx3_ee::s12::f_0035f3a8__generated, false);
    wrapped!(typed_apply_frame, a_tex_flip_modifier_apply_frame, false);

    /// A flip modifier for `seed`: the number of items (zero, negative, one to three), the frame
    /// (small, and large or negative ones that wrap the shift), the owner, its list, the items and
    /// their tables (one in five without), the tables' random halfwords; on `seed % 6 == 4` the
    /// owner's list pointer is the first output word, on `seed % 6 == 5` the second item of the
    /// list is. The first table's entry for the frame is then the low half of `ALIAS`.
    fn flip_object(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const COUNTS: [u32; 8] = [0, 1, 2, 3, 3, 0xffff_ffff, 0x8000_0000, 2];
        const FRAMES: [u32; 9] = [
            0,
            1,
            2,
            3,
            0x4000_0001,
            0x8000_0002,
            0xffff_ffff,
            0xffff_fffe,
            0xc000_0000,
        ];
        fill(c, r, THIS, 0x40);
        let items = COUNTS[(seed / 6) as usize % COUNTS.len()];
        let frame = pick(r, &FRAMES);
        put32(c, THIS + FLIP_ITEMS, items);
        put32(c, THIS + FLIP_FRAME, frame);
        let mode = seed % 6;
        let owner = if mode == 4 {
            THIS + FLIP_OUT - OWNER_LIST
        } else {
            OWNER
        };
        put32(c, THIS + FLIP_OWNER, owner);
        fill(c, r, OWNER, 0x40);
        let list = if mode == 5 { THIS + 0x40 } else { FLIP_LIST };
        put32(c, owner + OWNER_LIST, list);
        for (k, (item, table)) in ITEMS.into_iter().zip(TABLES).enumerate() {
            let slot = LIST_ITEMS + 4 * k as u32;
            put32(c, FLIP_LIST + slot, item);
            put32(c, ALIAS + slot, ITEMS[2 - k]);
            fill(c, r, item, 0x10);
            fill(c, r, table - 0x20, 0x28);
            let without = r.next_u32() % 5 == 0 && (mode < 4 || k > 0);
            put32(c, item + ITEM_TABLE, if without { 0 } else { table });
            if mode == 5 {
                // The list at `this + 0x40` keeps its item words inside the object.
                put32(c, THIS + FLIP_OUT - 4 + 4 * k as u32, item);
            }
        }
        put32(c, ALIAS + ITEM_TABLE, TABLES[2]);
        if mode >= 4 {
            let entry = at(at(TABLES[0], frame << 2), TABLE_ENTRIES);
            put32(c, entry, (r.next_u32() << 16) | ALIAS_LOW);
        }
    }

    // Branches: no items (zero, and negative as 32-bit signed: nothing is written); one to three
    // items with a table (the halfword of the table at the frame, the frames wrapping the shift
    // to other entries and below the table, stored at `this + 0x48 + 0x14 * i`) and without one
    // (that output untouched); the owner, its list, the item and the table read again in each
    // round, so a store that lands on one of them is seen by the next round: the owner's list
    // pointer is the first output (its low half becomes the alias list's, whose items come in
    // another order) and the list's second item word is the first output (its low half becomes
    // the alias item, with another table); `this` with a random upper half on one seed in four.
    #[test]
    fn tex_flip_modifier_apply_frame_boundary() {
        run(
            old_apply_frame,
            typed_apply_frame,
            0x0035_f3a8,
            0,
            &|c, r, seed| {
                flip_object(c, r, seed);
                args64(c, &[junk(r, THIS)]);
            },
        );
    }

    // --- AnimObject_FireEndScript. ---------------------------------------------------------------

    wrapped!(old_fire, ssx3_ee::s11::f_0034eba0__generated, true);
    wrapped!(typed_fire, a_anim_object_fire_end_script, true);

    // Branches: the list pointer at +0x2c (a list, the other list, or an address with the sign bit
    // set, passed sign-extended to the runner and written back by it) read before the call and
    // again after it (the runner stores the other list: seeds 2, 3 and 5), the head word at
    // +0xc of that list against the link (`this + 0x14`): equal (answer 1) and not (answer 0)
    // for each list, the head flipped by the runner (seeds 4 and 5) so a head read before the
    // call answers wrongly; the answer's whole `v0` is 0 or 1; `this` with a random upper half on
    // one seed in four; one seed in seven unwinds in the call.
    #[test]
    fn anim_object_fire_end_script_boundary() {
        run(old_fire, typed_fire, 0x0034_eba0, 1, &|c, r, seed| {
            fill(c, r, THIS, 0x40);
            let link = THIS + ANIM_LINK;
            let first_matches = (seed / 6) % 2 == 0;
            for (k, list) in FIRE_LISTS.into_iter().enumerate() {
                fill(c, r, list, 0x10);
                let matches = first_matches == (k == 0);
                put32(
                    c,
                    list + LIST_HEAD,
                    if matches { link } else { link ^ 0x20 },
                );
            }
            let (first, to, flip) = match seed % 6 {
                0 => (FIRE_LISTS[0], 0, 0),
                1 => (FIRE_LISTS[1], 0, 0),
                2 => (FIRE_LISTS[0], 2, 0),
                3 => (0x8000_0040, 1, 0),
                4 => (FIRE_LISTS[0], 0, 1),
                _ => (0xffff_ff00, 2, 2),
            };
            put32(c, THIS + ANIM_SCRIPT_LIST, first);
            put32(c, MUTATE, to | (flip << 8));
            args64(c, &[junk(r, THIS)]);
        });
    }

    // --- ModObj_GetMatrixAt. ---------------------------------------------------------------------

    wrapped!(old_matrix, ssx3_ee::s12::f_003610e0__generated, true);
    wrapped!(typed_matrix, a_mod_obj_get_matrix_at, true);

    // Branches: flag bit 0 clear (seeds divisible by 3: no call; the matrix table as it is) and
    // set (the other flag bits random): slot 51 of the base's v-table (the halfword adjustment
    // with a random upper half, the six adjustments, each of the four implementations in turn,
    // the base `this + 0x14` adjusted and passed sign-extended) called, which replaces the matrix
    // table, read after the call; the index with the high bits set (the shift drops them) and
    // the sum sign-extended in the whole `v0`; `this` and the index with random upper halves on
    // one seed in four; one seed in seven unwinds in the call (when it is made).
    #[test]
    fn mod_obj_get_matrix_at_boundary() {
        const INDEXES: [u32; 9] = [
            0,
            1,
            2,
            0x3ff,
            0x0400_0000,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_ffff,
            0x1234_5678,
        ];
        run(old_matrix, typed_matrix, 0x0036_10e0, 1, &|c, r, seed| {
            fill(c, r, THIS, 0x40);
            let flags = (r.next_u32() as u16 & !1) | (seed % 3 != 0) as u16;
            c.bus.write16(THIS + MOD_FLAGS, flags);
            put32(c, THIS + MOD_BASE_VTABLE, VTABLE);
            let random = r.next_u32();
            let table = pick(r, &[random, 0, 0xffff_ffc0, 0x8000_0000, THIS]);
            put32(c, THIS + MOD_MATRICES, table);
            fill(c, r, VTABLE + VTABLE_SLOT_51 - 0x10, 8);
            let adjust = ADJUSTMENTS[(seed / 3) as usize % ADJUSTMENTS.len()];
            let padding = r.next_u32() << 16;
            put32(c, VTABLE + VTABLE_SLOT_51, padding | adjust);
            put32(
                c,
                VTABLE + VTABLE_SLOT_51 + 4,
                TARGETS[(seed / 18) as usize % TARGETS.len()],
            );
            let index = pick(r, &INDEXES);
            args64(c, &[junk(r, THIS), junk(r, index)]);
        });
    }
}
