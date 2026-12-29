//! `object_events`: native event methods of the animated world objects
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-events`):
//! `WorldObj_KillRestorable` (the kill of an object that can come back), `ModifierBlock_HandleEvent`
//! (an event to every modifier of a block) and the four Boost begin/end hooks (`jr ra`).
//!
//! The objects keep their guest layout where register-level code still reads them, through the
//! named offsets below. Nothing of the old frames, saved registers or cycle charges is kept: the
//! bodies are typed functions over the guest words, and a callee that unwinds ends them.
//!
//! `ModifierBlock_HandleEvent(block, id; f12 = value)` calls, in this order and each time with
//! the block's words read afresh, the `signal(this, id, value)` method of
//!
//! | what | word | method |
//! |---|---|---|
//! | the root transform | block + 0 | v-table at node + 0, slot +0x28 (`this` adjusted) |
//! | the UV scroller | block + 4 | `cUVScrollModifier_signal`, 0x35fb30 |
//! | the texture flipper | block + 8 | `cTexFlipModifier_signal`, 0x35f598 |
//! | the physics modifier | block + 0xc | v-table at child + 4, slot +0x18 (`this` adjusted) |
//! | each effect of the list | block + 0x10, link + 0 = next | v-table at link + 8, slot +0x38 |
//!
//! The next link and the v-table of a link are read before its call and after the previous one.
//! The links and the list head are typed (`ModLink`, through the `obj_node` helpers); a link's
//! v-table word stays guest.
//! The methods take only `(this, id; f12)`: the register-level body also left the unadjusted
//! node in `a2` and the caller's `a3` there, and the typed body passes zeros, because no
//! implementation reads them. The proof (v-table words dumped from `SLUS_207.72`, the class lists
//! of `transformmodifier.h`, `physicsmodifier.h` and `effectmodifier.h`, `tools/argreads.py`):
//!
//! | slot | implementations | `a2`, `a3` |
//! |---|---|---|
//! | root +0x28 | cSpline 0x359eb8 (`SplineModifier_v05`) | not read (also not through `SetSpeed`, 0x359688) |
//! | root +0x28 | cMultiSpline, cRoller, cAvaSpline, cMagnet, cParent, cPosition and the base | `jr ra`, 0x360b48 |
//! | UV, texture flip | 0x35fb30, 0x35f598 (`TexFlipModifier_SetFrame`, 0x35f378, as well) | not read |
//! | physics +0x18 | cBoost 0x342b80 (`BoostModifier_HandleEvent`), cPhysics | not read; `jr ra`, 0x360c60 |
//! | effect +0x38 | cEffectModifier, cParticle, cDynParticle, cHalo | `jr ra`, 0x360d10 |
//!
//! `ModObj_v36` (`object_base`) forwards only `a0`, `a1` and `f12`.

use crate::abi::{arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::mod_state::{boost_of, tex_flip_of, transform_of, uv_scroll_of};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{BLOCK_EFFECTS, mod_link_next, node_instance};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `WorldObj_RunKillScript(this)`: the kill script of the object's node reference; its `v0` is
/// nonzero when one ran.
const WORLD_OBJ_RUN_KILL_SCRIPT: u32 = 0x0034_fcc0;
/// `cUVScrollModifier_signal(this, id; f12)` and `cTexFlipModifier_signal(this, id; f12)`.
const UV_SCROLL_SIGNAL: u32 = 0x0035_fb30;
const TEX_FLIP_SIGNAL: u32 = 0x0035_f598;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The world object's v-table word, its node reference (an instance node) and the node's flags.
const OBJ_VTABLE: u32 = 0xc;
#[cfg(test)]
const WORLD_NODE_REF: u32 = 0x18;
const NODE_FLAGS: u32 = 0x8;
/// The v-table's destructor `(this, flags)`: the `this` adjustment halfword at the slot, the
/// method at +4.
const DESTRUCTOR_SLOT: u32 = 0x8;
/// The delete flags the kill passes the destructor.
const DESTRUCT_AND_FREE: u64 = 3;
/// The flags the kill keeps of the node's high half (`& 0xffff0300`), the flag set after the
/// halves are mixed.
const KEEP_FLAGS: u32 = 0xffff_0300;
const KILLED_FLAG: u32 = 0x2;
/// Where each kind of node keeps its v-table pointer (the physics modifier's first word is its
/// `Active` base's) and the slot of `signal`.
const ROOT_VTABLE_AT: u32 = 0x0;
const ROOT_SIGNAL_SLOT: u32 = 0x28;
const PHYSICS_VTABLE_AT: u32 = 0x4;
const PHYSICS_SIGNAL_SLOT: u32 = 0x18;
/// An effect link: the next link (typed), the effect's v-table pointer and the slot of `signal`.
#[cfg(test)]
const LINK_NEXT: u32 = 0x0;
const LINK_VTABLE_AT: u32 = 0x8;
const EFFECT_SIGNAL_SLOT: u32 = 0x38;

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

/// The method at `slot` of the v-table the word at `obj + vtable_at` points to, called with
/// `this = obj + adjustment` and the rest of the arguments; its whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, rest: [u64; 3]) -> R<u64> {
    let vtable = rd32(c, at(obj, vtable_at));
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call64(c, method, [sx(at(obj, adjust)), rest[0], rest[1], rest[2]])
}

/// `signal(id; f12 = value)` of the object at `obj` through its v-table.
fn signal_virtual(
    c: &mut Cpu,
    obj: u32,
    vtable_at: u32,
    slot: u32,
    id: u64,
    value: FpuF32,
) -> R<()> {
    c.f[12] = value.0;
    vcall(c, obj, vtable_at, slot, [id, 0, 0])?;
    Ok(())
}

/// `signal(id; f12 = value)` of the object at `obj`, a method called by address.
fn signal_direct(c: &mut Cpu, method: u32, obj: u32, id: u64, value: FpuF32) -> R<()> {
    c.f[12] = value.0;
    call64(c, method, [sx(obj), id, 0, 0])?;
    Ok(())
}

// --- The events. -------------------------------------------------------------------------------

/// `WorldObj_KillRestorable(this, run_script)`: with `run_script`, the node's kill script runs
/// first and, if one did, that is all; otherwise the node's flags lose their low half but bits
/// 8 and 9 (`& 0xffff0300`), the high half is copied into the low half, and bit 1 is set (the
/// node is read from `this` afresh each time: the stores can reach the node reference); a
/// non-null `this` (whole 64-bit) is destroyed through its v-table (`(this, 3)`).
pub fn world_obj_kill_restorable(c: &mut Cpu, this: u64, run_script: u64) -> R<()> {
    if run_script != 0 && call64(c, WORLD_OBJ_RUN_KILL_SCRIPT, [this, run_script, 0, 0])? != 0 {
        return Ok(());
    }
    let this32 = this as u32;
    let node = node_instance(c, this32);
    let flags = rd32(c, at(node, NODE_FLAGS));
    wr32(c, at(node, NODE_FLAGS), flags & KEEP_FLAGS);
    let node = node_instance(c, this32);
    let flags = rd32(c, at(node, NODE_FLAGS));
    wr32(
        c,
        at(node, NODE_FLAGS),
        flags | ((flags as i32) >> 16) as u32,
    );
    let node = node_instance(c, this32);
    let flags = rd32(c, at(node, NODE_FLAGS));
    wr32(c, at(node, NODE_FLAGS), flags | KILLED_FLAG);
    if this != 0 {
        vcall(
            c,
            this32,
            OBJ_VTABLE,
            DESTRUCTOR_SLOT,
            [DESTRUCT_AND_FREE, 0, 0],
        )?;
    }
    Ok(())
}

/// `ModifierBlock_HandleEvent(block, id; f12 = value)`: the event to the root transform, the UV
/// scroller, the texture flipper, the physics modifier and then each effect of the list that is
/// there (see the module doc). `id` is handed on whole. A callee that unwinds ends the event.
pub fn modifier_block_handle_event(c: &mut Cpu, block: u64, id: u64, value: FpuF32) -> R<()> {
    let block = block as u32;
    let root = transform_of(c, block) as u32;
    if root != 0 {
        signal_virtual(c, root, ROOT_VTABLE_AT, ROOT_SIGNAL_SLOT, id, value)?;
    }
    let uv = uv_scroll_of(c, block) as u32;
    if uv != 0 {
        signal_direct(c, UV_SCROLL_SIGNAL, uv, id, value)?;
    }
    let tex_flip = tex_flip_of(c, block) as u32;
    if tex_flip != 0 {
        signal_direct(c, TEX_FLIP_SIGNAL, tex_flip, id, value)?;
    }
    let physics = boost_of(c, block) as u32;
    if physics != 0 {
        signal_virtual(
            c,
            physics,
            PHYSICS_VTABLE_AT,
            PHYSICS_SIGNAL_SLOT,
            id,
            value,
        )?;
    }
    let mut link = mod_link_next(c, at(block, BLOCK_EFFECTS));
    while link != 0 {
        let next = mod_link_next(c, link);
        signal_virtual(c, link, LINK_VTABLE_AT, EFFECT_SIGNAL_SLOT, id, value)?;
        link = next;
    }
    Ok(())
}

/// `Boost_v49`, `Boost_v50`, `BoostModifier_v09` and `BoostModifier_v10` (0x360af0, 0x360af8,
/// 0x3614c0, 0x3614c8): the begin and end hooks of the boost, which do nothing (`jr ra`).
pub fn boost_hook() {}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_obj_kill_restorable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_kill_restorable(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_block_handle_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_handle_event(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_boost_hook(c: &mut Cpu) {
    boost_hook();
    ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_fd00,
        a_world_obj_kill_restorable,
        "WorldObj_KillRestorable",
    ),
    (
        0x0035_2f40,
        a_modifier_block_handle_event,
        "ModifierBlock_HandleEvent",
    ),
    (0x0036_0af0, a_boost_hook, "Boost_v49"),
    (0x0036_0af8, a_boost_hook, "Boost_v50"),
    (0x0036_14c0, a_boost_hook, "BoostModifier_v09"),
    (0x0036_14c8, a_boost_hook, "BoostModifier_v10"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::difftest::{adopt_stale, maybe_stale, store32};
    use crate::mod_state::ModifierBlock;
    use ssx3_game_base::obj_node::ModLink;

    /// The typed words as the guest lays them out.
    const BLOCK_ROOT: u32 = 0x0;
    const BLOCK_UV: u32 = 0x4;
    const BLOCK_TEXFLIP: u32 = 0x8;
    const BLOCK_PHYSICS: u32 = 0xc;

    const SEEDS: u32 = 300;
    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x82e0;
    const MAGIC: u32 = 0x5e0a_002e;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the mutation word,
    // the script of answers (8 whole registers), the word the wrappers store the outcome in, and
    // the journal: one 0x40-byte slot per fake call (a tag, the whole `a0` and `a1` at +0x08, the
    // `f12` at +0x30).
    const COUNTER: u32 = DATA + 0x60000;
    const UNWIND_AT: u32 = DATA + 0x60004;
    const MUTATE: u32 = DATA + 0x60008;
    const SCRIPT: u32 = DATA + 0x60040;
    const RESULT: u32 = DATA + 0x60100;
    const JOURNAL: u32 = DATA + 0x60400;

    // The kill's fixture (all 16-aligned): the object, two nodes, two v-tables, and a sink the
    // aliasing seeds' node pointer lands in (see `kill_fixture`).
    const SINK: u32 = DATA + 0x50000;
    const THIS: u32 = DATA + 0x58000;
    const NODES: [u32; 2] = [DATA + 0x58200, DATA + 0x58300];
    const VTS: [u32; 2] = [DATA + 0x58400, DATA + 0x58500];

    // The event's fixture: the block, the root transform with its v-table, two physics modifiers
    // with their v-tables, two effect v-tables, the effect links (the list and the list a call
    // can swap in), and the UV and texture-flip objects the fakes only see as pointers.
    const BLOCK: u32 = DATA + 0x5a000;
    const ROOT: u32 = DATA + 0x5a100;
    const ROOT_VT: u32 = DATA + 0x5a200;
    const PHYS: [u32; 2] = [DATA + 0x5a300, DATA + 0x5a400];
    const PHYS_VT: [u32; 2] = [DATA + 0x5a500, DATA + 0x5a600];
    const EFFECT_VT: [u32; 2] = [DATA + 0x5a700, DATA + 0x5a800];
    const LINKS: [u32; 4] = [
        DATA + 0x5b000,
        DATA + 0x5b100,
        DATA + 0x5b200,
        DATA + 0x5b300,
    ];
    const ALT_LINKS: [u32; 2] = [DATA + 0x5b400, DATA + 0x5b500];
    const UV: [u32; 2] = [DATA + 0x5c000, DATA + 0x5c100];
    const TEX: [u32; 2] = [DATA + 0x5c200, DATA + 0x5c300];

    // The real methods the fixtures' v-tables point at (the module doc has the implementations).
    const DESTRUCTORS: [u32; 3] = [0x0034_fbf0, 0x0035_53c0, 0x0035_4920];
    const ROOT_METHODS: [u32; 2] = [0x0035_9eb8, 0x0036_0b48];
    const PHYSICS_METHODS: [u32; 2] = [0x0034_2b80, 0x0036_0c60];
    const EFFECT_METHODS: [u32; 2] = [0x0036_0d10, 0x0036_0b48];
    // The `this` adjustments the fixture's v-table entries take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // Registers whose whole value matters: low word zero with the upper word set, all ones,
    // negative words, a pointer.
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
    // Event ids: the ones the methods compare with, zero, and wide ones.
    const IDS: [u64; 10] = [
        0x190,
        0x191,
        0x192,
        0x258,
        0,
        1,
        0x1_0000_0258,
        0xffff_ffff_8000_0190,
        !0,
        0x8000_0000,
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

    // A float: mostly one of the common values, sometimes an edge case.
    fn fpick(r: &mut Rng) -> u32 {
        const OF: [f32; 6] = [1.0 / 60.0, 1.0 / 30.0, 0.0, 1.0, -0.5, 0.25];
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => OF[r.next_u32() as usize % OF.len()].to_bits(),
        }
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // The v-table slot `slot` of `vt`: a random `this` adjustment halfword (with a random upper
    // half) and a method.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, methods: &[u32]) {
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, vt + slot, adjustment | padding);
        let method = pick(r, methods);
        put32(c, vt + slot + 4, method);
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // Open the journal slot of this call (the tag and the whole registers the callee reads, and
    // `f12`); the call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        let f12 = c.f[12];
        put32(c, slot + 0x30, f12);
        n
    }

    // Answer call `n` with the next scripted whole `v0`; return, or unwind when it is the call
    // the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    // The kill script: with the mutation word's bits, the object's node reference and v-table
    // and the node's flags change (the node and the v-table must be read after the call).
    fn effect_kill(c: &mut Cpu, _: u32) {
        let m = c.bus.read32(MUTATE);
        if m & 1 != 0 {
            put32(c, THIS + WORLD_NODE_REF, NODES[1]);
        }
        if m & 2 != 0 {
            put32(c, THIS + OBJ_VTABLE, VTS[1]);
        }
        if m & 4 != 0 {
            put32(c, NODES[0] + NODE_FLAGS, m.rotate_left(7));
            put32(c, NODES[1] + NODE_FLAGS, m.rotate_left(13));
        }
    }

    // Every signal method: call `n` applies the mutation the mutation word's nibble `n % 8` says
    // (none for 6 and up): a later block word is swapped, or the effect links lose their next
    // pointer (the next link is read before the call) or get the other v-table (read after the
    // previous call).
    fn effect_mutate(c: &mut Cpu, n: u32) {
        let m = c.bus.read32(MUTATE);
        match (m >> (4 * (n % 8))) & 0xf {
            0 => store32(c, BLOCK + BLOCK_UV, UV[1]),
            1 => store32(c, BLOCK + BLOCK_TEXFLIP, TEX[1]),
            2 => store32(c, BLOCK + BLOCK_PHYSICS, PHYS[1]),
            3 => store32(c, BLOCK + BLOCK_EFFECTS, ALT_LINKS[0]),
            4 => {
                for link in LINKS {
                    store32(c, link + LINK_NEXT, 0);
                }
            }
            5 => {
                for link in LINKS {
                    put32(c, link + LINK_VTABLE_AT, EFFECT_VT[1]);
                }
            }
            _ => {}
        }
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
        fake_run_kill_script s11 OVERRIDE_0034FCC0 f_0034fcc0__generated 1 [A0, A1] effect_kill;
        fake_world_obj_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated 2 [A0, A1] effect_none;
        fake_mod_obj_dtor s11 OVERRIDE_003553C0 f_003553c0__generated 3 [A0, A1] effect_none;
        fake_sync_process_dtor s11 OVERRIDE_00354920 f_00354920__generated 4 [A0, A1] effect_none;
        fake_spline_signal s11 OVERRIDE_00359EB8 f_00359eb8__generated 5 [A0, A1] effect_mutate;
        fake_transform_signal s12 OVERRIDE_00360B48 f_00360b48__generated 6 [A0, A1] effect_mutate;
        fake_uv_scroll_signal s12 OVERRIDE_0035FB30 f_0035fb30__generated 7 [A0, A1] effect_mutate;
        fake_tex_flip_signal s12 OVERRIDE_0035F598 f_0035f598__generated 8 [A0, A1] effect_mutate;
        fake_boost_signal s11 OVERRIDE_00342B80 f_00342b80__generated 9 [A0, A1] effect_mutate;
        fake_physics_signal s12 OVERRIDE_00360C60 f_00360c60__generated 10 [A0, A1] effect_mutate;
        fake_effect_signal s12 OVERRIDE_00360D10 f_00360d10__generated 11 [A0, A1] effect_mutate;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counter, the mutation word, the scripted answers (whole
    // registers), the stack window zeroed; on one seed in seven the call numbered
    // `(seed / 7) % calls` unwinds (`calls`: the most calls the function makes; none if zero).
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, MUTATE, r.next_u32());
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
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`.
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

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
            }
        };
    }

    // --- WorldObj_KillRestorable. ----------------------------------------------------------------

    wrapped!(old_kill_restorable, ssx3_ee::s11::f_0034fd00__generated);
    wrapped!(typed_kill_restorable, a_world_obj_kill_restorable);

    // The object, its nodes and v-tables (the destructor slot at +8: the six adjustments and the
    // three destructors), the low words the null-like objects read, the mutation word; the kill
    // script's answer (zero half of the time, else a whole wide register: a low word of zero
    // with the upper half set counts as "ran"). The node pointer of the object is, one seed in
    // eight, `this + 0x10`: its flags word is then the node pointer itself, the first store
    // changes the node reference (`& 0xffff0300` of 0x858010 is 0x850000, in `SINK`), and only
    // the loads that read the reference afresh follow it there.
    fn kill_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x10);
        fill(c, r, SINK, 0x40);
        for node in NODES {
            fill(c, r, node, 0x10);
        }
        for vt in VTS {
            fill(c, r, vt, 0x10);
            put_slot(c, r, vt, DESTRUCTOR_SLOT, &DESTRUCTORS);
        }
        let node = if r.next_u32() % 8 == 0 {
            THIS + 0x10
        } else {
            pick(r, &NODES)
        };
        put32(c, THIS + WORLD_NODE_REF, node);
        let vt = pick(r, &VTS);
        put32(c, THIS + OBJ_VTABLE, vt);
        put32(c, WORLD_NODE_REF, NODES[0]);
        put32(c, OBJ_VTABLE, VTS[0]);
        let answer = if r.next_u32() % 2 == 0 {
            0
        } else {
            pick64(r, &WIDE)
        };
        put64(c, SCRIPT, answer);
    }

    // Branches: `run_script` zero, one, wide with a zero low word (whole 64-bit test), all ones;
    // the kill script ran (that is all: no flag is touched, no destructor) or did not; the three
    // flag steps with each node read afresh (the aliasing seeds; the script's mutations of the
    // node reference, the v-table and the flags, which must be read after the call); `this`
    // null, nonzero with a zero low word (the destructor of low RAM's v-table at the whole
    // register's test) or a pointer with a random upper half; the destructor through the six
    // adjustments (with random halves above the halfword) and each of the three real destructors,
    // called with `this` adjusted, `a1 = 3`; one seed in seven unwinds in the script or the
    // destructor.
    #[test]
    fn world_obj_kill_restorable_boundary() {
        run(
            old_kill_restorable,
            typed_kill_restorable,
            0x0034_fd00,
            2,
            &|c, r, _| {
                kill_fixture(c, r);
                let this = match r.next_u32() % 8 {
                    0 => 0,
                    1 => 0x1_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    3 | 4 => junk(r, THIS),
                    _ => sx(THIS),
                };
                let run_script = match r.next_u32() % 8 {
                    0 => 0,
                    1 => 0x1_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    3 => !0,
                    4 => 3,
                    _ => 1,
                };
                args64(c, &[this, run_script]);
            },
        );
    }

    // --- ModifierBlock_HandleEvent. --------------------------------------------------------------

    wrapped!(old_handle_event, ssx3_ee::s11::f_00352f40__generated);
    wrapped!(typed_handle_event, a_modifier_block_handle_event);

    // The block with each word null or an object (the UV and texture-flip pointers also negative
    // or tiny: they are only passed on), the root and physics objects with their v-tables, the
    // effect vtables, and an effect list of zero to four links (each with either v-table) that
    // ends in null; the other chain a call can swap in is two links long.
    fn event_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, BLOCK, 8);
        let root = if r.next_u32() % 4 == 0 { 0 } else { ROOT };
        let uv = pick(r, &[0, UV[0], UV[0], 0x8000_1234, 0xffff_fff0, 1]);
        let tex_flip = pick(r, &[0, TEX[0], TEX[0], 0x8000_4321, 0xffff_ff00, 2]);
        let physics = pick(r, &[0, PHYS[0], PHYS[0], PHYS[1]]);
        let len = r.next_u32() as usize % 5;
        put32(c, BLOCK + BLOCK_ROOT, root);
        put32(c, BLOCK + BLOCK_UV, uv);
        put32(c, BLOCK + BLOCK_TEXFLIP, tex_flip);
        put32(c, BLOCK + BLOCK_PHYSICS, physics);
        put32(
            c,
            BLOCK + BLOCK_EFFECTS,
            if len == 0 { 0 } else { LINKS[0] },
        );
        fill(c, r, ROOT, 8);
        put32(c, ROOT + ROOT_VTABLE_AT, ROOT_VT);
        fill(c, r, ROOT_VT, 0x20);
        put_slot(c, r, ROOT_VT, ROOT_SIGNAL_SLOT, &ROOT_METHODS);
        for ((phys, phys_vt), effect_vt) in PHYS.into_iter().zip(PHYS_VT).zip(EFFECT_VT) {
            fill(c, r, phys, 8);
            put32(c, phys + PHYSICS_VTABLE_AT, phys_vt);
            fill(c, r, phys_vt, 0x20);
            put_slot(c, r, phys_vt, PHYSICS_SIGNAL_SLOT, &PHYSICS_METHODS);
            fill(c, r, effect_vt, 0x20);
            put_slot(c, r, effect_vt, EFFECT_SIGNAL_SLOT, &EFFECT_METHODS);
        }
        for (i, link) in LINKS.into_iter().enumerate() {
            fill(c, r, link, 8);
            let next = if i + 1 < len { LINKS[i + 1] } else { 0 };
            put32(c, link + LINK_NEXT, next);
            let vt = pick(r, &EFFECT_VT);
            put32(c, link + LINK_VTABLE_AT, vt);
        }
        for (i, link) in ALT_LINKS.into_iter().enumerate() {
            fill(c, r, link, 8);
            let next = if i == 0 { ALT_LINKS[1] } else { 0 };
            put32(c, link + LINK_NEXT, next);
            put32(c, link + LINK_VTABLE_AT, EFFECT_VT[0]);
        }
    }

    // Branches: each of the root transform, the UV scroller, the texture flipper and the
    // physics modifier null or not; the root's method (the spline's or the default) and the
    // physics method (the boost's or the default) through the six adjustments with random upper
    // halves (`this` adjusted, `a1` the whole id, `f12` the value); the effect list of zero to
    // four links, each link's v-table either of the two and its `this` adjusted; the block, the
    // id (the ids the methods compare, zero and wide ones) and a UV/texture pointer with high
    // bits whole; the block words, the links' next pointers and v-tables the calls change
    // (mutated by the fakes, per the mutation word) read afresh, the next link before the call
    // and its v-table after the previous one; `f12` set again before each call; one seed in
    // seven unwinds at one of the up to eight calls.
    #[test]
    fn modifier_block_handle_event_boundary() {
        run(
            old_handle_event,
            typed_handle_event,
            0x0035_2f40,
            8,
            &|c, r, _| {
                event_fixture(c, r);
                let id = if r.next_u32() % 8 == 0 {
                    pick64(r, &WIDE)
                } else {
                    pick64(r, &IDS)
                };
                args64(c, &[junk(r, BLOCK), id]);
                c.f[12] = fpick(r);
                maybe_stale::<ModifierBlock>(c, r, BLOCK);
                // The list head and every link typed on half of the seeds.
                if r.next_u32() % 2 == 0 {
                    adopt_stale::<ModLink>(c, BLOCK + BLOCK_EFFECTS);
                    for link in LINKS.into_iter().chain(ALT_LINKS) {
                        adopt_stale::<ModLink>(c, link);
                    }
                }
            },
        );
    }

    // --- The four Boost hooks. -------------------------------------------------------------------

    macro_rules! hook_tests {
        ($($test:ident $entry:literal $twin:expr;)*) => {
            $(
                #[test]
                fn $test() {
                    wrapped!(old_hook, $twin);
                    wrapped!(typed_hook, a_boost_hook);
                    run(old_hook, typed_hook, $entry, 0, &|_, _, _| {});
                }
            )*
        };
    }

    // Branches: none; the hooks make no call, touch no memory and return to `ra`, whatever the
    // scrambled registers hold.
    hook_tests! {
        boost_v49_boundary 0x0036_0af0 ssx3_ee::s12::f_00360af0__generated;
        boost_v50_boundary 0x0036_0af8 ssx3_ee::s12::f_00360af8__generated;
        boost_modifier_v09_boundary 0x0036_14c0 ssx3_ee::s12::f_003614c0__generated;
        boost_modifier_v10_boundary 0x0036_14c8 ssx3_ee::s12::f_003614c8__generated;
    }
}
