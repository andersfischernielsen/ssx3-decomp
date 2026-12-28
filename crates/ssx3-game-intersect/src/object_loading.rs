//! Object modifier loading and node-info allocation, native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-object-loading`): the animation object's per-tick evaluation of
//! its mesh instances (`AnimObject_v52`), the allocation of those instances and of the node
//! references (`AnimObject_AllocNodeInfo`) and the loading of a modifier block from the replay
//! stream (`ModifierBlock_Load`).
//!
//! The objects, the node definitions and the mesh instances stay in guest RAM where the
//! register-level code still reads them, through the named offsets below; the modifier words of
//! a block are typed (`mod_state`). The stream calls (`vcall`) read the stream's v-table, the `this` adjustment halfword and the
//! method at every call, as the old bodies do. The header of a block is read into a Rust value
//! once (`Header`): the old body read it again from its own stack frame at every use, which no
//! callee can change. The allocators, the constructors, the list pushes and the mesh
//! instance methods are still register-level: they are called by address (`call64`) with the
//! whole registers the old bodies pass (the stream, the allocation results and the constructor
//! results are passed on whole; the objects are used through their low words).
//!
//! The order of effects is the old one where a callee can change what the next step reads:
//! `AnimObject_v52` reads the item count, the item table, the time and every item's v-table
//! again after each call; `AnimObject_AllocNodeInfo` reads the node count of the definition
//! again after each allocation and each call (the loop bounds), the node table pointer after the
//! second allocation, and stores the mesh table's pointer after the instances are set up, before
//! the reference table is allocated; `ModifierBlock_Load` clears the four single fields before
//! the stream is read, and stores each constructor's result after the call (a constructor may
//! write the block).
//!
//! Unlisted types are what the old body does, not a fallback: a root modifier type outside 1..=7
//! (with the root flag set) allocates and stores nothing (the word stays zero), and an effect
//! type byte outside 1..=3 pushes a null modifier into the effect list (the C++ has no `else`
//! either). Guest data this body cannot run safely halts with a message instead of reading its
//! own frame or the guest RAM beyond its end: an effect count above the 32 type bytes of the
//! header (`ModifierBlock_Load`), and a mesh table that could not fit in the guest RAM
//! (`AnimObject_AllocNodeInfo`).
//!
//! Not reproduced on purpose: cycle charges, the old frames (0x40, 0xb0 and 0xe0 bytes) and the
//! saved registers, the header's address in the stack (0x40 bytes below `sp` here), the
//! `sp + 0` temporary of `AnimObject_AllocNodeInfo` (a Rust local), `v0` and `hi`/`lo` of the
//! void functions, the stale `a1`..`a3` and `t0`..`t3` the old bodies leave for callees that
//! take fewer arguments (the table below).
//!
//! The callees by address and what each reads (ELF and `tools/argreads.py` on the audit of the
//! strict run; `?` entries are registers the linear scan could not follow past an indirect call,
//! covered by the C++ prototypes, which take at most two arguments):
//!
//! | callee | address | reads |
//! |---|---|---|
//! | `EA_MemAllocNamed(size, name, flags, 0)` | 0x317d70 | `a0 a1 a2 a3` |
//! | `operator_new_named(size, name, flags, 0)` | 0x317e30 | `a0 a1 a2 a3` |
//! | `IntersectInfo_Clear(info)` | 0x3513d0 | `a0` (`a3` `?`) |
//! | `IntersectInfo_ResetMatrix(info)` | 0x3612c0 | `a0` |
//! | `IntersectInfo_SetSource(info, source)` | 0x351398 | `a0 a1` |
//! | `IntersectInfo_EvaluateMatrix(info; f12 = time)` | 0x351800 | `a0 f12` |
//! | `IntersectInfo_Evaluate(info; f12 = time)` | 0x351538 | `a0 f12` |
//! | modifier constructors `(this, stream)` | the `ROOT_*`, `FIELD_*`, `EFFECT_*`, `RAIL` consts | `a0 a1` (`a2 a3 t0..t3` `?`) |
//! | `ModifierList_PushBack(list, modifier)` | 0x345720 | `a0 a1` |
//! | `RailModifier_ListPushBack(list, rail)` | 0x35b690 | `a0 a1` |
//! | stream `Read(this, dst, size)` (v-table slot 0x10) | 0x26ea20 | `a0 a1 a2` |
//!
//! The dropped-argument audit pairs (`docs/porting/intersect-dropped-args.tsv`):
//! - `AnimObject_v52` `a2`: it never reads or writes `a2`; the only callees are the mesh
//!   instance's v-table slot 2 (the items are `IntersectInfo` objects, created only by
//!   `AnimObject_AllocNodeInfo` with the v-tables 0x490ad0 and 0x490af0, whose slot 2 is
//!   0x351800 and 0x351538), and neither reads `a1` or `a2` before writing them. `a1` is the
//!   item's address, which the address arithmetic left there (the C++ passes only `this` and
//!   the time in `f12`); it is passed as the old body leaves it.
//! - `AnimObject_AllocNodeInfo` `a1`/`a2`: no instruction reads them before they are written
//!   (the first callee gets all of `a0`..`a3` set explicitly).
//! - `ModifierBlock_Load` `a3`: it reaches only the stream's `Read`; the stream of its only
//!   caller chain (`WorldState_CreateObject` calls `ReplayStream_PeekInt` on it directly) is a
//!   replay stream, whose v-tables 0x481858 and 0x481898 have `Read` = 0x26ea20, which never
//!   reads `a3`. Not proven beyond the replay stream (a callers-of-`WorldState_Restore` trace and
//!   a stream subclass that overrides `Read` are not excluded).
//!
//! What this body can store in the block's root word (+0): zero (the clear, a root flag with no
//! root type, or a root type 1..=7 whose constructor returned zero), or the low word of the `v0`
//! of the constructor at 0x3595d8 (type 1, `SplineModifier_ctor_2`), 0x35a118 (2), 0x356f68 (3),
//! 0x357090 (4, `ParentModifier_ctor_2`), 0x35df70 (5, `RollerModifier_ctor_2`), 0x357358 (6,
//! `MagnetModifier_ctor_2`) or 0x357798 (7). The v-table those constructors leave in the object
//! is theirs (not read here: the constructor bodies were not studied for this list).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::mod_state::ModifierBlock;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::bus::RAM_SIZE;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    AnimFrame, BLOCK_EFFECTS, BLOCK_RAILS, FrameMatrix, node_instance, read_anim_node,
    with_anim_node,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemAllocNamed(size, name, flags, 0)` and `operator_new_named(size, name, flags, 0)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `IntersectInfo_Clear(info)`, `IntersectInfo_ResetMatrix(info)` and
