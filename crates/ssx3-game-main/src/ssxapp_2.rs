//! `ssxapp_2` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-2`; cluster n45 list E): the visible-set gather, visibility
//! classification/collection, the 2D crowd renderer, the replay save and instance binding, and
//! the world-trigger manager teardown.
//!
//! The Nash visibility state, the crowd manager, the graphics render context and stream/save
//! objects stay in guest RAM at their real layouts and are reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies'). Count arguments and the instance-bind part/bone arguments keep their whole 64-bit
//! signed comparisons; pointers and counts read with `lw` are sign-extended. The collect and
//! classify passes do the work of the VU0 visibility microprograms (0xef0/0xdb8) on values, one
//! `CullPass` per pass; an item's answer files it when the next one is classified.
//!
//! Floats: no arithmetic is performed here. `CrowdMan2d_RenderSprites` writes
//! the sprite argument vectors as raw words (`1.0f` and `100.0f`). The old FPU scratch registers
//! (`f0..f6`, `f12`/`f13` untouched) are not reproduced.
//!
//! The GS state packet of `CrowdMan2d_RenderSprites` copies the state template into the packet
//! cursor with the old unaligned word stores; the old dead copy of the previous packet to
//! `cursor + 0x14` (immediately overwritten by the template) is omitted.
//!
//! `Nash_GatherVisible` (0x0022add8, cluster n45 list E) fills the `sWorld` visible set that the
//! typed `GameModule_Render` lends it. The camera matrix it used to receive through a hidden
//! out-pointer into its frame (graphics vtable slot 43) is now an owned value
//! (`world_to_clip_matrix`, over `ssx3_game_render::model_view::world_to_clip_matrix_value`);
//! the only stack buffer left is the cull context it fills and lends, read-only, to
//! `Nash_CullNode`. Its callees (the occlusion builder, the matrix upload, the cull, collect and
//! classify passes) stay calls by address.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), VU0/FPU register leftovers outside the explicit microprogram inputs and
//! results, the LO/HI of the temporary section-offset multiply in `Nash_CollectPatches`, the
//! incidental `v0` of void paths, and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::guest::Addr;
use crate::nash_culling::{CullPass, EMITTER_LISTS, INSTANCE_LISTS, PATCH_LISTS, file_waiting};
use crate::ssxapp::CrowdMan2d;
use crate::ssxapp::{nash_classify_instance, nash_classify_patch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::OcclusionMan;
use ssx3_game_render::model_view::{Row, world_to_clip_matrix_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_TRIGGER_MANAGER_DTOR: u32 = 0x002b_5988;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const CROWD_MAN2D_CLEAR_SLOT: u32 = 0x0022_9b90;
const OCCLUSION_MAN_BUILD_VISIBLE: u32 = 0x0024_25c0;
const VU0_UPLOAD_MATRIX_PAIR: u32 = 0x0022_9f30;
const NASH_EMPTY_HOOK: u32 = 0x0022_9f80;
const NASH_CULL_NODE: u32 = 0x0022_a830;
const NASH_COLLECT_PATCHES: u32 = 0x0022_a698;
const NASH_COLLECT_INSTANCES: u32 = 0x0022_a5a0;
const NASH_COLLECT_EFFECTS: u32 = 0x0022_a770;
const NASH_CLASSIFY_PATCHES: u32 = 0x0022_a408;
const NASH_CLASSIFY_INSTANCES: u32 = 0x0022_a368;
const NASH_CLASSIFY_EFFECTS: u32 = 0x0022_a4a8;
/// `PS2GraphicsMan_GetWorldToClipMatrix`, the one implementation of graphics slot 43.
const GET_WORLD_TO_CLIP_MATRIX: u32 = 0x0039_53b8;

// --- Guest globals, data and field offsets. ----------------------------------------------------

/// `gp + 0x21e4` (`D_004A52D4`): the world-trigger manager pointer.
const GP_WORLD_TRIGGER_MANAGER: u32 = 0x21e4;
/// `gp + 0x2a90`: the graphics render context.
const GP_RENDER_CONTEXT: u32 = 0x2a90;
/// `gp - 0x854` (`D_004A289C`): the graphics manager. Its vtable pointer is at `+0x10d8`
/// (slot 43, the world-to-clip matrix, at `vt+0x158`), its world view matrix at `+0x5800`.
pub(crate) const GP_GRAPHICS: u32 = 0x854;
pub(crate) const GFX_VTABLE: u32 = 0x10d8;
pub(crate) const GFX_SLOT_WORLD_TO_CLIP: u32 = 0x158;
const GFX_WORLD_MATRIX: u32 = 0x5800;

/// `Nash_GatherVisible`'s `sWorld` (the visible set): the occlusion manager, the hook argument,
/// the camera (world-to-clip) and world matrices, the section tables (`NASH_SECTION_HOLDER`),
/// the fully visible and partially visible node lists (a count, then node pairs), and every
/// list count the pass clears, in the original store order.
const NASH_OCCLUSION: u32 = 0x00;
const NASH_HOOK_ARG: u32 = 0x04;
const NASH_VIEW_MATRIX: u32 = 0x10;
const NASH_WORLD_MATRIX: u32 = 0x50;
const NASH_VISIBLE_COUNT: u32 = 0x94;
const NASH_VISIBLE: u32 = 0x98;
const NASH_PARTIAL_COUNT: u32 = 0x1098;
const NASH_PARTIAL: u32 = 0x109c;
const NASH_CLEARED: [u32; 13] = [
    0x94, 0x1098, 0x209c, 0x40a0, 0x50a8, 0x70ac, 0x78b4, 0x7abc, 0x7bc0, 0x7fc4, 0x50a4, 0x78b0,
    0x7ab8,
];
/// The eight octant roots: cell at +0, node at +0x10, `0x14` bytes apart.
const ROOT_NODE: u32 = 0x10;
const ROOT_SIZE: u32 = 0x14;
const ROOT_COUNT: u32 = 8;
/// The cull context lent to `Nash_CullNode`: `{world, occlusion, mask, inside}`.
const CULL_CONTEXT_BYTES: u32 = 0x10;
const CULL_WORLD: u32 = 0x0;
const CULL_OCCLUSION: u32 = 0x4;
const CULL_MASK: u32 = 0x8;
const CULL_INSIDE: u32 = 0xc;

/// The GS state template copied into each crowd sprite packet.
const STATE_TEMPLATE: u32 = 0x0050_1420;
const PACKET_SIZE: u32 = 0x14;

/// Render context fields: packet cursor, crowd texture word, drawer vtable pointer.
const CTX_PACKET: u32 = 0xe84;
const CTX_CROWD_TEXTURE: u32 = 0x1054;
const CTX_DRAWER: u32 = 0x10d8;
/// The drawer's sprite method slot (`{ i16 delta; u16; u32 fn }`).
const DRAWER_SPRITE_SLOT: u32 = 0x270;

/// Crowd sprite records (`40` records of `0x20` bytes from `self+0x2220`).
const CROWD_SPRITES: u32 = 0x2220;
const CROWD_SPRITE_VISIBLE: u32 = 0x10;
const CROWD_SPRITE_SIZE: u32 = 0x20;
const CROWD_SPRITE_COUNT: u32 = 40;
/// Argument vectors laid out on the old stack frame: uv0 at +0, uv1 at +0x10, colour at +0x20,
/// size at +0x30.
const SPRITE_UV0: u32 = 0x00;
const SPRITE_UV1: u32 = 0x10;
const SPRITE_COLOR: u32 = 0x20;
const SPRITE_SIZE: u32 = 0x30;
const ONE_F32_BITS: u32 = 0x3f80_0000;
const HUNDRED_F32_BITS: u32 = 0x42c8_0000;

/// Crowd instance slots at `self+8` (`64` words) and the replay save block.
#[cfg(test)]
const CROWD_SLOTS: u32 = 0x08;
const CROWD_SLOT_COUNT: u32 = 64;
const CROWD_SAVE_OFFSET: u32 = 0x08;
const CROWD_SAVE_SIZE: u64 = 0x200;

/// The lists the collectors append to: a count, then the items.
const NASH_EMITTER_COUNT: u32 = EMITTER_LISTS.whole;
const NASH_EMITTERS: u32 = NASH_EMITTER_COUNT + 4;
const NASH_LIGHT_COUNT: u32 = 0x7bc0;
const NASH_LIGHTS: u32 = 0x7bc4;
pub(crate) const NASH_SECTION_HOLDER: u32 = 0x90;
const NASH_PATCH_COUNT: u32 = PATCH_LISTS.whole;
const NASH_PATCHES: u32 = NASH_PATCH_COUNT + 4;
/// A visible/node pair: source pointer at +0, clip/frustum word at +4, `8` bytes apart.
pub(crate) const PAIR_NODE: u32 = 0x00;
pub(crate) const PAIR_CLIP: u32 = 0x04;
pub(crate) const PAIR_SIZE: u32 = 0x08;
/// A world node: patch list head at +0x24, effect list head at +0x28.
const NODE_PATCHES: u32 = 0x24;
const NODE_EFFECTS: u32 = 0x28;
const NODE_TYPE: u32 = 0x08;
/// An effect: next at +0, kind at +8, bounding sphere at +0x50.
const FX_KIND: u32 = 0x08;
const FX_SPHERE: u32 = 0x50;
const KIND_EMITTER: u64 = 7;
const KIND_LIGHT: u64 = 8;
/// A patch: next at +0, sphere at +0x140, section byte at +0x155, logical section at +0x156.
pub(crate) const PATCH_SPHERE: u32 = 0x140;
pub(crate) const PATCH_SECTION: u32 = 0x155;
pub(crate) const PATCH_LOGICAL: u32 = 0x156;
/// Section tables: holder -> tables; section entry (`8` bytes) state at +0x24, logical entry
/// (`0x18` bytes) state at +0x3f0.
pub(crate) const SECTION_STATE: u32 = 0x24;
pub(crate) const LOGICAL_STATE: u32 = 0x3f0;
const SECTION_ACTIVE: u32 = 6;
const LOGICAL_ACTIVE: u32 = 3;
pub(crate) const LOGICAL_STRIDE: u32 = 0x18;

/// An item (8 bytes): model at +0, argument at +4; the model's node list head is at +0x28.
const ITEM_MODEL: u32 = 0x00;
const ITEM_ARG: u32 = 0x04;
const ITEM_SIZE: u32 = 0x08;
const MODEL_NODE_HEAD: u32 = 0x28;
/// A visible-list entry (8 bytes): source at +0, frustum at +4; source heads: instance +0x20,
/// patch +0x24.
const LIST_SRC: u32 = 0x00;
const LIST_FRUSTUM: u32 = 0x04;
const LIST_SIZE: u32 = 0x08;
pub(crate) const SRC_INSTANCE_HEAD: u32 = 0x20;
const SRC_PATCH_HEAD: u32 = 0x24;

/// `Nash_ClassifyEffect` node box (`boxMin` at +0x68, `boxMax` at +0x74) and sphere at +0x50.
const NODE_BOX_MIN: u32 = 0x68;
const NODE_SPHERE: u32 = 0x50;

/// `World_GetInstance` lookup chain (`HandleToModel` in `CrowdMan2d_BindInstanceFrame`).
const WORLD_MANAGER: u32 = 0x00;
const MANAGER_TABLES: u32 = 0x08;
const TABLE_ENTRIES: u32 = 0x1c;
const MODEL_SKEL: u32 = 0x80;
const MODEL_POSE: u32 = 0x94;
const SKEL_COUNT: u32 = 0x04;
const SKEL_PARTS: u32 = 0x08;
const PART_REF_PART: u32 = 0x04;
const PART_COUNT: u32 = 0x1c;
const PART_BONES: u32 = 0x20;
const POSE_BONES: u32 = 0x04;
const CROWD_POSE_BONE: u32 = 0x0053_6690;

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

/// Patches reject negative logical ids before this check. Instances use the
/// signed offset and can also bypass both checks with section 0xff.
pub(crate) fn section_active(
    c: &mut Cpu,
    tables: u32,
    section: u32,
    logical: impl FnOnce(&mut Cpu) -> i32,
) -> bool {
    let entry = tables.wrapping_add(section << 3);
    if c.bus.read32(entry.wrapping_add(SECTION_STATE)) != SECTION_ACTIVE {
        return false;
    }
    let logical_entry = tables.wrapping_add((logical(c) as u32).wrapping_mul(LOGICAL_STRIDE));
    c.bus.read32(logical_entry.wrapping_add(LOGICAL_STATE)) == LOGICAL_ACTIVE
}

/// Are the sections of `patch` loaded? A patch without a logical section is never drawn.
pub(crate) fn active_patch(c: &mut Cpu, set: u32, patch: u32) -> bool {
    let holder = c.bus.read32(set.wrapping_add(NASH_SECTION_HOLDER));
    let tables = c.bus.read32(holder);
    let logical = c.lh(patch.wrapping_add(PATCH_LOGICAL)) as i32;
    let section = c.lbu(patch.wrapping_add(PATCH_SECTION)) as u32;
    logical >= 0 && section_active(c, tables, section, |_| logical)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (`sp` restored on completion).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- Nash_ClassifyEffect (0x0022a270). ---------------------------------------------------------

/// `void Nash_ClassifyEffect(Nash* self, Node* node, u32 occluders)` (0x22a270): test the box and
/// sphere of `node`, an emitter, and file the emitter before it by its answer. A null node only
/// files the last one.
pub(crate) fn nash_classify_effect(
    c: &mut Cpu,
    pass: &mut CullPass,
    this: u32,
    node: u64,
    occluders: u32,
) {
    let answer = pass.answer();
    let item = node as u32;
    if node != 0 {
        pass.test_item(
            c,
            item.wrapping_add(NODE_BOX_MIN),
            item.wrapping_add(NODE_SPHERE),
            occluders,
        );
    }
    file_waiting(c, this, &EMITTER_LISTS, answer, item);
}

// --- WorldTriggerManager_DestroyInstance (0x002b4b48). -----------------------------------------

/// `void WorldTriggerManager_DestroyInstance(void)` (0x2b4b48): when the manager pointer at
/// `gp+0x21e4` is non-null, destroy it with flavour `3` (`WorldTriggerManager_dtor`), then clear
/// the pointer.
pub fn world_trigger_manager_destroy_instance(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_add(GP_WORLD_TRIGGER_MANAGER));
    if mgr != 0 {
        let _ = call_full(c, WORLD_TRIGGER_MANAGER_DTOR, [mgr, 3, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(gp.wrapping_add(GP_WORLD_TRIGGER_MANAGER), 0);
    Ok(())
}

// --- Vu0_UploadMatrixPair (0x00229f30). --------------------------------------------------------

/// `void Vu0_UploadMatrixPair(const Mat4* a, const Mat4* b)` (0x229f30): store both 4x4 matrices
/// to VU0 data memory from qword 0x40 (`vi1 = 0x40`, eight `vsqi`). Leaves `v0 = 0x40`.
pub fn vu0_upload_matrix_pair(c: &mut Cpu, first: u32, second: u32) -> u64 {
    c.vu0().write_ctrl(1, 0x40);
    for matrix in [first, second] {
        for k in 0..4u32 {
            c.lqc2(1 + k as usize, matrix.wrapping_add(0x10 * k));
        }
        for vf in 1..=4u8 {
            c.vu0().sqi(0b1111, vf, 1);
        }
    }
    0x40
}

// --- Nash_CollectPatches (0x0022a698). ---------------------------------------------------------

/// `void Nash_CollectPatches(Nash* this, NodePair* nodes, u64 count)` (0x22a698): walk the
/// node pairs, append each patch whose section/logical-section states are active (6 and 3) and
/// which is not hidden by one of the node's occluders.
pub fn nash_collect_patches(c: &mut Cpu, this: u32, nodes: u32, count: u64) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut pair = nodes;
    let patches_base = this.wrapping_add(NASH_PATCHES);
    let mut pass = CullPass::load(c);
    loop {
        let node = c.lw(pair.wrapping_add(PAIR_NODE)) as u32;
        remaining = sx((remaining as u32).wrapping_sub(1));
        let mut patch = c.lw(node.wrapping_add(NODE_PATCHES));
        let next_pair = pair.wrapping_add(PAIR_SIZE);
        if patch != 0 {
            loop {
                let occluders = c.lw(pair.wrapping_add(PAIR_CLIP)) as u32;
                if active_patch(c, this, patch as u32) {
                    let sphere = (patch as u32).wrapping_add(PATCH_SPHERE);
                    if occluders == 0 || !pass.hidden(c, sphere, occluders) {
                        let n = c.lw(this.wrapping_add(NASH_PATCH_COUNT));
                        let slot = patches_base.wrapping_add((n as u32).wrapping_shl(2));
                        c.sw(slot, patch);
                        c.sw(
                            this.wrapping_add(NASH_PATCH_COUNT),
                            sx((n as u32).wrapping_add(1)),
                        );
                    }
                }
                patch = c.lw(patch as u32);
                if patch == 0 {
                    break;
                }
            }
        }
        pair = next_pair;
        if (remaining as i64) <= 0 {
            break;
        }
    }
    pass.publish(c);
}

// --- CrowdMan2d_RenderSprites (0x229ba8). ------------------------------------------------------

/// Append the GS state packet at the render context's packet cursor (`ctx+0xe84`) and advance
/// the cursor by `0x14` bytes: copy the `0x14`-byte state template, write the crowd texture
/// word into the low half of the packet's `+0x10` word, then patch the header words in the old
/// body's order. (The old body's copy of the previous packet to the new slot is immediately
/// overwritten by the template, so only the final template bytes are written.)
fn append_state_packet(c: &mut Cpu, ctx: u32) {
    let cur = c.lw(ctx.wrapping_add(CTX_PACKET)) as u32;
    let base = cur.wrapping_add(PACKET_SIZE);
    c.sw(ctx.wrapping_add(CTX_PACKET), sx(base));
    let t0 = Addr(STATE_TEMPLATE).read_u64_unaligned(c);
    let t1 = Addr(STATE_TEMPLATE.wrapping_add(8)).read_u64_unaligned(c);
    let word10 = c.lw(STATE_TEMPLATE.wrapping_add(0x10));
    Addr(base).write_u64_unaligned(c, t0);
    Addr(base.wrapping_add(8)).write_u64_unaligned(c, t1);
    c.sw(base.wrapping_add(0x10), word10);
    let texture = c.lw(ctx.wrapping_add(CTX_CROWD_TEXTURE));
    c.sh(base.wrapping_add(0x10), texture);
    let patch = |c: &mut Cpu, off: u32, mask: u32, or: u32| {
        let at = base.wrapping_add(off);
        let v = ((c.lw(at) as u32) & mask) | or;
        c.sw(at, sx(v));
    };
    patch(c, 0, 0xffff_fff3, 0x0000_000c);
    patch(c, 4, 0xffbfffff, 0x0040_0000);
    patch(c, 4, 0xfe7f_ffff, 0);
    patch(c, 4, 0xffcf_ffff, 0);
    patch(c, 4, 0xfff0_0fff, 0x0001_4000);
    patch(c, 4, 0xffff_fffc, 0x0000_0001);
    patch(c, 8, 0xe000_03ff, 0);
    patch(c, 8, 0xffff_fc1f, 0x0000_0080);
    patch(c, 4, 0xffff_ff83, 0x0000_001c);
}

/// `void CrowdMan2d_RenderSprites(CrowdMan2d* self)` (0x229ba8): draw the 40 2D crowd sprites.
/// For each visible record (`+0x10` count > 0), lazily append one GS state packet, then call
/// the drawer's sprite slot (`vt+0x270`, receiver `ctx + delta`) with the record position, the
/// `100x100` size, zero UVs, unit UV size and white; after the last visible sprite step the
/// packet cursor back by `0x14` when a packet was pushed.
pub fn crowd_man_2d_render_sprites(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let ctx = c.lw(gp.wrapping_add(GP_RENDER_CONTEXT)) as u32;
    with_stack(c, 0x40, |c, base| {
        c.sw(base.wrapping_add(SPRITE_UV0), 0);
        c.sw(base.wrapping_add(SPRITE_UV0 + 4), 0);
        for off in [0x10, 0x14, 0x20, 0x24, 0x28, 0x2c] {
            c.sw(base.wrapping_add(off), ONE_F32_BITS as u64);
        }
        c.sw(base.wrapping_add(SPRITE_SIZE), HUNDRED_F32_BITS as u64);
        c.sw(base.wrapping_add(SPRITE_SIZE + 4), HUNDRED_F32_BITS as u64);

        let mut pushed = false;
        for i in 0..CROWD_SPRITE_COUNT {
            let record = this
                .wrapping_add(CROWD_SPRITES)
                .wrapping_add(i.wrapping_mul(CROWD_SPRITE_SIZE));
            let visible = c.lw(record.wrapping_add(CROWD_SPRITE_VISIBLE));
            if (visible as i64) > 0 {
                if !pushed {
                    pushed = true;
                    append_state_packet(c, ctx);
                }
                let vt = c.lw(ctx.wrapping_add(CTX_DRAWER)) as u32;
                let delta = c.lh(vt.wrapping_add(DRAWER_SPRITE_SLOT));
                let target = c.lw(vt.wrapping_add(DRAWER_SPRITE_SLOT + 4)) as u32;
                let recv = sx(ctx.wrapping_add(delta as u32));
                let _ = call_full(
                    c,
                    target,
                    [
                        recv,
                        sx(record),
                        sx(base.wrapping_add(SPRITE_SIZE)),
                        sx(base.wrapping_add(SPRITE_UV0)),
                        sx(base.wrapping_add(SPRITE_UV1)),
                        sx(base.wrapping_add(SPRITE_COLOR)),
                        0,
                        0,
                    ],
                )?;
            }
        }
        if pushed {
            let cur = c.lw(ctx.wrapping_add(CTX_PACKET)) as u32;
            c.sw(
                ctx.wrapping_add(CTX_PACKET),
                sx(cur.wrapping_sub(PACKET_SIZE)),
            );
        }
        Ok(())
    })
}

// --- Nash_ClassifyEffects (0x0022a4a8). --------------------------------------------------------

/// `void Nash_ClassifyEffects(Nash* self, Item* items, u64 n)` (0x22a4a8): for each item walk the
/// model's node list (`model+0x28`): type-7 nodes go to `Nash_ClassifyEffect(self, node,
/// item->arg)`, type-8 nodes are appended to the light/node list (`+0x7bc0`/`+0x7bc4`). Then, if
/// the last emitter still waits, file it.
pub fn nash_classify_effects(c: &mut Cpu, this: u32, items: u32, count: u64) {
    let mut pass = CullPass::load(c);
    let mut remaining = count;
    let mut item_ptr = items;
    if (remaining as i64) > 0 {
        loop {
            let item = item_ptr;
            let model = c.lw(item.wrapping_add(ITEM_MODEL)) as u32;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let mut node = c.lw(model.wrapping_add(MODEL_NODE_HEAD));
            let next_item = item.wrapping_add(ITEM_SIZE);
            if node != 0 {
                loop {
                    let kind = c.lw((node as u32).wrapping_add(NODE_TYPE));
                    if kind == KIND_EMITTER {
                        let a = c.lw(item.wrapping_add(ITEM_ARG));
                        nash_classify_effect(c, &mut pass, this, node, a as u32);
                    } else if kind == KIND_LIGHT {
                        let n = c.lw(this.wrapping_add(NASH_LIGHT_COUNT));
                        let slot = this
                            .wrapping_add(NASH_LIGHTS)
                            .wrapping_add((n as u32).wrapping_shl(2));
                        c.sw(slot, node);
                        c.sw(
                            this.wrapping_add(NASH_LIGHT_COUNT),
                            sx((n as u32).wrapping_add(1)),
                        );
                    }
                    node = c.lw(node as u32);
                    if node == 0 {
                        break;
                    }
                }
            }
            item_ptr = next_item;
            if (remaining as i64) <= 0 {
                break;
            }
        }
    }
    if c.lw(this.wrapping_add(EMITTER_LISTS.pending)) != 0 {
        nash_classify_effect(c, &mut pass, this, 0, 0);
    }
    pass.publish(c);
}

// --- Nash_CollectEffects (0x0022a770). ---------------------------------------------------------

/// `void Nash_CollectEffects(Nash* this, NodePair* nodes, u64 count)` (0x22a770): walk the
/// visible node pairs' effect lists (`node+0x28`): type-7 emitters are appended to
/// `+0x78b4`/`+0x78b8` unless one of the node's occluders hides them; type-8
/// lights are always appended to `+0x7bc0`/`+0x7bc4`; other kinds are skipped.
pub fn nash_collect_effects(c: &mut Cpu, this: u32, nodes: u32, count: u64) {
    if (count as i64) <= 0 {
        return;
    }
    let mut remaining = count;
    let mut pair = nodes;
    let mut pass = CullPass::load(c);
    loop {
        let node = c.lw(pair) as u32;
        remaining = sx((remaining as u32).wrapping_sub(1));
        let mut fx = c.lw(node.wrapping_add(NODE_EFFECTS));
        let next_pair = pair.wrapping_add(PAIR_SIZE);
        if fx != 0 {
            loop {
                let kind = c.lw((fx as u32).wrapping_add(FX_KIND));
                let append_emitter = if kind == KIND_EMITTER {
                    let occluders = c.lw(pair.wrapping_add(PAIR_CLIP)) as u32;
                    let sphere = (fx as u32).wrapping_add(FX_SPHERE);
                    occluders == 0 || !pass.hidden(c, sphere, occluders)
                } else {
                    false
                };
                if append_emitter {
                    let n = c.lw(this.wrapping_add(NASH_EMITTER_COUNT));
                    let slot = this
                        .wrapping_add(NASH_EMITTERS)
                        .wrapping_add((n as u32).wrapping_shl(2));
                    c.sw(slot, fx);
                    c.sw(
                        this.wrapping_add(NASH_EMITTER_COUNT),
                        sx((n as u32).wrapping_add(1)),
                    );
                } else if kind == KIND_LIGHT {
                    let n = c.lw(this.wrapping_add(NASH_LIGHT_COUNT));
                    let slot = this
                        .wrapping_add(NASH_LIGHTS)
                        .wrapping_add((n as u32).wrapping_shl(2));
                    c.sw(slot, fx);
                    c.sw(
                        this.wrapping_add(NASH_LIGHT_COUNT),
                        sx((n as u32).wrapping_add(1)),
                    );
                }
                fx = c.lw(fx as u32);
                if fx == 0 {
                    break;
                }
            }
        }
        pair = next_pair;
        if (remaining as i64) <= 0 {
            break;
        }
    }
    pass.publish(c);
}

// --- Nash_ClassifyInstances (0x0022a368). ------------------------------------------------------

/// `void Nash_ClassifyInstances(Nash* self, List* lists, u64 count)` (0x22a368): for each list
/// call `Nash_ClassifyInstance(self, node, list->frustum)` for every node of `list->src+0x20`,
/// then file the last one when it still waits.
pub fn nash_classify_instances(c: &mut Cpu, this: u32, lists: u32, count: u64) {
    let mut pass = CullPass::load(c);
    let mut remaining = count;
    let mut list_ptr = lists;
    if (remaining as i64) > 0 {
        loop {
            let list = list_ptr;
            let src = c.lw(list.wrapping_add(LIST_SRC)) as u32;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let mut node = c.lw(src.wrapping_add(SRC_INSTANCE_HEAD));
            let next_list = list.wrapping_add(LIST_SIZE);
            if node != 0 {
                let mut occluders = c.lw(list.wrapping_add(LIST_FRUSTUM)) as u32;
                loop {
                    nash_classify_instance(c, &mut pass, this, node, occluders);
                    node = c.lw(node as u32);
                    if node == 0 {
                        break;
                    }
                    occluders = c.lw(list.wrapping_add(LIST_FRUSTUM)) as u32;
                }
            }
            list_ptr = next_list;
            if (remaining as i64) <= 0 {
                break;
            }
        }
    }
    if c.lw(this.wrapping_add(INSTANCE_LISTS.pending)) != 0 {
        nash_classify_instance(c, &mut pass, this, 0, 0);
    }
    pass.publish(c);
}

// --- Nash_ClassifyPatches (0x0022a408). --------------------------------------------------------

/// `void Nash_ClassifyPatches(Nash* self, List* lists, u64 count)` (0x22a408): for each list call
/// `Nash_ClassifyPatch(self, node, list->frustum)` for every node of `list->src+0x24`, then file
/// the last one when it still waits.
pub fn nash_classify_patches(c: &mut Cpu, this: u32, lists: u32, count: u64) {
    let mut pass = CullPass::load(c);
    let mut remaining = count;
    let mut list_ptr = lists;
    if (remaining as i64) > 0 {
        loop {
            let list = list_ptr;
            let src = c.lw(list.wrapping_add(LIST_SRC)) as u32;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let mut node = c.lw(src.wrapping_add(SRC_PATCH_HEAD));
            let next_list = list.wrapping_add(LIST_SIZE);
            if node != 0 {
                let mut occluders = c.lw(list.wrapping_add(LIST_FRUSTUM)) as u32;
                loop {
                    nash_classify_patch(c, &mut pass, this, node, occluders);
                    node = c.lw(node as u32);
                    if node == 0 {
                        break;
                    }
                    occluders = c.lw(list.wrapping_add(LIST_FRUSTUM)) as u32;
                }
            }
            list_ptr = next_list;
            if (remaining as i64) <= 0 {
                break;
            }
        }
    }
    if c.lw(this.wrapping_add(PATCH_LISTS.pending)) != 0 {
        nash_classify_patch(c, &mut pass, this, 0, 0);
    }
    pass.publish(c);
}

// --- CrowdMan2d_Remove (0x002297d8). -----------------------------------------------------------

/// `void CrowdMan2d_Remove(CrowdMan2d* self, u64 handle)` (0x2297d8): scan the 64 slot words at
/// `self+8` for `handle` (whole 64-bit compare of the sign-extended slot word), clear the first
/// match with `CrowdMan2d_ClearSlot(self, index)` and return its result; 0 when none matches.
pub fn crowd_man2d_remove(c: &mut Cpu, this: u32, handle: u64) -> R<u64> {
    let ids = c.read_object::<CrowdMan2d, _>(this, |m| m.ids);
    for i in 0..CROWD_SLOT_COUNT {
        if sx(ids[i as usize] as u32) == handle {
            return call_full(
                c,
                CROWD_MAN2D_CLEAR_SLOT,
                [sx(this), sx(i), 0, 0, 0, 0, 0, 0],
            );
        }
    }
    Ok(0)
}

// --- CrowdMan2d_SaveState (0x00229e20). --------------------------------------------------------

/// `void CrowdMan2d_SaveState(CrowdMan2d* self, Stream* s)` (0x229e20): call the stream's
/// virtual write method (vtable slot `{ delta at +8, fn at +0xc }`) with
/// `this = s + delta`, `data = self+8`, `size = 0x200`.
pub fn crowd_man2d_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    // The stream writes the id words from guest RAM: release the manager to it.
    c.release_object(this);
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(8));
    let target = c.lw(vt.wrapping_add(0x0c)) as u32;
    let recv = sx(stream.wrapping_add(delta as u32));
    let _ = call_full(
        c,
        target,
        [
            recv,
            sx(this.wrapping_add(CROWD_SAVE_OFFSET)),
            CROWD_SAVE_SIZE,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- CrowdMan2d_BindInstanceFrame (0x00229820). ------------------------------------------------

/// `void CrowdMan2d_BindInstanceFrame(this, handle, part, bone)` (0x229820): resolve the model
/// through `World_GetInstance()` and the two-level handle table (low byte selects a table, the
/// next byte indexes it; entries hold `model >> 2` in bits 8..31). If the model exists and
/// `part`/`bone` (whole signed 64-bit compares) are in range, write `0x536690` into
/// `(model->pose + 4)[*(short*)(part->bones[bone])]`.
pub fn crowd_man2d_bind_instance_frame(c: &mut Cpu, handle: u32, part: u64, bone: u64) -> R<()> {
    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
    let manager = c.lw(world.wrapping_add(WORLD_MANAGER)) as u32;
    let tables = c.lw(manager.wrapping_add(MANAGER_TABLES)) as u32;
    let table = c.lw(tables.wrapping_add((handle & 0xff).wrapping_mul(4))) as u32;
    if table != 0 {
        let entries = c.lw(table.wrapping_add(TABLE_ENTRIES)) as u32;
        let entry_index = (handle >> 8).wrapping_mul(4);
        let word = c.lw(entries.wrapping_add(entry_index)) as u32;
        let packed = word >> 8;
        let model = sx(packed.wrapping_shl(2)) as u32;
        if model != 0 {
            let skel = c.lw(model.wrapping_add(MODEL_SKEL)) as u32;
            let pose = c.lw(model.wrapping_add(MODEL_POSE)) as u32;
            let count = c.lw(skel.wrapping_add(SKEL_COUNT));
            let parts = c.lw(skel.wrapping_add(SKEL_PARTS)) as u32;
            if (part as i64) < (count as i64) {
                let part_ref = parts.wrapping_add((part as u32).wrapping_shl(4));
                let p = c.lw(part_ref.wrapping_add(PART_REF_PART)) as u32;
                let p_count = c.lw(p.wrapping_add(PART_COUNT));
                if (bone as i64) < (p_count as i64) {
                    let bones = c.lw(p.wrapping_add(PART_BONES)) as u32;
                    let bone_word = c.lw(bones.wrapping_add((bone as u32).wrapping_shl(2))) as u32;
                    let index = c.lh(bone_word) as u32;
                    let dst = pose.wrapping_add(POSE_BONES);
                    let slot = dst.wrapping_add(index.wrapping_shl(2));
                    c.sw(slot, CROWD_POSE_BONE as u64);
                }
            }
        }
    }
    Ok(())
}

// --- The graphics view matrix (graphics vtable slot 43). ---------------------------------------

/// The world-to-clip matrix of the graphics manager `gfx` (`gfx->v43()`): the slot's adjusted
/// `this` goes to the owned core of its one implementation,
/// `PS2GraphicsMan_GetWorldToClipMatrix` (the vtable at `gfx + 0x10d8` is the executable's
/// read-only 0x493260 and the base class's slot is a pure virtual). Any other target halts with a
/// message. The rows come back as Rust values (no out-matrix on the stack); VF1..VF4 hold them.
pub(crate) fn world_to_clip_matrix(c: &mut Cpu, gfx: u32) -> R<[Row; 4]> {
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE));
    let slot = VSlot::read(c, vt, GFX_SLOT_WORLD_TO_CLIP);
    if slot.func as u32 != GET_WORLD_TO_CLIP_MATRIX {
        let pc = c.pc;
        (c.hooks.fatal)(
            c,
            pc,
            "graphics vtable slot 43 is not PS2GraphicsMan_GetWorldToClipMatrix",
        );
        return Err(Unwound);
    }
    world_to_clip_matrix_value(c, slot.this(sx(gfx)))
}

/// Store four matrix rows (16-byte stores, aligned down as `sqc2` does).
fn write_rows(c: &mut Cpu, at: u32, rows: [Row; 4]) {
    for (i, row) in rows.into_iter().enumerate() {
        let q = row
            .iter()
            .enumerate()
            .fold(0u128, |q, (k, &w)| q | (w as u128) << (32 * k));
        c.bus.write128(at.wrapping_add(0x10 * i as u32), q);
    }
}

/// Four matrix rows (16-byte loads, aligned down as `lqc2` does).
fn read_rows(c: &mut Cpu, at: u32) -> [Row; 4] {
    std::array::from_fn(|i| {
        let q = c.bus.read128(at.wrapping_add(0x10 * i as u32));
        std::array::from_fn(|k| (q >> (32 * k)) as u32)
    })
}

// --- Nash_GatherVisible (0x0022add8). ----------------------------------------------------------

/// `Nash* Nash_GatherVisible(Nash* this, NashRoot roots[8], OcclusionMan* occ, void* hook_arg,
/// SectionTables* tables)` (0x22add8): the world pass that fills `this` (the `sWorld` visible
/// set `GameModule_Render` lends it). Store the three arguments, clear every list count, copy
/// the graphics world-to-clip matrix (slot 43, an owned value) to `+0x10` and the graphics world
/// matrix (`gfx+0x5800`) to `+0x50`, build the occluder set, upload both matrices to VU0, call
/// the empty hook, cull the eight octant roots (`roots` are 0x14 apart: cell at +0, node at
/// +0x10) with the context `{this, occ, occ->mask, inside = 0}`, then collect from the fully
/// visible node list and classify the partial one. The caller gets `this` back in `v0`.
///
/// The cull context is filled here and lent to the cull calls, which only read it (an accepted
/// bridge). `this` is passed on whole (64 bits) where the old body passed its saved `a0`.
pub fn nash_gather_visible(
    c: &mut Cpu,
    this64: u64,
    roots64: u64,
    occ: u64,
    hook_arg: u64,
    tables: u64,
) -> R<()> {
    let this = this64 as u32;
    let roots = roots64 as u32;
    let gp = c.g[GP][0] as u32;
    let gfx = c.lw(gp.wrapping_sub(GP_GRAPHICS)) as u32;
    c.sw(this.wrapping_add(NASH_OCCLUSION), occ);
    c.sw(this.wrapping_add(NASH_HOOK_ARG), hook_arg);
    c.sw(this.wrapping_add(NASH_SECTION_HOLDER), tables);
    for off in NASH_CLEARED {
        c.sw(this.wrapping_add(off), 0);
    }

    let view = world_to_clip_matrix(c, gfx)?;
    write_rows(c, this.wrapping_add(NASH_VIEW_MATRIX), view);
    let gfx = c.lw(gp.wrapping_sub(GP_GRAPHICS)) as u32;
    let world = read_rows(c, gfx.wrapping_add(GFX_WORLD_MATRIX));
    write_rows(c, this.wrapping_add(NASH_WORLD_MATRIX), world);
    // The old copy went through VF1..VF4; the world matrix is what it left there.
    for (i, row) in world.into_iter().enumerate() {
        c.vu0().set_vf(1 + i, row);
    }

    let occ = c.lw(this.wrapping_add(NASH_OCCLUSION));
    let hook = c.lw(this.wrapping_add(NASH_HOOK_ARG));
    call_full(
        c,
        OCCLUSION_MAN_BUILD_VISIBLE,
        [occ, hook, 0, 0, 0, 0, 0, 0],
    )?;
    let matrices = [
        sx(this.wrapping_add(NASH_VIEW_MATRIX)),
        sx(this.wrapping_add(NASH_WORLD_MATRIX)),
    ];
    call_full(
        c,
        VU0_UPLOAD_MATRIX_PAIR,
        [matrices[0], matrices[1], 0, 0, 0, 0, 0, 0],
    )?;
    let hook = c.lw(this.wrapping_add(NASH_HOOK_ARG));
    call_full(c, NASH_EMPTY_HOOK, [hook, 0, 0, 0, 0, 0, 0, 0])?;

    let occ = c.lw(this.wrapping_add(NASH_OCCLUSION));
    let first_node = c.lw(roots.wrapping_add(ROOT_NODE));
    let mask = c.read_object::<OcclusionMan, _>(occ as u32, |man| man.mask);
    with_stack(c, CULL_CONTEXT_BYTES, |c, ctx| {
        c.sw(ctx.wrapping_add(CULL_OCCLUSION), occ);
        c.bus.write32(ctx.wrapping_add(CULL_MASK), mask);
        c.sw(ctx.wrapping_add(CULL_WORLD), this64);
        c.sw(ctx.wrapping_add(CULL_INSIDE), 0);
        if first_node != 0 {
            call_full(
                c,
                NASH_CULL_NODE,
                [sx(ctx), first_node, roots64, 0, 0, 0, 0, 0],
            )?;
        }
        for k in 1..ROOT_COUNT {
            let root = roots.wrapping_add(ROOT_SIZE * k);
            let node = c.lw(root.wrapping_add(ROOT_NODE));
            if node != 0 {
                call_full(c, NASH_CULL_NODE, [sx(ctx), node, sx(root), 0, 0, 0, 0, 0])?;
            }
        }
        Ok(())
    })?;

    let visible = sx(this.wrapping_add(NASH_VISIBLE));
    for collect in [
        NASH_COLLECT_PATCHES,
        NASH_COLLECT_INSTANCES,
        NASH_COLLECT_EFFECTS,
    ] {
        let count = c.lw(this.wrapping_add(NASH_VISIBLE_COUNT));
        call_full(c, collect, [this64, visible, count, 0, 0, 0, 0, 0])?;
    }
    let partial = sx(this.wrapping_add(NASH_PARTIAL));
    for classify in [
        NASH_CLASSIFY_PATCHES,
        NASH_CLASSIFY_INSTANCES,
        NASH_CLASSIFY_EFFECTS,
    ] {
        let count = c.lw(this.wrapping_add(NASH_PARTIAL_COUNT));
        call_full(c, classify, [this64, partial, count, 0, 0, 0, 0, 0])?;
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_nash_gather_visible(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = nash_gather_visible(c, this, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_u64(c, ra, r.map(|()| this));
}

fn a_nash_classify_effect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut pass = CullPass::load(c);
    nash_classify_effect(c, &mut pass, arg(c, 0), arg64(c, 1), arg(c, 2));
    pass.publish(c);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_trigger_manager_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_vu0_upload_matrix_pair(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = vu0_upload_matrix_pair(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_nash_collect_patches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    nash_collect_patches(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_crowd_man_2d_render_sprites(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man_2d_render_sprites(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_nash_classify_effects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    nash_classify_effects(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_nash_collect_effects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    nash_collect_effects(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_nash_classify_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    nash_classify_instances(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_nash_classify_patches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    nash_classify_patches(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_crowd_man2d_remove(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man2d_remove(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_crowd_man2d_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man2d_save_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man2d_bind_instance_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man2d_bind_instance_frame(c, arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_add8, a_nash_gather_visible, "Nash_GatherVisible"),
    (0x0022_a270, a_nash_classify_effect, "Nash_ClassifyEffect"),
    (
        0x002b_4b48,
        a_world_trigger_manager_destroy_instance,
        "WorldTriggerManager_DestroyInstance",
    ),
    (
        0x0022_9f30,
        a_vu0_upload_matrix_pair,
        "Vu0_UploadMatrixPair",
    ),
    (0x0022_a698, a_nash_collect_patches, "Nash_CollectPatches"),
    (
        0x0022_9ba8,
        a_crowd_man_2d_render_sprites,
        "CrowdMan2d_RenderSprites",
    ),
    (0x0022_a4a8, a_nash_classify_effects, "Nash_ClassifyEffects"),
    (0x0022_a770, a_nash_collect_effects, "Nash_CollectEffects"),
    (
        0x0022_a368,
        a_nash_classify_instances,
        "Nash_ClassifyInstances",
    ),
    (0x0022_a408, a_nash_classify_patches, "Nash_ClassifyPatches"),
    (0x0022_97d8, a_crowd_man2d_remove, "CrowdMan2d_Remove"),
    (
        0x0022_9e20,
        a_crowd_man2d_save_state,
        "CrowdMan2d_SaveState",
    ),
    (
        0x0022_9820,
        a_crowd_man2d_bind_instance_frame,
        "CrowdMan2d_BindInstanceFrame",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use crate::nash_culling::{self, scene};
    use crate::ssx3_ee;
    use crate::ssxapp::{NASH_INSTANCE_BOX, NASH_INSTANCE_SPHERE, NASH_PATCH_BOX};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`, row `ssxapp_2`).
    const GATE: u32 = DATA + 0x35d0;
    const MAGIC: u32 = 0x5e24_002e;

    /// This module's private fixture range: DATA + 0x124_0000 .. DATA + 0x128_0000.
    const F: u32 = DATA + 0x0124_0000;
    const RESULT: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const NODE: u32 = F + 0x20000;
    const NODES: u32 = F + 0x21800;
    const PATCHES: u32 = F + 0x22000;
    const FX: u32 = F + 0x23000;
    const TABLES: u32 = F + 0x30000;
    const HOLDER: u32 = F + 0x30600;
    const CTX: u32 = F + 0x10000;
    const PACKET: u32 = F + 0x20000;
    const SPRITE_VT: u32 = F + 0x15000;
    const ITEMS: u32 = F + 0x20000;
    const MODELS: u32 = F + 0x21000;
    const LISTS: u32 = F + 0x20000;
    const SOURCES: u32 = F + 0x21000;
    const STREAM: u32 = F + 0x2000;
    const STREAM_VT: u32 = F + 0x2100;

    const ENTRY_CLASSIFY_EFFECT: u32 = 0x0022_a270;
    const ENTRY_WORLD_TRIGGER_DESTROY: u32 = 0x002b_4b48;
    const ENTRY_UPLOAD_MATRIX_PAIR: u32 = 0x0022_9f30;
    const ENTRY_COLLECT_PATCHES: u32 = 0x0022_a698;
    const ENTRY_RENDER_SPRITES: u32 = 0x0022_9ba8;
    const ENTRY_CLASSIFY_EFFECTS: u32 = 0x0022_a4a8;
    const ENTRY_COLLECT_EFFECTS: u32 = 0x0022_a770;
    const ENTRY_CLASSIFY_INSTANCES: u32 = 0x0022_a368;
    const ENTRY_CLASSIFY_PATCHES: u32 = 0x0022_a408;
    const ENTRY_REMOVE: u32 = 0x0022_97d8;
    const ENTRY_SAVE_STATE: u32 = 0x0022_9e20;
    const ENTRY_BIND_INSTANCE_FRAME: u32 = 0x0022_9820;
    /// `gp + 0x16c8`: the world-instance cell read by `World_GetInstance`.
    const GP_WORLD_INSTANCE: u32 = 0x16c8;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $shard:ident, $slot:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(
        fake_world_trigger_dtor,
        0x002b_5988,
        s08,
        OVERRIDE_002B5988,
        f_002b5988__generated
    );

    fn fake_world_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_instance),
                ssx3_ee::s09::f_002d1bd8__generated,
            );
        }
        let gp = c.g[GP][0] as u32;
        c.g[V0][0] = c.lw(gp.wrapping_add(GP_WORLD_INSTANCE));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5988),
                fake_world_trigger_dtor,
                prev_cell(fake_world_trigger_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world_get_instance,
                prev_cell(fake_world_get_instance),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    /// The jump tables of the three classifiers.
    fn put_classify_tables(c: &mut Cpu) {
        for (table, whole, clipped, neither) in [
            (0x0047_b340, 0x0022_a0d0, 0x0022_a0f8, 0x0022_a11c),
            (0x0047_b360, 0x0022_a214, 0x0022_a23c, 0x0022_a260),
            (0x0047_b380, 0x0022_a30c, 0x0022_a334, 0x0022_a358),
        ] {
            for (i, w) in [whole, neither, neither, whole, clipped]
                .into_iter()
                .enumerate()
            {
                put32(c, table + 4 * i as u32, w);
            }
        }
    }

    /// The loops call the classifiers directly.
    fn classify_calls(c: &mut Cpu, row: &[u64; 7]) -> fakes::Map {
        match row[0] {
            0x0022_9fc8 | 0x0022_a128 | 0x0022_a270 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, row),
        }
    }

    /// Section tables with most sections loaded.
    fn put_sections(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, TABLES, 0x500 / 4);
        put32(c, SELF + NASH_SECTION_HOLDER, HOLDER);
        put32(c, HOLDER, TABLES);
        for i in 0..4u32 {
            for (at, active) in [
                (i * 8 + SECTION_STATE, SECTION_ACTIVE),
                (i * LOGICAL_STRIDE + LOGICAL_STATE, LOGICAL_ACTIVE),
            ] {
                let state = if r.next_u32() % 4 == 0 {
                    r.next_u32() % 8
                } else {
                    active
                };
                put32(c, TABLES + at, state);
            }
        }
    }

    /// A loop's count: compared as signed 64 bits, then counted down in the low word.
    fn loop_count(seed: u32) -> u64 {
        match seed % 7 {
            n @ 0..=3 => n as u64,
            4 => 0x0000_0001_0000_0002,
            5 => 0xffff_ffff_0000_0001,
            _ => u64::MAX,
        }
    }

    /// The occluder word of a node: none, one or several.
    fn occluders(r: &mut Rng) -> u32 {
        match r.next_u32() % 4 {
            0 | 1 => 0,
            2 => 1 << (r.next_u32() % 16),
            _ => r.next_u32(),
        }
    }

    // --- Nash_ClassifyEffect. -----------------------------------------------------------------
    // Branches: node null (VI1 read only) and non-null (VF20/21 box + VF22 sphere + microprogram
    // 0xdb8); incoming VI1 0,1,2,3,4 and >=5 (out of range); pending node at +0x7ab8 zero and
    // non-zero for lists A (+0x78b4/+0x78b8, cases 0/3) and B (+0x7abc/+0x7ac0, case 4). Seeds
    // cover node pointers with high garbage (whole non-null check, low-word access) and
    // self/frustum high garbage. Not reached: event back edges (native charges no cycles).

    fn old_classify_effect(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a270__generated(c);
        scene::record(c, RESULT);
    }

    fn new_classify_effect(c: &mut Cpu) {
        a_nash_classify_effect(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_classify_effect_boundary() {
        fakes::boundary_mapped(
            old_classify_effect,
            new_classify_effect,
            480,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLASSIFY_EFFECT);
                put_classify_tables(c);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                fill(c, &mut r, NODE, 0x100 / 4);
                put32(c, SELF + EMITTER_LISTS.whole, seed % 4);
                put32(c, SELF + EMITTER_LISTS.clipped, (seed / 4) % 4);
                let last = if seed % 3 == 0 { 0 } else { NODE + 0x200 };
                put32(c, SELF + EMITTER_LISTS.pending, last);
                scene::put_item(c, &mut r, NODE + NODE_BOX_MIN, NODE + NODE_SPHERE);
                let vi1 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 0x8000,
                    _ => r.next_u32(),
                };
                c.g[T0][0] = vi1 as u64;
                c.ctc2(T0, 1);
                let node = match seed % 5 {
                    0 => 0u64,
                    1 => 0xdead_beef_0000_0000 | NODE as u64,
                    _ => NODE as u64,
                };
                let this_hi = if seed % 3 == 0 {
                    0x1234_5678_0000_0000
                } else {
                    0
                };
                let frustum = occluders(&mut r);
                let frustum_hi = if seed % 4 == 0 {
                    0x5555_0000_0000_0000
                } else {
                    0
                };
                c.g[A0][0] = this_hi | SELF as u64;
                c.g[A1][0] = node;
                c.g[A2][0] = frustum_hi | frustum as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldTriggerManager_DestroyInstance. ------------------------------------------------
    // Branches: manager pointer zero (no call, pointer zeroed) and non-zero (dtor called with
    // a1 = 3, pointer zeroed). Seeds vary the manager address and incoming registers.

    fn old_world_trigger_destroy(c: &mut Cpu) {
        ssx3_ee::s08::f_002b4b48__generated(c);
    }

    fn new_world_trigger_destroy(c: &mut Cpu) {
        a_world_trigger_manager_destroy_instance(c);
    }

    #[test]
    fn world_trigger_manager_destroy_instance_boundary() {
        fakes::boundary(
            old_world_trigger_destroy,
            new_world_trigger_destroy,
            64,
            &|c, seed| {
                let _r = prepare(c, seed, ENTRY_WORLD_TRIGGER_DESTROY);
                let mgr = if seed % 2 == 0 {
                    0
                } else {
                    F + 0x28000 + (seed % 8) * 0x10
                };
                put32(c, GAME_GP.wrapping_add(GP_WORLD_TRIGGER_MANAGER), mgr);
            },
        );
    }

    // --- Vu0_UploadMatrixPair. ----------------------------------------------------------------
    // Branches: straight line; both matrices loaded (VF1..4 each) and eight `sqi` stores;
    // v0 = 0x40 stored to RESULT; pointer high halves ignored.

    /// VU0's registers and the two matrices in its data memory.
    fn record_matrices(c: &mut Cpu) {
        const CLIP: u32 = 18;
        const CMSAR0: u32 = 27;
        let registers = RESULT + 0x10;
        for i in 0..32 {
            let v = c.vu0().vf(i);
            put_vec(c, registers + 16 * i as u32, v);
        }
        let acc = c.vu0().acc();
        put_vec(c, registers + 512, acc);
        for i in (1..16).chain([CLIP, CMSAR0]) {
            let v = c.vu0().read_ctrl(i);
            c.bus.write32(registers + 528 + 4 * i, v);
        }
        for i in 0..8 {
            let row = c.bus.read128(0x1100_4400 + 16 * i);
            c.bus.write128(RESULT + 0x400 + 16 * i, row);
        }
    }

    fn old_upload_matrix_pair(c: &mut Cpu) {
        ssx3_ee::s05::f_00229f30__generated(c);
        put64(c, RESULT, c.g[V0][0]);
        record_matrices(c);
    }

    fn new_upload_matrix_pair(c: &mut Cpu) {
        a_vu0_upload_matrix_pair(c);
        put64(c, RESULT, c.g[V0][0]);
        record_matrices(c);
    }

    #[test]
    fn vu0_upload_matrix_pair_boundary() {
        fakes::boundary_mapped(
            old_upload_matrix_pair,
            new_upload_matrix_pair,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UPLOAD_MATRIX_PAIR);
                let m0 = F + 0x28000;
                let m1 = F + 0x28100;
                fill(c, &mut r, m0, 0x40 / 4);
                fill(c, &mut r, m1, 0x40 / 4);
                let hi0 = if seed % 3 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
                let hi1 = if seed % 2 == 0 {
                    0xffff_ffff_0000_0000
                } else {
                    0
                };
                c.g[A0][0] = hi0 | m0 as u64;
                c.g[A1][0] = hi1 | m1 as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Nash_CollectPatches. -----------------------------------------------------------------
    // Branches: count <= 0 (whole signed 64-bit: zero, -1, negative high word with low 1) and
    // positive (small 1..4 and high-word positive 0x1_0000_0000); node with no patch list and
    // with chains; patch filter: logical section negative, section state != 6, logical state
    // != 3, active; clipped word 0 (no sphere test), non-zero with a hidden and a visible sphere
    // (appended); count wrap/append order. Not reached: event back edges.

    fn old_collect_patches(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a698__generated(c);
        scene::record(c, RESULT);
    }

    fn new_collect_patches(c: &mut Cpu) {
        a_nash_collect_patches(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_collect_patches_boundary() {
        fakes::boundary_mapped(
            old_collect_patches,
            new_collect_patches,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_COLLECT_PATCHES);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                put_sections(c, &mut r);
                put32(c, SELF + NASH_PATCH_COUNT, seed % 4);

                let count = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0x0000_0001_0000_0000,
                    6 => 0xffff_ffff_0000_0001,
                    _ => u64::MAX,
                };
                let pairs = F + 0x20000;
                let nodes_base = F + 0x21000;
                let mut patch_addr = PATCHES;
                for i in 0..4u32 {
                    let node = nodes_base + i * 0x200;
                    put32(c, pairs + i * PAIR_SIZE + PAIR_NODE, node);
                    let clip = occluders(&mut r);
                    put32(c, pairs + i * PAIR_SIZE + PAIR_CLIP, clip);
                    let chain = match (seed + i) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    };
                    let first = if chain == 0 { 0 } else { patch_addr };
                    put32(c, node + NODE_PATCHES, first);
                    let mut prev = 0u32;
                    for _ in 0..chain {
                        let cur = patch_addr;
                        patch_addr += 0x180;
                        put32(c, cur, 0);
                        if prev != 0 {
                            put32(c, prev, cur);
                        }
                        prev = cur;
                        scene::put_item(c, &mut r, cur + NASH_PATCH_BOX, cur + PATCH_SPHERE);
                        let logical = match r.next_u32() % 4 {
                            0 => 0xffffu16, // -1
                            1 => 0,
                            2 => 1,
                            _ => 2,
                        };
                        put16(c, cur + PATCH_LOGICAL, logical);
                        put8(c, cur + PATCH_SECTION, (r.next_u32() % 4) as u8);
                    }
                }
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = if seed % 4 == 0 {
                    0x1234_5678_0000_0000 | pairs as u64
                } else {
                    pairs as u64
                };
                c.g[A2][0] = count;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdMan2d_RenderSprites. ------------------------------------------------------------
    // Branches: no visible sprite (pushed false, no packet, no cursor change); visible first,
    // last (39) and middle records; multiple visible (state packet pushed once); negative/zero
    // visible words skipped; unaligned packet cursor; signed vtable deltas including extremes;
    // sprite virtual call arguments (pos, size, uv0, uv1, colour vectors on the typed stack).
    // Not reached: event back edges.

    fn old_render_sprites(c: &mut Cpu) {
        ssx3_ee::s05::f_00229ba8__generated(c);
    }

    fn new_render_sprites(c: &mut Cpu) {
        a_crowd_man_2d_render_sprites(c);
    }

    #[test]
    fn crowd_man_2d_render_sprites_boundary() {
        fakes::boundary(old_render_sprites, new_render_sprites, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RENDER_SPRITES);
            fill(c, &mut r, SELF + CROWD_SPRITES, 0x600 / 4);
            let visible = |i: u32| -> u64 {
                match seed % 5 {
                    0 => 0,
                    1 => (i == 0) as u64,
                    2 => (i == 39) as u64,
                    3 => matches!(i, 0 | 5 | 20) as u64,
                    _ => (i == 10) as u64,
                }
            };
            for i in 0..CROWD_SPRITE_COUNT {
                let rec = SELF + CROWD_SPRITES + i * CROWD_SPRITE_SIZE;
                let v = visible(i);
                let word = if v != 0 {
                    if seed % 7 == 0 && i % 2 == 0 {
                        0x8000_0000 // negative: not visible
                    } else {
                        1 + (r.next_u32() % 4)
                    }
                } else if seed % 3 == 0 {
                    0xffff_ffff
                } else {
                    0
                };
                put32(c, rec + CROWD_SPRITE_VISIBLE, word);
            }
            fill(c, &mut r, CTX, 0x1100 / 4);
            put32(c, GAME_GP.wrapping_add(GP_RENDER_CONTEXT), CTX);
            let packet = PACKET + (seed % 8);
            fill(c, &mut r, packet, 0x100 / 4);
            put32(c, CTX + CTX_PACKET, packet);
            put32(c, CTX + CTX_CROWD_TEXTURE, r.next_u32());
            put32(c, CTX + CTX_DRAWER, SPRITE_VT);
            fill(c, &mut r, SPRITE_VT, 0x280 / 4);
            let delta: u16 = match seed % 6 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                4 => 0x8000,
                _ => r.next_u32() as u16,
            };
            put16(c, SPRITE_VT + DRAWER_SPRITE_SLOT, delta);
            put32(c, SPRITE_VT + DRAWER_SPRITE_SLOT + 4, FAKE);
            for k in 0..5u32 {
                put32(c, STATE_TEMPLATE + 4 * k, r.next_u32());
            }
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- Nash_ClassifyEffects. ----------------------------------------------------------------
    // Branches: count <= 0 (whole signed: zero, negative high, negative) and positive (small and
    // high-word positive 0x1_0000_0002 -> two items); item with no nodes and node chains; type 7
    // calls Nash_ClassifyEffect with item arg; type 8 appends to +0x7bc0/+0x7bc4; other kinds
    // skipped; flush when +0x7ab8 non-zero and no flush when zero. Not reached: event back edges.

    fn old_classify_effects(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a4a8__generated(c);
        scene::record(c, RESULT);
    }

    fn new_classify_effects(c: &mut Cpu) {
        a_nash_classify_effects(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_classify_effects_boundary() {
        fakes::boundary_mapped(
            old_classify_effects,
            new_classify_effects,
            480,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLASSIFY_EFFECTS);
                put_classify_tables(c);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                put32(c, SELF + EMITTER_LISTS.whole, seed % 5);
                put32(c, SELF + EMITTER_LISTS.clipped, seed % 7);
                put32(c, SELF + NASH_LIGHT_COUNT, seed % 4);
                put32(
                    c,
                    SELF + EMITTER_LISTS.pending,
                    if seed % 3 == 0 { NODE } else { 0 },
                );
                let count = loop_count(seed);
                let mut node_addr = NODES;
                for i in 0..4u32 {
                    let item = ITEMS + i * ITEM_SIZE;
                    let model = MODELS + i * 0x40;
                    put32(c, item + ITEM_MODEL, model);
                    let clip = occluders(&mut r);
                    put32(c, item + ITEM_ARG, clip);
                    let chain = match (seed + i) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    };
                    put32(
                        c,
                        model + MODEL_NODE_HEAD,
                        if chain == 0 { 0 } else { node_addr },
                    );
                    let mut prev = 0u32;
                    for j in 0..chain {
                        let node = node_addr;
                        node_addr += 0x80;
                        put32(c, node, 0);
                        if prev != 0 {
                            put32(c, prev, node);
                        }
                        prev = node;
                        let kind = match (seed + j + i) % 4 {
                            0 => 7,
                            1 => 8,
                            2 => 9,
                            _ => 7,
                        };
                        put32(c, node + NODE_TYPE, kind);
                        scene::put_item(c, &mut r, node + NODE_BOX_MIN, node + NODE_SPHERE);
                    }
                }
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = if seed % 4 == 0 {
                    0x1234_5678_0000_0000 | ITEMS as u64
                } else {
                    ITEMS as u64
                };
                c.g[A2][0] = count;
                c.g[A3][0] = r.next_u32() as u64;
            },
            classify_calls,
            &[],
        );
    }

    // --- Nash_CollectEffects. -----------------------------------------------------------------
    // Branches: count <= 0 (whole signed) and positive (small and high-word variants); node with
    // no effects and effect chains; kind 7 emitter appended when clip 0, skipped when hidden by
    // an occluder, appended when not; kind 8 light always appended; other kinds
    // skipped; counts/array appends. Not reached: event back edges.

    fn old_collect_effects(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a770__generated(c);
        scene::record(c, RESULT);
    }

    fn new_collect_effects(c: &mut Cpu) {
        a_nash_collect_effects(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_collect_effects_boundary() {
        fakes::boundary_mapped(
            old_collect_effects,
            new_collect_effects,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_COLLECT_EFFECTS);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                put32(c, SELF + NASH_EMITTER_COUNT, seed % 3);
                put32(c, SELF + NASH_LIGHT_COUNT, (seed / 3) % 3);
                let count = loop_count(seed);
                let pairs = F + 0x20000;
                let nodes_base = F + 0x21000;
                let mut fx_addr = FX;
                for i in 0..4u32 {
                    let node = nodes_base + i * 0x200;
                    put32(c, pairs + i * PAIR_SIZE + PAIR_NODE, node);
                    let clip = occluders(&mut r);
                    put32(c, pairs + i * PAIR_SIZE + PAIR_CLIP, clip);
                    let chain = match (seed + i) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    };
                    put32(c, node + NODE_EFFECTS, if chain == 0 { 0 } else { fx_addr });
                    let mut prev = 0u32;
                    for j in 0..chain {
                        let fx = fx_addr;
                        fx_addr += 0x80;
                        put32(c, fx, 0);
                        if prev != 0 {
                            put32(c, prev, fx);
                        }
                        prev = fx;
                        scene::put_item(c, &mut r, fx + NODE_BOX_MIN, fx + FX_SPHERE);
                        let kind = match (seed + j + i * 2) % 4 {
                            0 => 7,
                            1 => 8,
                            2 => 9,
                            _ => 7,
                        };
                        put32(c, fx + FX_KIND, kind);
                    }
                }
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = pairs as u64;
                c.g[A2][0] = count;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Nash_ClassifyInstances. --------------------------------------------------------------
    // Branches: count <= 0 (whole signed) and positive (small/high-word variants); list with no
    // nodes and node chains (frustum read before first node and re-read after each next node);
    // multiple lists; flush when +0x50a4 non-zero and no flush when zero. Not reached: event back
    // edges.

    fn old_classify_instances(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a368__generated(c);
        scene::record(c, RESULT);
    }

    fn new_classify_instances(c: &mut Cpu) {
        a_nash_classify_instances(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_classify_instances_boundary() {
        fakes::boundary_mapped(
            old_classify_instances,
            new_classify_instances,
            480,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLASSIFY_INSTANCES);
                put_classify_tables(c);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                put_sections(c, &mut r);
                put32(c, SELF + INSTANCE_LISTS.whole, seed % 5);
                put32(c, SELF + INSTANCE_LISTS.clipped, seed % 7);
                put32(
                    c,
                    SELF + INSTANCE_LISTS.pending,
                    if seed % 3 == 0 { NODE } else { 0 },
                );
                let count = loop_count(seed);
                let mut node_addr = F + 0x22000;
                for i in 0..4u32 {
                    let list = LISTS + i * LIST_SIZE;
                    let src = SOURCES + i * 0x40;
                    put32(c, list + LIST_SRC, src);
                    let clip = occluders(&mut r);
                    put32(c, list + LIST_FRUSTUM, clip);
                    let chain = match (seed + i) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    };
                    put32(
                        c,
                        src + SRC_INSTANCE_HEAD,
                        if chain == 0 { 0 } else { node_addr },
                    );
                    let mut prev = 0u32;
                    for _ in 0..chain {
                        let node = node_addr;
                        node_addr += 0x180;
                        put32(c, node, 0);
                        if prev != 0 {
                            put32(c, prev, node);
                        }
                        prev = node;
                        put32(
                            c,
                            node + nash_culling::KIND,
                            if r.next_u32() % 8 == 0 { 2 } else { 3 },
                        );
                        let section = if r.next_u32() % 8 == 0 {
                            0xff
                        } else {
                            r.next_u32() % 4
                        };
                        put8(c, node + nash_culling::SECTION, section as u8);
                        put16(c, node + nash_culling::LOGICAL, (r.next_u32() % 4) as u16);
                        scene::put_item(
                            c,
                            &mut r,
                            node + NASH_INSTANCE_BOX,
                            node + NASH_INSTANCE_SPHERE,
                        );
                    }
                }
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = LISTS as u64;
                c.g[A2][0] = count;
            },
            classify_calls,
            &[],
        );
    }

    // --- Nash_ClassifyPatches. ----------------------------------------------------------------
    // Branches: count <= 0 and positive (small/high-word); list with no nodes and node chains;
    // multiple lists; flush when +0x78b0 non-zero and no flush when zero. Not reached: event back
    // edges.

    fn old_classify_patches(c: &mut Cpu) {
        ssx3_ee::s05::f_0022a408__generated(c);
        scene::record(c, RESULT);
    }

    fn new_classify_patches(c: &mut Cpu) {
        a_nash_classify_patches(c);
        scene::record(c, RESULT);
    }

    #[test]
    fn nash_classify_patches_boundary() {
        fakes::boundary_mapped(
            old_classify_patches,
            new_classify_patches,
            480,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLASSIFY_PATCHES);
                put_classify_tables(c);
                scene::install(c, &mut r);
                fill(c, &mut r, SELF, 0x8000 / 4);
                put_sections(c, &mut r);
                put32(c, SELF + PATCH_LISTS.whole, seed % 5);
                put32(c, SELF + PATCH_LISTS.clipped, seed % 7);
                put32(
                    c,
                    SELF + PATCH_LISTS.pending,
                    if seed % 3 == 0 { NODE } else { 0 },
                );
                let count = loop_count(seed);
                let mut node_addr = F + 0x22000;
                for i in 0..4u32 {
                    let list = LISTS + i * LIST_SIZE;
                    let src = SOURCES + i * 0x40;
                    put32(c, list + LIST_SRC, src);
                    let clip = occluders(&mut r);
                    put32(c, list + LIST_FRUSTUM, clip);
                    let chain = match (seed + i) % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => 3,
                    };
                    put32(
                        c,
                        src + SRC_PATCH_HEAD,
                        if chain == 0 { 0 } else { node_addr },
                    );
                    let mut prev = 0u32;
                    for _ in 0..chain {
                        let node = node_addr;
                        node_addr += 0x180;
                        put32(c, node, 0);
                        if prev != 0 {
                            put32(c, prev, node);
                        }
                        prev = node;
                        let logical = (r.next_u32() % 5) as u16;
                        put16(c, node + PATCH_LOGICAL, logical.wrapping_sub(1));
                        put8(c, node + PATCH_SECTION, (r.next_u32() % 4) as u8);
                        scene::put_item(c, &mut r, node + NASH_PATCH_BOX, node + PATCH_SPHERE);
                    }
                }
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = LISTS as u64;
                c.g[A2][0] = count;
            },
            classify_calls,
            &[],
        );
    }

    /// Every item goes on the list its own answer selects, though the answer is
    /// read when the next one is classified; the last one is filed at the end.
    #[test]
    fn classified_items_are_filed_by_their_own_answers() {
        let mut c = crate::difftest::fresh();
        let mut r = prepare(&mut c, 1, ENTRY_CLASSIFY_EFFECTS);
        let c = &mut c;
        scene::install(c, &mut r);
        // What a pass before this one left. No item waits, so it files nothing.
        c.vu0().write_ctrl(1, 4);
        put32(c, ITEMS + ITEM_MODEL, MODELS);
        put32(c, MODELS + MODEL_NODE_HEAD, NODES);
        // Centres and half sizes: a box inside the view, one across both
        // volumes, one outside and one across the view alone.
        let boxes = [(0.0, 50.0), (0.0, 300.0), (500.0, 50.0), (0.0, 150.0)];
        for (i, (centre, half)) in boxes.into_iter().enumerate() {
            let node = NODES + 0x80 * i as u32;
            put32(c, node, if i == 3 { 0 } else { node + 0x80 });
            put32(c, node + NODE_TYPE, KIND_EMITTER as u32);
            for k in 0..3 {
                put32(c, node + NODE_BOX_MIN + 4 * k, f32::to_bits(centre - half));
                put32(
                    c,
                    node + NODE_BOX_MIN + 12 + 4 * k,
                    f32::to_bits(centre + half),
                );
            }
        }
        nash_classify_effects(c, SELF, ITEMS, 1);
        let words =
            |c: &mut Cpu, at, n| (0..n).map(|i| c.bus.read32(at + 4 * i)).collect::<Vec<_>>();
        assert_eq!(
            words(c, SELF + EMITTER_LISTS.whole, 3),
            [2, NODES, NODES + 0x180]
        );
        assert_eq!(words(c, SELF + EMITTER_LISTS.clipped, 2), [1, NODES + 0x80]);
        assert_eq!(c.bus.read32(SELF + EMITTER_LISTS.pending), 0);
    }

    // --- CrowdMan2d_Remove. -------------------------------------------------------------------
    // Branches: match at slot 0, middle and 63 (ClearSlot called with self and the index, slot
    // cleared); no match (all 64 slots scanned, no call); whole 64-bit handle compare with high
    // garbage mismatch and sign-extended slot words with the high bit set.

    fn old_remove(c: &mut Cpu) {
        ssx3_ee::s05::f_002297d8__generated(c);
    }

    fn new_remove(c: &mut Cpu) {
        a_crowd_man2d_remove(c);
    }

    #[test]
    fn crowd_man2d_remove_boundary() {
        fakes::boundary(old_remove, new_remove, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_REMOVE);
            fill(c, &mut r, SELF, 0x140 / 4);
            for i in 0..CROWD_SLOT_COUNT {
                put32(
                    c,
                    SELF + CROWD_SLOTS + i * 4,
                    0x5555_0000u32.wrapping_add(i),
                );
            }
            let handle = match seed % 5 {
                0 => 0x1234_5678_9abc_def0u64,
                1 => sx(0x0000_0001u32),
                2 => {
                    let word = r.next_u32() | 0x8000_0000;
                    put32(c, SELF + CROWD_SLOTS + 63 * 4, word);
                    sx(word)
                }
                3 => {
                    let idx = (seed / 5) % 64;
                    let word = r.next_u32() | 0x8000_0000;
                    put32(c, SELF + CROWD_SLOTS + idx * 4, word);
                    sx(word ^ 0x0100_0000) // high-garbage handle whose low word differs
                }
                _ => {
                    let idx = (seed / 5) % 64;
                    let word = (r.next_u32() & 0x7fff_ffff) | 0x0001_0000;
                    put32(c, SELF + CROWD_SLOTS + idx * 4, word);
                    sx(word)
                }
            };
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = handle;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- CrowdMan2d_SaveState. -----------------------------------------------------------------
    // Branches: straight line; stream vtable delta 0, positive, negative, 0x7fff, 0x8000 and
    // random; `data = self+8`, `size = 0x200`; high garbage in self/stream truncated by the old
    // body's 32-bit address arithmetic.

    /// Where the stream fake's payload copy lands, so the RAM comparison sees the transfer.
    const SAVE_CAPTURE: u32 = 0x0098_0000;

    /// The fake stream copies the payload out at the call and records whether the
    /// manager (the payload address minus the id offset) still has an owner then.
    fn miss_save_capture(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE && c.g[A2][0] as u32 == 0x200 {
            let src = c.g[A1][0] as u32;
            let bytes = c.bus.read_bytes(src, 0x200);
            c.bus.write_bytes(SAVE_CAPTURE, &bytes);
            let gone = c.live_object::<CrowdMan2d>(src - 8).is_none() as u32;
            c.bus.write32(SAVE_CAPTURE + 0x300, gone);
        }
        fakes::fake_call(c, target);
    }

    /// The generated side gets the live manager released first, as the typed side does.
    fn old_save_state(c: &mut Cpu) {
        c.release_object(SELF);
        ssx3_ee::s05::f_00229e20__generated(c);
    }

    fn new_save_state(c: &mut Cpu) {
        a_crowd_man2d_save_state(c);
    }

    #[test]
    fn crowd_man2d_save_state_boundary() {
        fakes::boundary(old_save_state, new_save_state, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SAVE_STATE);
            fill(c, &mut r, SELF, 0x300 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            put32(c, STREAM, STREAM_VT);
            let delta: u16 = match seed % 6 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                4 => 0x8000,
                _ => r.next_u32() as u16,
            };
            put16(c, STREAM_VT + 8, delta);
            put32(c, STREAM_VT + 0x0c, FAKE);
            c.hooks.miss = miss_save_capture;
            if seed % 2 == 0 {
                // A live manager whose typed ids disagree with the RAM fill.
                let m = c.object::<CrowdMan2d>(SELF);
                for i in 0..4 {
                    m.ids[i] = 0x1000 + seed as i32 + i as i32;
                }
            }
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 2 == 0 {
                0x5555_0000_0000_0000 | STREAM as u64
            } else {
                STREAM as u64
            };
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- CrowdMan2d_BindInstanceFrame. --------------------------------------------------------
    // Branches: World_GetInstance call; table[handle&0xff] zero and non-zero; entries[handle>>8]
    // word with packed model 0 and packed model non-zero; model with part out of range (whole
    // signed 64-bit: positive high, negative high, low word in range) and in range; bone out of
    // range/in range; short bone index positive and negative (signed lh shift); final word store.

    fn old_bind_instance_frame(c: &mut Cpu) {
        ssx3_ee::s05::f_00229820__generated(c);
    }

    fn new_bind_instance_frame(c: &mut Cpu) {
        a_crowd_man2d_bind_instance_frame(c);
    }

    #[test]
    fn crowd_man2d_bind_instance_frame_boundary() {
        fakes::boundary(
            old_bind_instance_frame,
            new_bind_instance_frame,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BIND_INSTANCE_FRAME);
                let world = F + 0x28000;
                let manager = F + 0x28100;
                let tables = F + 0x28200;
                let table = F + 0x28300;
                let entries = F + 0x28400;
                let model = F + 0x29000;
                let skel = F + 0x2a000;
                let parts = F + 0x2a200;
                let part = F + 0x2a400;
                let bones = F + 0x2a600;
                let bone = F + 0x2a800;
                let pose = F + 0x2aa00;
                fill(c, &mut r, pose, 0x80 / 4);
                put32(c, GAME_GP.wrapping_add(GP_WORLD_INSTANCE), world);
                put32(c, world, manager);
                put32(c, manager + MANAGER_TABLES, tables);
                put32(c, tables, 0);
                put32(c, tables + 4, 0);
                put32(c, tables + 8, 0);
                put32(c, tables + 0x0c, 0);
                put32(c, table + TABLE_ENTRIES, entries);
                put32(c, entries, 0);
                put32(c, entries + 4, 0);
                put32(c, entries + 8, 0);
                put32(c, entries + 0x0c, 0);
                put32(c, model + MODEL_SKEL, skel);
                put32(c, model + MODEL_POSE, pose);
                put32(c, skel + SKEL_COUNT, 4);
                put32(c, skel + SKEL_PARTS, parts);
                for i in 0..4u32 {
                    let p = part + i * 0x40;
                    put32(c, parts + i * 0x10 + PART_REF_PART, p);
                    put32(c, p + PART_COUNT, 4);
                    put32(c, p + PART_BONES, bones + i * 0x20);
                    for b in 0..4u32 {
                        let bobj = bone + i * 0x80 + b * 0x10;
                        put32(c, bones + i * 0x20 + b * 4, bobj);
                        let index: i16 = match (seed + i + b) % 7 {
                            0 => -1,
                            1 => 0,
                            2 => 1,
                            3 => 2,
                            4 => 7,
                            5 => 12,
                            _ => 0,
                        };
                        put16(c, bobj, index as u16);
                    }
                }
                let mode = seed % 6;
                let lo_idx = (seed % 4) as u32;
                let hi_idx = ((seed / 4) % 3) as u32;
                let handle = (hi_idx << 8) | lo_idx;
                if mode >= 2 {
                    put32(c, tables + lo_idx * 4, table);
                    let p = model >> 2;
                    let word = if mode == 5 {
                        // packed model 0 (only low flag byte set)
                        r.next_u32() & 0xff
                    } else {
                        (p << 8) | (r.next_u32() & 0xff)
                    };
                    put32(c, entries + hi_idx * 4, word);
                } else if mode == 1 {
                    put32(c, tables + lo_idx * 4, table);
                    put32(c, entries + hi_idx * 4, r.next_u32() & 0xff);
                }
                let part_arg = match seed % 5 {
                    0 => 0x0000_0001_0000_0000u64 | lo_idx as u64,
                    1 => 0xffff_ffff_0000_0000u64 | lo_idx as u64,
                    2 => 4 + (seed % 3) as u64,
                    _ => lo_idx as u64,
                };
                let bone_arg = match (seed / 5) % 4 {
                    0 => 0x0000_0001_0000_0000u64 | hi_idx as u64,
                    1 => 0xffff_ffff_0000_0000u64 | hi_idx as u64,
                    2 => 4 + (seed % 3) as u64,
                    _ => hi_idx as u64,
                };
                c.g[A0][0] = if seed % 3 == 0 {
                    0x1234_5678_9abc_def0u64
                } else {
                    r.next_u32() as u64
                };
                c.g[A1][0] = if seed % 4 == 0 {
                    0xdead_beef_0000_0000 | handle as u64
                } else {
                    handle as u64
                };
                c.g[A2][0] = part_arg;
                c.g[A3][0] = bone_arg;
            },
        );
    }
}

#[cfg(test)]
mod gather_tests {
    //! `Nash_GatherVisible` against the old body. Branches: the slot-43 receiver delta (0,
    //! positive, negative), the refreshed matrix read after the ensure call (its fake rewrites a
    //! matrix word), each octant root present or absent (root 0 with the caller's whole `a1`,
    //! roots 1..7 rebuilt; a cull may clear the next root's node, which must be read afterwards),
    //! the counts re-read before every collect/classify call (each fake bumps them), the hook
    //! argument re-read after the matrix upload, the occluder mask read after the occlusion
    //! build, and `this`/`roots` with high garbage. The cull fake journals the context it was
    //! lent. Not reached: a slot-43 target other than `PS2GraphicsMan_GetWorldToClipMatrix`
    //! (the typed side halts there), unwinding callees (DET fakes never unwind).
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, hold_live, put_vec};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x3700;
    const MAGIC: u32 = 0x5e45_e001;

    /// Fixture layout (a fresh machine per seed).
    const F: u32 = DATA + 0x0124_0000;
    const RESULT: u32 = F + 0x100;
    const ROOTS: u32 = F + 0x1000;
    const OCC: u32 = F + 0x2000;
    const VT: u32 = F + 0x3000;
    const JOURNAL_COUNT: u32 = F + 0x3ff0;
    const JOURNAL: u32 = F + 0x4000;
    const WORLD: u32 = F + 0x10000;
    const GFX: u32 = F + 0x20000;

    const ENTRY: u32 = 0x0022_add8;
    const ENSURE_VIEW_MATRICES: u32 = 0x0039_56b0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn gated(c: &mut Cpu, me: fn(&mut Cpu), generated: fn(&mut Cpu), target: u32) -> bool {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c, prev_cell(me), generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        true
    }

    fn bump(c: &mut Cpu, at: u32) {
        let v = c.bus.read32(at);
        c.bus.write32(at, v.wrapping_add(1));
    }

    fn fake_ensure(c: &mut Cpu) {
        let manager = c.g[A0][0] as u32;
        if gated(
            c,
            fake_ensure,
            ssx3_ee::s13::f_003956b0__generated,
            ENSURE_VIEW_MATRICES,
        ) {
            // The refresh: the matrix is read after it.
            let at = manager.wrapping_add(0x58a0 + 4);
            let v = c.bus.read32(at);
            c.bus.write32(at, v ^ 0x0101_0101);
        }
    }

    fn fake_build_visible(c: &mut Cpu) {
        if gated(
            c,
            fake_build_visible,
            ssx3_ee::s06::f_002425c0__generated,
            OCCLUSION_MAN_BUILD_VISIBLE,
        ) {
            c.with_view::<OcclusionMan, _>(OCC, |man| man.mask = man.mask.wrapping_add(1));
        }
    }

    fn fake_upload(c: &mut Cpu) {
        let view = c.g[A0][0] as u32;
        if gated(
            c,
            fake_upload,
            ssx3_ee::s05::f_00229f30__generated,
            VU0_UPLOAD_MATRIX_PAIR,
        ) {
            bump(c, view.wrapping_sub(NASH_VIEW_MATRIX) + NASH_HOOK_ARG);
        }
    }

    fn fake_empty_hook(c: &mut Cpu) {
        gated(
            c,
            fake_empty_hook,
            ssx3_ee::s05::f_00229f80__generated,
            NASH_EMPTY_HOOK,
        );
    }

    fn fake_cull(c: &mut Cpu) {
        let ctx = c.g[A0][0] as u32;
        let cell = c.g[A2][0] as u32;
        if gated(
            c,
            fake_cull,
            ssx3_ee::s05::f_0022a830__generated,
            NASH_CULL_NODE,
        ) {
            let n = c.bus.read32(JOURNAL_COUNT);
            for k in 0..4 {
                let w = c.bus.read32(ctx + 4 * k);
                c.bus.write32(JOURNAL + 0x10 * n + 4 * k, w);
            }
            c.bus.write32(JOURNAL_COUNT, n + 1);
            // Clear the next root's node on some seeds (the old body reads it afterwards).
            let world = c.bus.read32(ctx);
            if c.bus.read32(world.wrapping_add(NASH_HOOK_ARG)) & 1 != 0 {
                c.bus.write32(cell.wrapping_add(ROOT_SIZE + ROOT_NODE), 0);
            }
            bump(c, world.wrapping_add(NASH_VISIBLE_COUNT));
        }
    }

    macro_rules! list_fake {
        ($name:ident, $target:expr, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                let this = c.g[A0][0] as u32;
                if gated(c, $name, ssx3_ee::s05::$gen, $target) {
                    bump(c, this.wrapping_add(NASH_VISIBLE_COUNT));
                    bump(c, this.wrapping_add(NASH_PARTIAL_COUNT));
                }
            }
        };
    }

    list_fake!(
        fake_collect_patches,
        NASH_COLLECT_PATCHES,
        f_0022a698__generated
    );
    list_fake!(
        fake_collect_instances,
        NASH_COLLECT_INSTANCES,
        f_0022a5a0__generated
    );
    list_fake!(
        fake_collect_effects,
        NASH_COLLECT_EFFECTS,
        f_0022a770__generated
    );
    list_fake!(
        fake_classify_patches,
        NASH_CLASSIFY_PATCHES,
        f_0022a408__generated
    );
    list_fake!(
        fake_classify_instances,
        NASH_CLASSIFY_INSTANCES,
        f_0022a368__generated
    );
    list_fake!(
        fake_classify_effects,
        NASH_CLASSIFY_EFFECTS,
        f_0022a4a8__generated
    );

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003956B0),
                fake_ensure,
                prev_cell(fake_ensure),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002425C0),
                fake_build_visible,
                prev_cell(fake_build_visible),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00229F30),
                fake_upload,
                prev_cell(fake_upload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00229F80),
                fake_empty_hook,
                prev_cell(fake_empty_hook),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A830),
                fake_cull,
                prev_cell(fake_cull),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A698),
                fake_collect_patches,
                prev_cell(fake_collect_patches),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A5A0),
                fake_collect_instances,
                prev_cell(fake_collect_instances),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A770),
                fake_collect_effects,
                prev_cell(fake_collect_effects),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A408),
                fake_classify_patches,
                prev_cell(fake_classify_patches),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A368),
                fake_classify_instances,
                prev_cell(fake_classify_instances),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022A4A8),
                fake_classify_effects,
                prev_cell(fake_classify_effects),
            );
        });
    }

    /// The old body's call of the slot-43 method itself (the typed side calls its owned core):
    /// not compared. Its ensure call is compared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == GET_WORLD_TO_CLIP_MATRIX {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s05::f_0022add8__generated(c);
        let v0 = c.g[V0][0];
        c.bus.write64(RESULT, v0);
    }

    fn typed(c: &mut Cpu) {
        a_nash_gather_visible(c);
        let v0 = c.g[V0][0];
        c.bus.write64(RESULT, v0);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        install_fakes();
        put32(c, GATE, MAGIC);

        // The graphics manager, its vtable (slot 43 = the real method) and matrices.
        put32(c, GAME_GP.wrapping_sub(GP_GRAPHICS), GFX);
        put32(c, GFX + GFX_VTABLE, VT);
        let delta: i16 = match seed % 4 {
            0 => 0,
            1 => 0x10,
            2 => -0x40,
            _ => 0x80,
        };
        c.bus.write16(VT + GFX_SLOT_WORLD_TO_CLIP, delta as u16);
        put32(c, VT + GFX_SLOT_WORLD_TO_CLIP + 4, GET_WORLD_TO_CLIP_MATRIX);
        fill(c, &mut r, GFX + 0x5780, 0x200 / 4);
        for k in 0..4 {
            let row = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
            put_vec(c, GFX + GFX_WORLD_MATRIX + 0x10 * k, row);
        }

        // The visible set, the occlusion manager and the octant roots.
        fill(c, &mut r, WORLD, 0x8200 / 4);
        fill(c, &mut r, OCC, 0x200 / 4);
        fill(c, &mut r, ROOTS, 0x100 / 4);
        for k in 0..ROOT_COUNT {
            let present = (seed >> (k % 6)) & 1 != 0 || k == seed % 8;
            let node = if present { F + 0x8000 + 0x40 * k } else { 0 };
            put32(c, ROOTS + ROOT_SIZE * k + ROOT_NODE, node);
        }
        put32(c, JOURNAL_COUNT, 0);

        let high = |r: &mut Rng, v: u32, on: bool| {
            if on {
                (r.next_u32() as u64) << 32 | v as u64
            } else {
                v as u64
            }
        };
        c.g[A0][0] = high(&mut r, WORLD, seed % 3 == 1);
        c.g[A1][0] = high(&mut r, ROOTS, seed % 5 == 2);
        c.g[A2][0] = high(&mut r, OCC, seed % 7 == 3);
        let hook_arg = r.next_u32();
        c.g[A3][0] = hook_arg as u64;
        c.g[T0][0] = r.next_u32() as u64;
        hold_live::<OcclusionMan>(c, OCC);
    }

    #[test]
    fn nash_gather_visible_boundary() {
        fakes::boundary_mapped(old, typed, 64, &setup, map, &[]);
    }
}