/// `IntersectInfo_SetSource(info, source)`.
const INTERSECT_INFO_CLEAR: u32 = 0x0035_13d0;
const INTERSECT_INFO_RESET_MATRIX: u32 = 0x0036_12c0;
const INTERSECT_INFO_SET_SOURCE: u32 = 0x0035_1398;
/// `ModifierList_PushBack(list, modifier)` and `RailModifier_ListPushBack(list, rail)`.
const MODIFIER_LIST_PUSH_BACK: u32 = 0x0034_5720;
const RAIL_MODIFIER_LIST_PUSH_BACK: u32 = 0x0035_b690;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The animation object: the time (a float; the argument of the mesh evaluation), the dirty
/// flag, the move-node base's instance pointer (`this + 0x14 + 0x18`), the number of mesh
/// instances, the mesh table (`new IntersectInfo[n]`: a count word, then the instances) and the
/// reference table (32 bytes per node).
/// The move node inside the anim node (its `instance` word is `NodePart.instance`).
const ANIM_NODE: u32 = 0x14;
#[cfg(test)]
const ANIM_TIME: u32 = 0x4;
#[cfg(test)]
const ANIM_INSTANCE: u32 = 0x2c;
#[cfg(test)]
const ANIM_MESH_COUNT: u32 = 0x40;
#[cfg(test)]
const ANIM_MESHES: u32 = 0x48;
#[cfg(test)]
const ANIM_REFS: u32 = 0x4c;
/// The instance's node definition (`+ 0x80`), its node count and node table, and a node's
/// source (the entries are 16 bytes).
const INSTANCE_DEF: u32 = 0x80;
const DEF_COUNT: u32 = 0x4;
const DEF_ENTRIES: u32 = 0x8;
const ENTRY_SIZE: u32 = 0x10;
const ENTRY_SRC: u32 = 0x8;
/// A mesh instance: its size, the v-table word, the two v-tables the allocation gives it (the
/// base's while it is cleared, the animated one after) and the v-table slot of the evaluation
/// (the `this` adjustment halfword at the slot, the method at `+ 4`).
const MESH_SIZE: u32 = 0xd0;
const MESH_VTABLE: u32 = 0x84;
const MESH_VTABLE_BASE: u32 = 0x0049_0af0;
const MESH_VTABLE_ANIMATED: u32 = 0x0049_0ad0;
const MESH_EVALUATE: u32 = 0x10;
/// The count word before the instances of an allocated array, the shift of the size of a node
/// reference and the names of the two allocations.
const ARRAY_HEADER: u32 = 0x10;
const REF_SHIFT: u32 = 5;
const MESH_NAME: u64 = 0x0048_e860;
const REFS_NAME: u64 = 0x0048_e870;
/// The flags word of every allocation.
const ALLOC_FLAGS: u64 = 0x2000_0000;

/// The header the stream gives (0x34 bytes): the flags (a bit for each of the four single
/// modifiers), the root modifier's type, the kind (of the word at +0xc), the effect and the rail
/// counts, and the effect type bytes.
const HEADER_BYTES: u64 = 0x34;
const HEADER_FRAME: u32 = 0x40;
const HEADER_TYPES: u32 = 0x14;
const EFFECT_TYPES: usize = 0x20;
const HAS_ROOT: u32 = 1;
const HAS_FIELD_4: u32 = 2;
const HAS_FIELD_8: u32 = 4;
const HAS_FIELD_C: u32 = 8;
/// The kind with a modifier at +0xc.
const KIND_FIELD_C: u32 = 1;
/// The stream's `Read(this, dst, size)` slot (a halfword `this` adjustment and the method).
const STREAM_READ: u32 = 0x10;

/// A modifier class: the size and name of its allocation and its constructor `(this, stream)`.
#[derive(Clone, Copy)]
struct Modifier {
    size: u64,
    name: u64,
    ctor: u32,
}

/// The root transforms (the word at +0), by header type 1..=7: 1 is `cSplineModifier`
/// (`SplineModifier_ctor_2`), 4 `ParentModifier_ctor_2`, 5 `RollerModifier_ctor_2`, 6
/// `MagnetModifier_ctor_2`; the constructors of 2, 3 and 7 have no name in the repository yet.
const ROOT_1: Modifier = Modifier {
    size: 0xf0,
    name: 0x0048_e8d0,
    ctor: 0x0035_95d8,
};
const ROOT_2: Modifier = Modifier {
    size: 0x58,
    name: 0x0048_e8d0,
    ctor: 0x0035_a118,
};
const ROOT_3: Modifier = Modifier {
    size: 0x90,
    name: 0x0048_e8f0,
    ctor: 0x0035_6f68,
};
const ROOT_4: Modifier = Modifier {
    size: 0xb0,
    name: 0x0048_e8e0,
    ctor: 0x0035_7090,
};
const ROOT_5: Modifier = Modifier {
    size: 0x2d0,
    name: 0x0048_e908,
    ctor: 0x0035_df70,
};
const ROOT_6: Modifier = Modifier {
    size: 0xb0,
    name: 0x0048_e918,
    ctor: 0x0035_7358,
};
const ROOT_7: Modifier = Modifier {
    size: 0x90,
    name: 0x0048_e928,
    ctor: 0x0035_7798,
};
/// The modifiers of the words at +4 and +8 (their constructors, 0x35f788 and 0x35f1a8, have no
/// name in the repository yet) and of the word at +0xc (`BoostModifier_ctor_2`).
const FIELD_4: Modifier = Modifier {
    size: 0x50,
    name: 0x0048_e940,
    ctor: 0x0035_f788,
};
const FIELD_8: Modifier = Modifier {
    size: 0xe8,
    name: 0x0048_e958,
    ctor: 0x0035_f1a8,
};
const FIELD_C: Modifier = Modifier {
    size: 0x50,
    name: 0x0048_e968,
    ctor: 0x0034_2808,
};
/// The effects, by type byte 1..=3: 0x3459a8 and 0x345d80 (no name in the repository yet) and
/// `HaloModifier_ctor_2`.
const EFFECT_1: Modifier = Modifier {
    size: 0x1f0,
    name: 0x0048_e978,
    ctor: 0x0034_59a8,
};
const EFFECT_2: Modifier = Modifier {
    size: 0x270,
    name: 0x0048_e990,
    ctor: 0x0034_5d80,
};
const EFFECT_3: Modifier = Modifier {
    size: 0x40,
    name: 0x0048_e9a8,
    ctor: 0x0034_61c0,
};
/// A rail (`RailModifier_ctor_2`).
const RAIL: Modifier = Modifier {
    size: 0x90,
    name: 0x0048_e9b8,
    ctor: 0x0035_ba88,
};

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch buffer of `size` bytes below `sp` (what a register-level callee writes
/// through); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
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

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

// --- The animation object. ---------------------------------------------------------------------

/// `AnimObject_v52(this)`: evaluate every mesh instance (`IntersectInfo`, through the slot 2 of
/// its own v-table, with the object's time in `f12`), then set the dirty flag. Nothing is
/// evaluated without a mesh table. The count, the table, the time and each instance's v-table
/// are read again after every call.
pub fn anim_object_v52(c: &mut Cpu, this: u32) -> R<()> {
    if read_anim_node(c, this, |a| a.anim_frames) != 0 {
        let mut count = read_anim_node(c, this, |a| a.num_anim_meshes);
        if count > 0 {
            let mut items = read_anim_node(c, this, |a| a.anim_frames);
            let (mut done, mut offset) = (0i32, 0u32);
            loop {
                done = done.wrapping_add(1);
                c.f[12] = read_anim_node(c, this, |a| a.cache_time.to_bits());
                let item = at(items, offset);
                let vtable = rd32(c, at(item, MESH_VTABLE));
                let adjust = c.lh(at(vtable, MESH_EVALUATE)) as u32;
                let method = rd32(c, at(vtable, MESH_EVALUATE + 4));
                offset = offset.wrapping_add(MESH_SIZE);
                call64(c, method, [sx(at(item, adjust)), sx(item), 0, 0])?;
                count = read_anim_node(c, this, |a| a.num_anim_meshes);
                if done >= count {
                    break;
                }
                items = read_anim_node(c, this, |a| a.anim_frames);
            }
        }
    }
    with_anim_node(c, this, |a| a.mesh_velocity_dirty = 1);
    Ok(())
}

/// `AnimObject_AllocNodeInfo(this)`: count the node definitions that have a source, allocate that
/// many mesh instances (`new IntersectInfo[n]`: a count word, then each instance with the base's
/// v-table cleared and with the animated v-table given its identity matrix) and one 32-byte
/// reference per node, then give each instance its node's source.
pub fn anim_object_alloc_node_info(c: &mut Cpu, this: u32) -> R<()> {
    let instance = node_instance(c, at(this, ANIM_NODE));
    let def = rd32(c, at(instance, INSTANCE_DEF));
    let mut entry = rd32(c, at(def, DEF_ENTRIES));
    with_anim_node(c, this, |a| a.num_anim_meshes = 0);
    let mut nodes = rd32(c, at(def, DEF_COUNT)) as i32;
    if nodes > 0 {
        let mut done = 0i32;
        loop {
            if rd32(c, at(entry, ENTRY_SRC)) != 0 {
                let meshes = read_anim_node(c, this, |a| a.num_anim_meshes as u32);
                with_anim_node(c, this, |a| {
                    a.num_anim_meshes = meshes.wrapping_add(1) as i32
                });
            }
            nodes = rd32(c, at(def, DEF_COUNT)) as i32;
            done = done.wrapping_add(1);
            entry = at(entry, ENTRY_SIZE);
            if done >= nodes {
                break;
            }
        }
    }

    let meshes = read_anim_node(c, this, |a| a.num_anim_meshes as u32);
    if meshes == 0 {
        with_anim_node(c, this, |a| a.anim_frames = 0);
    } else {
        if u64::from(meshes) * u64::from(MESH_SIZE) + u64::from(ARRAY_HEADER) > RAM_SIZE as u64 {
            return Err(halt(
                c,
                "AnimObject_AllocNodeInfo: the mesh table would not fit in the guest RAM",
            ));
        }
        let size = sx(meshes.wrapping_mul(MESH_SIZE).wrapping_add(ARRAY_HEADER));
        let table = call64(c, OPERATOR_NEW_NAMED, [size, MESH_NAME, ALLOC_FLAGS, 0])? as u32;
        wr32(c, table, meshes);
        let first = at(table, ARRAY_HEADER);
        let mut mesh = first;
        for _ in 0..meshes {
            // The element's frame and matrix words are typed from here on (the vtable word at
            // +0x84 stays guest); `Clear`, `ResetMatrix` and `SetSource` write them typed.
            c.object::<AnimFrame>(mesh);
            c.object::<FrameMatrix>(mesh);
            wr32(c, at(mesh, MESH_VTABLE), MESH_VTABLE_BASE);
            call64(c, INTERSECT_INFO_CLEAR, [sx(mesh), 0, 0, 0])?;
            wr32(c, at(mesh, MESH_VTABLE), MESH_VTABLE_ANIMATED);
            call64(c, INTERSECT_INFO_RESET_MATRIX, [sx(mesh), 0, 0, 0])?;
            mesh = at(mesh, MESH_SIZE);
        }
        with_anim_node(c, this, |a| a.anim_frames = first);
    }

    let nodes = rd32(c, at(def, DEF_COUNT));
    let size = sx(nodes << REF_SHIFT);
    let refs = call64(c, OPERATOR_NEW_NAMED, [size, REFS_NAME, ALLOC_FLAGS, 0])? as u32;
    with_anim_node(c, this, |a| a.mesh_velocity = refs);

    let mut nodes = rd32(c, at(def, DEF_COUNT)) as i32;
    let mut entry = rd32(c, at(def, DEF_ENTRIES));
    if nodes > 0 {
        let (mut done, mut offset) = (0i32, 0u32);
        loop {
            let source = rd32(c, at(entry, ENTRY_SRC));
            if source != 0 {
                let meshes = read_anim_node(c, this, |a| a.anim_frames);
                let mesh = sx(at(meshes, offset));
                offset = offset.wrapping_add(MESH_SIZE);
                call64(c, INTERSECT_INFO_SET_SOURCE, [mesh, sx(source), 0, 0])?;
            }
            nodes = rd32(c, at(def, DEF_COUNT)) as i32;
            done = done.wrapping_add(1);
            entry = at(entry, ENTRY_SIZE);
            if done >= nodes {
                break;
            }
        }
    }
    Ok(())
}

// --- The modifier block. -----------------------------------------------------------------------

/// The block's header as the stream wrote it.
struct Header {
    flags: u32,
    root: u32,
    kind: u32,
    effects: u32,
    rails: u32,
    effect_types: [i8; EFFECT_TYPES],
}

fn read_header(c: &mut Cpu, stream: u64) -> R<Header> {
    framed(c, HEADER_FRAME, |c, buf| {
        vcall(c, stream as u32, 0, STREAM_READ, [sx(buf), HEADER_BYTES, 0])?;
        let mut effect_types = [0i8; EFFECT_TYPES];
        for (i, ty) in effect_types.iter_mut().enumerate() {
            *ty = c.lb(at(buf, HEADER_TYPES + i as u32)) as i8;
        }
        Ok(Header {
            flags: rd32(c, buf),
            root: rd32(c, at(buf, 4)),
            kind: rd32(c, at(buf, 8)),
            effects: rd32(c, at(buf, 0xc)),
            rails: rd32(c, at(buf, 0x10)),
            effect_types,
        })
    })
}

/// The root transform of header type `root`; none for a type the block has no class for (the
/// old body allocates nothing then).
fn root_modifier(root: u32) -> Option<Modifier> {
    Some(match root {
        1 => ROOT_1,
        2 => ROOT_2,
        3 => ROOT_3,
        4 => ROOT_4,
        5 => ROOT_5,
        6 => ROOT_6,
        7 => ROOT_7,
        _ => return None,
    })
}

/// The effect of type byte `ty`; none for a byte the block has no class for (the old body pushes
/// a null modifier then).
fn effect_modifier(ty: i8) -> Option<Modifier> {
    match ty {
        1 => Some(EFFECT_1),
        2 => Some(EFFECT_2),
        3 => Some(EFFECT_3),
        _ => None,
    }
}

/// Allocate a modifier and construct it from the stream; the constructor's whole `v0`.
fn construct(c: &mut Cpu, modifier: Modifier, stream: u64) -> R<u64> {
    let memory = call64(
        c,
        EA_MEM_ALLOC_NAMED,
        [modifier.size, modifier.name, ALLOC_FLAGS, 0],
    )?;
    call64(c, modifier.ctor, [memory, stream, 0, 0])
}

/// `ModifierBlock_Load(block, stream)` (`tModifierBlock_readFromReplayFrame`): read the header,
/// then construct from the stream the modifiers it announces: the root transform (by type), the
/// modifiers of the words at +4, +8 and +0xc, each effect (into the effect list) and each rail
/// (into the rail list). The constructors read their own data from the stream.
///
/// Load builds no block: `ModObj_CreateModifierBlock` made it just before (its constructor
/// adopts the block and the two list heads), and a block whose allocation failed is not adopted
/// here. The heads are only handed to the list pushes by address (their keys); their words are
/// the pushes' to change.
pub fn modifier_block_load(c: &mut Cpu, block: u32, stream: u64) -> R<()> {
    c.with_view(block, ModifierBlock::clear);
    let h = read_header(c, stream)?;

    let root = if h.flags & HAS_ROOT != 0 {
        root_modifier(h.root)
    } else {
        None
    };
    if let Some(modifier) = root {
        let object = construct(c, modifier, stream)?;
        c.with_view(block, |b: &mut ModifierBlock| b.transform = object as u32);
    }
    if h.flags & HAS_FIELD_4 != 0 {
        let object = construct(c, FIELD_4, stream)?;
        c.with_view(block, |b: &mut ModifierBlock| b.uv_scroll = object as u32);
    }
    if h.flags & HAS_FIELD_8 != 0 {
        let object = construct(c, FIELD_8, stream)?;
        c.with_view(block, |b: &mut ModifierBlock| b.tex_flip = object as u32);
    }
    if h.flags & HAS_FIELD_C != 0 && h.kind == KIND_FIELD_C {
        let object = construct(c, FIELD_C, stream)?;
        c.with_view(block, |b: &mut ModifierBlock| b.boost = object as u32);
    }

    let effects = h.effects as i32;
    if effects > 0 {
        if effects as usize > EFFECT_TYPES {
            return Err(halt(
                c,
                "ModifierBlock_Load: more effects than the header's 32 type bytes",
            ));
        }
        for &ty in &h.effect_types[..effects as usize] {
            let object = match effect_modifier(ty) {
                Some(modifier) => construct(c, modifier, stream)?,
                None => 0,
            };
            let list = sx(at(block, BLOCK_EFFECTS));
            call64(c, MODIFIER_LIST_PUSH_BACK, [list, object, 0, 0])?;
        }
    }

    let rails = h.rails as i32;
    if rails > 0 {
        for _ in 0..rails {
            let rail = construct(c, RAIL, stream)?;
            let list = sx(at(block, BLOCK_RAILS));
            call64(c, RAIL_MODIFIER_LIST_PUSH_BACK, [list, rail, 0, 0])?;
        }
    }
    Ok(())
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

fn a_anim_object_v52(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_v52(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_anim_object_alloc_node_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_alloc_node_info(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_load(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_e348, a_anim_object_v52, "AnimObject_v52"),
    (
        0x0034_e448,
        a_anim_object_alloc_node_info,
        "AnimObject_AllocNodeInfo",
    ),
    (0x0035_36d8, a_modifier_block_load, "ModifierBlock_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, fresh};
    use crate::difftest::{maybe_stale, store32};

    /// The typed words as the guest lays them out.
    const BLOCK_ROOT: u32 = 0x0;
    const BLOCK_FIELD_4: u32 = 0x4;
    const BLOCK_FIELD_8: u32 = 0x8;
    const BLOCK_FIELD_C: u32 = 0xc;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8330;
    const MAGIC: u32 = 0x5e0a_0033;
    const STACK: u32 = crate::difftest::SP;
    /// The call counter, the call index the fakes unwind at (none: all ones), the mutation switch
    /// (the bits are the tests'), the script of answers (8 whole registers), the stream's header
    /// words, the mutation values (16 words), the two scripted allocation results (whole
    /// registers), the definition the fakes mutate, the word the wrappers store the outcome in,
    /// and the journal: one 0x40-byte slot per fake call (a tag, the whole registers the callee
    /// reads at +0x08, `f12` at +0x30, a word the fake looked at at +0x38).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MUTATE: u32 = DATA + 0x10008;
    const SCRIPT: u32 = DATA + 0x10040;
    const WORDS: u32 = DATA + 0x10100;
    const MUT: u32 = DATA + 0x10180;
    const RETS: u32 = DATA + 0x101c0;
    const DEF_AT: u32 = DATA + 0x101d0;
    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10400;
    const SLOTS: u32 = 128;
    /// Fixture data (all 16-aligned): the stream's v-table and the stream, the animation object,
    /// its instance and node definition, the modifier block, two node tables and two mesh item
    /// tables, the item v-tables, the mesh table the source mutation switches to, and the
    /// scripted allocations of the mesh table and of the references.
    const STREAM_VT: u32 = DATA + 0x20000;
    const STREAM: u32 = DATA + 0x20100;
    const THIS: u32 = DATA + 0x20400;
    const INSTANCE: u32 = DATA + 0x20600;
    const DEF: u32 = DATA + 0x20700;
    const BLOCK: u32 = DATA + 0x20a00;
    const ENTRIES: u32 = DATA + 0x21000;
    const ENTRIES2: u32 = DATA + 0x21100;
    const ITEMS: u32 = DATA + 0x22000;
    const ITEMS2: u32 = DATA + 0x22800;
    const VTS: u32 = DATA + 0x23000;
    const MESHES2: u32 = DATA + 0x23800;
    const ARENA: u32 = DATA + 0x25000;
    const REFS_ARENA: u32 = DATA + 0x26000;
    /// The real replay stream method the fixture's v-table points at.
    const REPLAY_READ: u32 = 0x0026_ea20;
    /// The `this` adjustments the fixture's v-table entries take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    /// Answers whose whole register matters: low word zero with the upper word set, all ones,
    /// negative words, a pointer.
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
    /// Counts the bodies loop over: small, and negative as 32-bit words (no loop).
    const COUNTS: [u32; 8] = [0, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 2];
    /// Counts that wrap or turn negative in the reference table's size (`n << 5`).
    const BIG: [u32; 7] = [
        0x0800_0000,
        0x0800_0001,
        0x1000_0000,
        0x0400_0000,
        0x8000_0000,
        0xffff_ffff,
        0x7fff_ffff,
    ];
    /// Sources of the node entries: none, small, the high bit, all ones, a pointer.
    const SOURCES: [u32; 7] = [0, 0, 1, 0x8000_0000, 0xffff_ffff, ARENA, 0x1234_5678];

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
    /// upper half (the bodies use the low word of a pointer argument or hand it on whole).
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

    /// A whole register for the journal. The bodies pass buffers of their own frames, which sit
    /// at other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// Open the journal slot of this call (the tag and the registers the callee reads); the call
    /// number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % SLOTS);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, win(v));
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

    /// An allocation of the node tables: the scripted result of the mesh table (the name is the
    /// mesh table's) or of the references, junk where the body stores the result afterwards (it
    /// must come after the call), and the mutations of the node definition (the mesh table's
    /// allocation: bit 1, the references': bit 2) that make the body read the count and the table
    /// again.
    fn effect_new_named(c: &mut Cpu, n: u32) {
        let mesh = c.g[A1][0] == MESH_NAME;
        let (which, bit) = if mesh { (0, 1) } else { (1, 2) };
        let ret = c.bus.read64(RETS + 8 * which);
        put64(c, SCRIPT + 8 * (n % 8), ret);
        put32(c, THIS + ANIM_REFS, 0x6666_6600 | n);
        if mesh {
            put32(c, THIS + ANIM_MESHES, 0x7777_7700 | n);
        }
        if c.bus.read32(MUTATE) & bit != 0 {
            let def = c.bus.read32(DEF_AT);
            let count = c.bus.read32(MUT + 4 * which);
            let entries = c.bus.read32(MUT + 8 + 4 * which);
            put32(c, def + DEF_COUNT, count);
            put32(c, def + DEF_ENTRIES, entries);
        }
    }

    /// `IntersectInfo_Clear` and `IntersectInfo_ResetMatrix`: the v-table word of the instance as
    /// it stands (the base's, then the animated one), and the count mutation (bit 4).
    fn effect_mesh(c: &mut Cpu, n: u32) {
        let mesh = c.g[A0][0] as u32;
        let vtable = c.bus.read32(at(mesh, MESH_VTABLE));
        put32(c, JOURNAL + 0x40 * (n % SLOTS) + 0x38, vtable);
        if c.bus.read32(MUTATE) & 4 != 0 {
            let def = c.bus.read32(DEF_AT);
            let count = c.bus.read32(MUT + 0x10);
            put32(c, def + DEF_COUNT, count);
        }
    }

    /// `IntersectInfo_SetSource`: the count mutation (bit 8) and the mesh table's switch (bit
    /// 0x10).
    fn effect_source(c: &mut Cpu, _: u32) {
        let mutate = c.bus.read32(MUTATE);
        if mutate & 8 != 0 {
            let def = c.bus.read32(DEF_AT);
            let count = c.bus.read32(MUT + 0x14);
            put32(c, def + DEF_COUNT, count);
        }
        if mutate & 0x10 != 0 {
            let table = c.bus.read32(MUT + 0x18);
            put32(c, THIS + ANIM_MESHES, table);
        }
    }

    /// The mesh item's evaluation: `f12`, and the mutations of the animation object the body
    /// reads again (the count: bit 1, the table: bit 2, the time: bit 4, the v-table of the next
    /// item: bit 8).
    fn effect_item(c: &mut Cpu, n: u32) {
        let f12 = c.f[12];
        put32(c, JOURNAL + 0x40 * (n % SLOTS) + 0x30, f12);
        let mutate = c.bus.read32(MUTATE);
        if mutate & 1 != 0 {
            let count = c.bus.read32(MUT);
            put32(c, THIS + ANIM_MESH_COUNT, count);
        }
        if mutate & 2 != 0 {
            put32(c, THIS + ANIM_MESHES, ITEMS2);
        }
        if mutate & 4 != 0 {
            let time = c.bus.read32(MUT + 4);
            put32(c, THIS + ANIM_TIME, time);
        }
        if mutate & 8 != 0 {
            let items = c.bus.read32(THIS + ANIM_MESHES);
            let vtable = c.bus.read32(MUT + 8);
            put32(c, at(items, MESH_SIZE * (n + 1) + MESH_VTABLE), vtable);
        }
    }

    /// A modifier constructor: junk in the block word it is for (the body stores the result
    /// after the call).
    fn effect_ctor(c: &mut Cpu, n: u32, field: u32) {
        store32(c, BLOCK + field, 0x5555_5500 | n << 4 | field);
    }

    /// The stream's `Read(this, dst, size)`: `size / 4` words of the fixture's header words at
    /// `dst`.
    fn effect_read(c: &mut Cpu, _: u32) {
        let (dst, size) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..size.min(HEADER_BYTES as u32) / 4 {
            let w = c.bus.read32(WORDS + 4 * i);
            put32(c, dst.wrapping_add(4 * i), w);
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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 1 [A0, A1, A2, A3] effect_none;
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated 2 [A0, A1, A2, A3] effect_new_named;
        fake_info_clear s11 OVERRIDE_003513D0 f_003513d0__generated 3 [A0] effect_mesh;
        fake_info_reset s12 OVERRIDE_003612C0 f_003612c0__generated 4 [A0] effect_mesh;
        fake_info_source s11 OVERRIDE_00351398 f_00351398__generated 5 [A0, A1] effect_source;
        fake_info_eval_matrix s11 OVERRIDE_00351800 f_00351800__generated 6 [A0, A1] effect_item;
        fake_info_eval s11 OVERRIDE_00351538 f_00351538__generated 7 [A0, A1] effect_item;
        fake_root_1 s11 OVERRIDE_003595D8 f_003595d8__generated 8 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_2 s11 OVERRIDE_0035A118 f_0035a118__generated 9 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_3 s11 OVERRIDE_00356F68 f_00356f68__generated 10 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_4 s11 OVERRIDE_00357090 f_00357090__generated 11 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_5 s11 OVERRIDE_0035DF70 f_0035df70__generated 12 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_6 s11 OVERRIDE_00357358 f_00357358__generated 13 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_root_7 s11 OVERRIDE_00357798 f_00357798__generated 14 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_ROOT);
        fake_field_4 s12 OVERRIDE_0035F788 f_0035f788__generated 15 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_FIELD_4);
        fake_field_8 s12 OVERRIDE_0035F1A8 f_0035f1a8__generated 16 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_FIELD_8);
        fake_field_c s11 OVERRIDE_00342808 f_00342808__generated 17 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_FIELD_C);
        fake_effect_1 s11 OVERRIDE_003459A8 f_003459a8__generated 18 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_EFFECTS);
        fake_effect_2 s11 OVERRIDE_00345D80 f_00345d80__generated 19 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_EFFECTS);
        fake_effect_3 s11 OVERRIDE_003461C0 f_003461c0__generated 20 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_EFFECTS);
        fake_rail s11 OVERRIDE_0035BA88 f_0035ba88__generated 21 [A0, A1] |c, n| effect_ctor(c, n, BLOCK_RAILS);
        fake_effect_push s11 OVERRIDE_00345720 f_00345720__generated 22 [A0, A1] effect_none;
        fake_rail_push s11 OVERRIDE_0035B690 f_0035b690__generated 23 [A0, A1] effect_none;
        fake_read s07 OVERRIDE_0026EA20 f_0026ea20__generated 24 [A0, A1, A2] effect_read;
    }

    // --- The machine. ----------------------------------------------------------------------------

    /// The call numbered `(seed / 7) % calls` unwinds on one seed in seven (`calls`: the most
    /// calls the function makes; none if zero).
    fn unwind_at(c: &mut Cpu, seed: u32, calls: u32) {
        let index = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, index);
    }

    /// The world the bodies run in: the scripted answers (whole registers), the header words, the
    /// stream with its v-table (the `Read` slot at a random adjustment, the real method), the
    /// stack window zeroed.
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, MUTATE, 0);
        unwind_at(c, seed, calls);
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, WORDS, 32);
        fill(c, r, STREAM_VT, 0x10);
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, STREAM_VT + STREAM_READ, adjustment | padding);
        put32(c, STREAM_VT + STREAM_READ + 4, REPLAY_READ);
        fill(c, r, STREAM, 0x10);
        put32(c, STREAM, STREAM_VT);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    /// A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`.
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
    /// went and, once it returned, the stack and return registers.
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

    // --- AnimObject_v52. -------------------------------------------------------------------------

    wrapped!(old_v52, ssx3_ee::s11::f_0034e348__generated);
    wrapped!(typed_v52, a_anim_object_v52);

    /// Two item tables of five items each with a random v-table (of the six), and the six
    /// v-tables: a random `this` adjustment halfword at +0x10 (random upper half), the method
    /// (`IntersectInfo_EvaluateMatrix` or `IntersectInfo_Evaluate`) at +0x14.
    fn items(c: &mut Cpu, r: &mut Rng) {
        for table in [ITEMS, ITEMS2] {
            fill(c, r, table, 5 * 0x34);
            for k in 0..5 {
                let vtable = VTS + 0x40 * (r.next_u32() % 6);
                put32(c, table + MESH_SIZE * k + MESH_VTABLE, vtable);
            }
        }
        for k in 0..6 {
            let vtable = VTS + 0x40 * k;
            fill(c, r, vtable, 0x10);
            let adjustment = pick(r, &ADJUSTMENTS);
            let padding = r.next_u32() << 16;
            put32(c, vtable + MESH_EVALUATE, adjustment | padding);
            let method = if r.next_u32() % 2 == 0 {
                0x0035_1800
            } else {
                0x0035_1538
            };
            put32(c, vtable + MESH_EVALUATE + 4, method);
        }
    }

    // Branches: the mesh table pointer zero or not (a bad pointer with a count that does not loop,
    // none with a count that would), the count positive (1 to 4) or not (zero, the high bit,
    // all ones: no call); the float at +4 (common and edge floats) in `f12`; each item's v-table
    // slot 2 at the six adjustments, the two methods; the dirty flag always set; on odd seeds a
    // call changes what the body reads again (the count, the table, the time, the next item's
    // v-table, by `(seed / 2) % 16` of the four bits); `this` with a random upper half on one
    // seed in four; one seed in seven unwinds at one of the four calls (the flag stays).
    #[test]
    fn anim_object_v52_boundary() {
        run(old_v52, typed_v52, 0x0034_e348, 4, &|c, r, seed| {
            fill(c, r, THIS, 0x40);
            items(c, r);
            let count = pick(r, &COUNTS);
            let table = if count as i32 > 0 {
                pick(r, &[ITEMS, ITEMS, ITEMS, 0])
            } else {
                pick(r, &[ITEMS, 0, 0xdead_0000])
            };
            put32(c, THIS + ANIM_MESH_COUNT, count);
            put32(c, THIS + ANIM_MESHES, table);
            let time = fpick(r);
            put32(c, THIS + ANIM_TIME, time);
            if seed % 2 == 1 {
                put32(c, MUTATE, (seed / 2) % 16);
            }
            let (small, time, vtable) = (pick(r, &COUNTS[..5]), fpick(r), r.next_u32() % 6);
            put32(c, MUT, small);
            put32(c, MUT + 4, time);
            put32(c, MUT + 8, VTS + 0x40 * vtable);
            let this = junk(r, THIS);
            args64(c, &[this]);
        });
    }

    // --- AnimObject_AllocNodeInfo. ---------------------------------------------------------------

    wrapped!(old_alloc_node_info, ssx3_ee::s11::f_0034e448__generated);
    wrapped!(typed_alloc_node_info, a_anim_object_alloc_node_info);

    /// A scripted allocation result: none, or the arena (with a random upper half one time in
    /// four).
    fn arena_ret(r: &mut Rng, arena: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => 0,
            1 => (r.next_u32() as u64) << 32 | arena as u64,
            _ => arena as u64,
        }
    }

    // Branches: the node count of the definition (zero, 1 to 4, negative: no loop); entries with
    // and without a source (zero, small, the high bit, all ones, a pointer), so the mesh count
    // runs from zero (the table pointer cleared, no allocation) to four; the mesh table's
    // allocation (size from the count, whole name and flags, its result none or a pointer with a
    // random upper half, the count word at the pointer, each instance's v-table set to the base's
    // for `Clear` and the animated one for `ResetMatrix`, the table pointer stored after them);
    // the reference table (the count shifted by five, the result stored after the call); each
    // source given to the next instance, only for entries that have one; four overlays of the
    // body's own words (the node table inside the object, the definition at +0x38 and +0x40: the
    // node table pointer read before the count is cleared, the count read from the object); on
    // half of the seeds the calls change the definition (the count and the node table after the
    // mesh table's allocation, after `Clear`, after the references' allocation, after
    // `SetSource`) or the object's mesh table: the loop bounds and the node table are read again,
    // and the reference table's size gets the wrapping counts (forced small before the source
    // loop); `this` with a random upper half on one seed in four; one seed in seven unwinds at
    // one of the fourteen calls.
    #[test]
    fn anim_object_alloc_node_info_boundary() {
        run(
            old_alloc_node_info,
            typed_alloc_node_info,
            0x0034_e448,
            14,
            &|c, r, _| {
                fill(c, r, THIS, 0x40);
                fill(c, r, INSTANCE, 0x40);
                fill(c, r, DEF, 4);
                fill(c, r, ARENA, 0x100);
                fill(c, r, REFS_ARENA, 0x40);
                for table in [ENTRIES, ENTRIES2] {
                    fill(c, r, table, 0x20);
                    for k in 0..8 {
                        let source = pick(r, &SOURCES);
                        put32(c, table + ENTRY_SIZE * k + ENTRY_SRC, source);
                    }
                }
                let count = pick(r, &COUNTS);
                let (def, entries) = match r.next_u32() % 8 {
                    5 => (DEF, THIS + 0x28),
                    6 => (THIS + 0x40, ENTRIES),
                    7 => (THIS + 0x38, ENTRIES),
                    _ => (DEF, ENTRIES),
                };
                if entries == THIS + 0x28 {
                    for k in 0..4 {
                        let source = pick(r, &SOURCES);
                        put32(c, entries + ENTRY_SIZE * k + ENTRY_SRC, source);
                    }
                }
                put32(c, THIS + ANIM_INSTANCE, INSTANCE);
                put32(c, INSTANCE + INSTANCE_DEF, def);
                put32(c, DEF_AT, def);
                put32(c, def + DEF_COUNT, count);
                put32(c, def + DEF_ENTRIES, entries);
                let rets = [arena_ret(r, ARENA), arena_ret(r, REFS_ARENA)];
                put64(c, RETS, rets[0]);
                put64(c, RETS + 8, rets[1]);

                let mut mutate = if r.next_u32() % 2 == 1 {
                    r.next_u32() % 32
                } else {
                    0
                };
                let mut muts = [
                    pick(r, &COUNTS),
                    pick(r, &COUNTS),
                    pick(r, &[ENTRIES, ENTRIES2]),
                    pick(r, &[ENTRIES, ENTRIES2]),
                    pick(r, &COUNTS),
                    pick(r, &COUNTS),
                    MESHES2,
                ];
                if r.next_u32() % 2 == 0 {
                    muts[0] = pick(r, &BIG);
                    muts[4] = pick(r, &BIG);
                }
                // A positive count the source loop would run over RAM with is replaced by the
                // references' allocation.
                if muts[0] as i32 > 4 || muts[4] as i32 > 4 {
                    mutate |= 2;
                }
                for (i, v) in muts.into_iter().enumerate() {
                    put32(c, MUT + 4 * i as u32, v);
                }
                put32(c, MUTATE, mutate);
                let this = junk(r, THIS);
                args64(c, &[this]);
            },
        );
    }

    // --- ModifierBlock_Load. ---------------------------------------------------------------------

    wrapped!(old_load, ssx3_ee::s11::f_003536d8__generated);
    wrapped!(typed_load, a_modifier_block_load);

    /// The header's words: the flags, the root type, the kind, the two counts, then the 32 type
    /// bytes of the effects (from `of`).
    fn header(r: &mut Rng, fields: [u32; 5], of: &[u32]) -> [u32; 13] {
        let mut h = [0u32; 13];
        h[..5].copy_from_slice(&fields);
        for word in &mut h[5..] {
            for byte in 0..4 {
                *word |= pick(r, of) << (8 * byte);
            }
        }
        h
    }

    fn put_header(c: &mut Cpu, h: &[u32; 13]) {
        for (i, w) in h.iter().enumerate() {
            put32(c, WORDS + 4 * i as u32, *w);
        }
    }

    /// The calls `ModifierBlock_Load` makes for a header with a valid effect count (the stream
    /// read, an allocation and a constructor for each modifier, a push for each effect and rail).
    fn load_calls(h: &[u32; 13]) -> u32 {
        let (flags, root, kind) = (h[0], h[1], h[2]);
        let mut n = 1;
        for present in [
            flags & 1 != 0 && (1..=7).contains(&root),
            flags & 2 != 0,
            flags & 4 != 0,
            flags & 8 != 0 && kind == 1,
        ] {
            if present {
                n += 2;
            }
        }
        let effects = h[3] as i32;
        for i in 0..effects.max(0) as usize {
            let ty = (h[5 + i / 4] >> (8 * (i % 4))) as u8 as i8;
            n += if (1..=3).contains(&ty) { 3 } else { 1 };
        }
        n + 3 * (h[4] as i32).max(0) as u32
    }

    // Branches: the stream's `Read` of 0x34 bytes at the six adjustments, with `block` and the
    // stream whole (random upper halves stay); the four words cleared before it; the flag bits
    // in all combinations (and random high bits one time in three); the root type 1 to 7 (the
    // allocation size, name and constructor of each; the result's low word stored after the
    // call), zero, 8, the high bit and all ones (nothing allocated, nothing stored); the words at
    // +4 and +8 (their sizes, names and constructors); the word at +0xc only for kind 1; the
    // effect count (zero, 1 to 6, negative: no loop) with the type bytes (1, 2, 3: their own
    // allocation and constructor, a push of the result; 0, 4, 0x7f, 0x80 and 0xff: a push of
    // zero); the rail count (zero, 1 to 3, negative): allocation, constructor, push each; the
    // constructors get the stream whole as `a1`; one seed in seven unwinds at one of the calls.
    #[test]
    fn modifier_block_load_boundary() {
        run(old_load, typed_load, 0x0035_36d8, 0, &|c, r, seed| {
            fill(c, r, BLOCK, 0x20);
            let high = if r.next_u32() % 3 == 0 {
                r.next_u32() & 0xffff_fff0
            } else {
                0
            };
            let fields = [
                seed % 16 | high,
                pick(r, &[1, 2, 3, 4, 5, 6, 7, 0, 8, 0x8000_0001, 0xffff_ffff]),
                pick(r, &[1, 1, 0, 2, 0x8000_0001, 0xffff_ffff]),
                pick(r, &[0, 1, 2, 3, 4, 6, 0xffff_ffff, 0x8000_0000, 2, 3]),
                pick(r, &[0, 1, 2, 3, 0xffff_ffff, 1]),
            ];
            let h = header(r, fields, &[0, 1, 2, 3, 4, 0x7f, 0x80, 0xff, 1, 2, 3]);
            put_header(c, &h);
            unwind_at(c, seed, load_calls(&h));
            let (block, stream) = (junk(r, BLOCK), junk(r, STREAM));
            args64(c, &[block, stream]);
            maybe_stale::<ModifierBlock>(c, r, BLOCK);
        });
    }

    // Branches: the largest effect counts the header's 32 type bytes hold (32, 31, 17), the type
    // bytes the three effect classes and a byte with none (the push of zero), zero to two rails,
    // all four single words, each root type; the journal holds up to 111 calls; one seed in seven
    // unwinds in the middle of the effect loop.
    #[test]
    fn modifier_block_load_full_effects_boundary() {
        run(old_load, typed_load, 0x0035_36d8, 0, &|c, r, seed| {
            fill(c, r, BLOCK, 0x20);
            let fields = [
                pick(r, &[0xf, 0xf, 0x1, 0x2]),
                pick(r, &[1, 2, 3, 4, 5, 6, 7]),
                1,
                pick(r, &[32, 32, 31, 17]),
                pick(r, &[0, 1, 2]),
            ];
            let h = header(r, fields, &[1, 2, 3, 1, 2, 3, 0, 4]);
            put_header(c, &h);
            unwind_at(c, seed, load_calls(&h));
            let (block, stream) = (junk(r, BLOCK), junk(r, STREAM));
            args64(c, &[block, stream]);
            maybe_stale::<ModifierBlock>(c, r, BLOCK);
        });
    }

    /// A block whose allocation failed: Load leaves the words at address zero that a block gets,
    /// and no object.
    #[test]
    fn a_null_modifier_block_is_not_adopted() {
        let words = [BLOCK, 0].map(|block| {
            let mut c = fresh();
            let mut r = fakes::machine(&mut c, 0, MAGIC as u64 ^ 0x0035_36d8, 0);
            arm(&mut c);
            world(&mut c, &mut r, 0, 0);
            // What the calls answer, an allocation and a constructor by turns.
            for call in 0..8 {
                put64(&mut c, SCRIPT + 8 * call, 0x100 + call as u64);
            }
            put_header(&mut c, &[0xf, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            modifier_block_load(&mut c, block, STREAM as u64).unwrap();
            assert!(c.live_object::<ModifierBlock>(block).is_none());
            [BLOCK_ROOT, BLOCK_FIELD_4, BLOCK_FIELD_8, BLOCK_FIELD_C]
                .map(|field| c.bus.read32(block + field))
        });
        assert_eq!(words[0], words[1]);
        assert!(words[0].iter().all(|&word| word != 0));
    }

    // More effects than the header's 32 type bytes would read the old body's own saved registers
    // and the rest of its frame as type bytes, so there is nothing to compare it with: the typed
    // body halts. Typed only: the fatal hook marks the machine (the standard idiom), the call
    // fails after the header was read (the stream's `Read` ran once, the stack pointer is back,
    // the four words are still cleared and nothing was allocated).
    #[test]
    fn modifier_block_load_too_many_effects_halts() {
        const MARK: u32 = 0xdead_0b1d;
        for (seed, effects) in [33u32, 100, 0x7fff_ffff].into_iter().enumerate() {
            let mut c = fresh();
            let mut r = fakes::machine(&mut c, seed as u32, MAGIC as u64 ^ 0x0035_36d8, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
            c.cop0[0] = 0;
            arm(&mut c);
            world(&mut c, &mut r, seed as u32, 0);
            fill(&mut c, &mut r, BLOCK, 0x20);
            put_header(&mut c, &[0, 1, 1, effects, 0, 1, 1, 1, 1, 1, 1, 1, 1]);
            let sp = c.g[SP][0];
            let result = modifier_block_load(&mut c, BLOCK, STREAM as u64);
            assert!(result.is_err(), "count {effects:#x}: the call must halt");
            assert_eq!(c.cop0[0], MARK, "count {effects:#x}: the fatal hook ran");
            assert_eq!(
                c.bus.read32(COUNTER),
                1,
                "count {effects:#x}: only the read ran"
            );
            assert_eq!(
                c.g[SP][0], sp,
                "count {effects:#x}: the stack pointer is back"
            );
            for field in [BLOCK_ROOT, BLOCK_FIELD_4, BLOCK_FIELD_8, BLOCK_FIELD_C] {
                let word = c.bus.read32(BLOCK + field);
                assert_eq!(
                    word, 0,
                    "count {effects:#x}: the word at {field:#x} is cleared"
                );
            }
        }
    }

    // A mesh table larger than the guest RAM (more entries with a source than fit, each 0xd0
    // bytes) would run the old body's instance loop away over the whole address space, so there
    // is nothing to compare it with: the typed body halts. Typed only: the fatal hook marks the
    // machine, the call fails after the count loop (the count is stored, no allocation was made,
    // the table and reference pointers are untouched).
    #[test]
    fn anim_object_alloc_node_info_oversized_table_halts() {
        const MARK: u32 = 0xdead_0b1d;
        const SENTINEL: u32 = 0x1357_9bdf;
        const BIG_ENTRIES: u32 = DATA + 0x40000;
        let count = (RAM_SIZE as u32 - ARRAY_HEADER) / MESH_SIZE + 1;
        let mut c = fresh();
        let mut r = fakes::machine(&mut c, 1, MAGIC as u64 ^ 0x0034_e448, 0);
        c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
        c.cop0[0] = 0;
        arm(&mut c);
        world(&mut c, &mut r, 1, 0);
        fill(&mut c, &mut r, THIS, 0x40);
        fill(&mut c, &mut r, INSTANCE, 0x40);
        put32(&mut c, THIS + ANIM_INSTANCE, INSTANCE);
        put32(&mut c, INSTANCE + INSTANCE_DEF, DEF);
        put32(&mut c, DEF + DEF_COUNT, count);
        put32(&mut c, DEF + DEF_ENTRIES, BIG_ENTRIES);
        for i in 0..count {
            put32(&mut c, BIG_ENTRIES + ENTRY_SIZE * i + ENTRY_SRC, 1);
        }
        put32(&mut c, THIS + ANIM_MESHES, SENTINEL);
        put32(&mut c, THIS + ANIM_REFS, SENTINEL);
        let result = anim_object_alloc_node_info(&mut c, THIS);
        assert!(result.is_err(), "the call must halt");
        assert_eq!(c.cop0[0], MARK, "the fatal hook ran");
        assert_eq!(c.bus.read32(COUNTER), 0, "no allocation was made");
        assert_eq!(
            c.bus.read32(THIS + ANIM_MESH_COUNT),
            count,
            "the count was stored"
        );
        assert_eq!(
            c.bus.read32(THIS + ANIM_MESHES),
            SENTINEL,
            "the table is untouched"
        );
        assert_eq!(
            c.bus.read32(THIS + ANIM_REFS),
            SENTINEL,
            "the references are untouched"
        );
    }
}
