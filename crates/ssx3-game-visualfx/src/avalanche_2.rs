//! `avalanche_2` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-2`): the avalanche render wrapper, history pointer resolver,
//! per-frame manager update, replay-state writer and debug render of the active avalanche.
//!
//! Guest globals, the 16 active-avalanche slots (`0x0053_8938`, `0x1c` bytes each), the
//! avalanche history buffer and the graphics manager's render state stay in guest RAM at their
//! original addresses and layouts, reached through the named offsets below. Calls into code that
//! is still register-level stay whole-64-bit `call_full` calls by address (same-unit calls
//! included), so the call logs match the generated bodies'. `VfxAvalanche_Render` pushes the
//! 20-byte render-state template (`0x0050_1420`) onto the manager's state stack and calls the
//! three graphics-manager vtable slots (the view manager's current camera and the pointer to its
//! current view rect come through the typed helpers, `ssx3_game_base::view_man`; its slot loop has
//! no event back edge); `Avalanche_SaveState` builds its 0x80-byte replay record
//! in a one-call `with_stack` buffer (the old frame's window) for the stream `Write` slot, and
//! `Avalanche_RenderActive` builds the debug line vertices in the old global vertex array.
//! Floats: `Avalanche_ApplyHistoryData` converts each node's frame count with the PS2 `cvt.w.s`
//! truncation (`FpuF32::to_i32`); `Avalanche_RenderActive` compares pair values against the slot
//! limit with `FpuF32::lt`/`le` (PS2 total order); the other bodies perform only word copies and
//! integer address arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, the dead copy of the state stack top before
//! the template overwrite in `VfxAvalanche_Render`, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::view_man::{RECT_STRIDE, VIEW_RECT, current_camera, current_view};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const AVALANCHE_RENDER_ACTIVE: u32 = 0x002d_8ea8;
const AVALANCHE_BAKE_ALL: u32 = 0x002d_96e0;
const AVALANCHE_APPLY_HISTORY_DATA: u32 = 0x002d_a028;
const AVALANCHE_START: u32 = 0x002d_97a8;
const AVALANCHE_UPDATE_ACTIVE: u32 = 0x002d_7ef8;
const AVALANCHE_DEBUG_DRAW_INSTANCE: u32 = 0x002d_8a00;
const EMITTER_RENDER: u32 = 0x0037_1688;
const C_MEMMAN_FREE: u32 = 0x0031_7e98;

// --- Guest globals, layouts and constants. -----------------------------------------------------

/// `gp`-relative flags read by the avalanche manager.
const GP_AVALANCHE_ENABLED: u32 = 0x940;
const GP_AVALANCHE_BAKE_PENDING: u32 = 0x944;
const GP_AVALANCHE_VISIBLE: u32 = 0x9cc;
const GP_AVALANCHE_FORCED: u32 = 0x10fc;
const GP_AVALANCHE_BAKE_CLEAR: u32 = 0x9d4;
const GP_AVALANCHE_START_PENDING: u32 = 0x96c;
const GP_AVALANCHE_UPDATE_PENDING: u32 = 0x970;
const GP_AVALANCHE_START_ID: u32 = 0x98c;
const GP_AVALANCHE_GROUPS: u32 = 0x9c0;
const GP_AVALANCHE_DATA: u32 = 0x9c4;
const GP_AVALANCHE_APPLIED: u32 = 0x9cc;
const GP_AVALANCHE_GRMAN: u32 = 0x2a90;
const GP_AVALANCHE_WORLD: u32 = 0x848;
const GP_AVALANCHE_DEBUG_LINES: u32 = 0x968;
const GP_AVALANCHE_DEBUG_FX: u32 = 0x964;

/// The `0x0053_8938` active-avalanche slots.
const AVALANCHE_SLOTS: u32 = 0x0053_8938;
const AVALANCHE_SLOT_SIZE: u32 = 0x1c;
const AVALANCHE_SLOT_COUNT: u32 = 16;
const AVALANCHE_SLOT_GROUP: u32 = 0x00;
const AVALANCHE_SLOT_NODES: u32 = 0x04;
const AVALANCHE_SLOT_LIMIT: u32 = 0x18;

/// The render-state stack and template of the graphics manager.
const AVALANCHE_TEMPLATE: u32 = 0x0050_1420;
const GFX_STATE_TOP: u32 = 0xe84;
const GFX_STATE_SIZE: u32 = 0x14;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_SET_MATRIX_DELTA: u32 = 0xc0;
const GFX_SET_MATRIX_FN: u32 = 0xc4;
const GFX_SET_POS_DELTA: u32 = 0xc8;
const GFX_SET_POS_FN: u32 = 0xcc;
const GFX_SET_ROT_DELTA: u32 = 0x110;
const GFX_SET_ROT_FN: u32 = 0x114;

/// The view manager reached through `app+0x84` (the game module) `-> +0x84`: `m_uiCurrentView`
/// (`+0x14`), `PlayerCamera[]` (`+4`) and `m_ViewRect[]` (`+0x18`), read through the typed
/// helpers (the rect is handed on by pointer).
const WORLD_CAMERA: u32 = 0x84;
#[cfg(test)]
const CAMERA_CURRENT: u32 = 0x14;
#[cfg(test)]
const CAMERA_VIEWS: u32 = 0x04;
#[cfg(test)]
const GAME_VIEW_MAN: u32 = 0x84;
const VIEW_ROTATION: u32 = 0x40;

/// History groups/nodes laid out in the loaded avalanche file.
const GROUP_NODES: u32 = 0x04;
const GROUP_NEXT: u32 = 0x08;
const GROUP_PAIR_COUNT: u32 = 0x0c;
const GROUP_INDEX_COUNT: u32 = 0x0e;
const GROUP_PAIR_ARRAY: u32 = 0x10;
const GROUP_INDEX_ARRAY: u32 = 0x110;
const GROUP_PAIR_STRIDE: u32 = 0x08;
const GROUP_INDEX_STRIDE: u32 = 0x04;
const NODE_POSITION: u32 = 0xe0;
const NODE_OWNED: u32 = 0xf3;
const NODE_NEXT: u32 = 0xf4;
const NODE_HISTORY: u32 = 0xfc;
const NODE_LENGTH: u32 = 0x100;
const ONE_F32_BITS: u32 = 0x3f80_0000;

/// Save-state record size and the stream `Write` slot.
#[cfg(test)]
const SAVE_RECORD_WORDS: u32 = 32;
const SAVE_RECORD_BYTES: u32 = 0x80;
const SAVE_SLOT_TIME: u32 = 0x18;
const STREAM_WRITE_DELTA: u32 = 0x08;
const STREAM_WRITE_FN: u32 = 0x0c;

/// Debug render: active nodes, the emitter sub-object and the group pair array.
const ACTIVE_NODE_DATA: u32 = 0x2e0;
const ACTIVE_NODE_NEXT: u32 = 0x2e4;
const ACTIVE_NODE_EMITTER: u32 = 0xd0;
const ACTIVE_DATA_VISIBLE: u32 = 0xf2;
const GROUP_PAIRS: u32 = 0x10;
const PAIR_NODE: u32 = 0x14;
const PAIR_NODE_POSITION: u32 = 0x40;

/// Rider chain `world+0x84 -> +0xc -> +0x28 -> +0x6c0`, and its `getPos` slot.
#[cfg(test)]
const GAME_AI: u32 = 0x0c;
#[cfg(test)]
const AI_RIDER: u32 = 0x28;
const RIDER_AVATAR: u32 = 0x6c0;
const AVATAR_GET_POS_DELTA: u32 = 0x28;
const AVATAR_GET_POS_FN: u32 = 0x2c;

/// The debug line vertex array (`D_004EDB70`, two `0x30`-byte vertices per pair).
const LINE_VERTS: u32 = 0x004e_db70;
const LINE_STRIDE: u32 = 0x60;
const VERTEX_STRIDE: u32 = 0x30;
const VERTEX_Q: u32 = 0x20;
const VERTEX_COLOR_BELOW: u32 = 0x10;
const VERTEX_COLOR_AT: u32 = 0x14;

/// Draw state word and its draw-mode bits (23-24) forced to 2.
const GRMAN_DRAW_STATE: u32 = 0xe84;
const GRMAN_DRAW_VTABLE: u32 = 0x10d8;
const GRMAN_DRAW_DELTA: u32 = 0x248;
const GRMAN_DRAW_FN: u32 = 0x24c;
const DRAW_STATE_WORD: u32 = 0x04;
const DRAW_STATE_MASK: u32 = 0xfe7f_ffff;
const DRAW_STATE_DRAW: u32 = 0x0100_0000;
const DRAW_STATE_SAVE_MASK: u32 = 0x0180_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch stack frame of `bytes` bytes below `sp`; restored on normal completion.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = old;
    }
    result
}

/// Store an 8-byte value at a possibly unaligned address (the old `sdl`/`sdr` pair).
fn store_u64_bytes(c: &mut Cpu, addr: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(addr.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

// --- VfxAvalanche_Render (0x2d9130). -----------------------------------------------------------

/// `void VfxAvalanche_Render(void)` (0x2d9130): when avalanches are on and visible (or forced),
/// push the render-state template on the graphics manager's stack, set the current view's
/// viewport rect and the current camera's position/rotation through its vtable, render the 16 active slots and pop the state.
pub fn vfx_avalanche_render(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let on = c.lw(gp.wrapping_add(GP_AVALANCHE_ENABLED)) != 0;
    let mut draw = false;
    if on && c.lw(gp.wrapping_add(GP_AVALANCHE_VISIBLE)) != 0 {
        draw = true;
    }
    if !draw && c.lw(gp.wrapping_add(GP_AVALANCHE_FORCED)) != 0 {
        draw = true;
    }
    if !draw {
        return Ok(());
    }

    let world = c.lw(gp.wrapping_sub(GP_AVALANCHE_WORLD)) as u32;
    let gfx = c.lw(gp.wrapping_add(GP_AVALANCHE_GRMAN)) as u32;
    let cams = c.lw(world.wrapping_add(WORLD_CAMERA)) as u32;
    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    let view_man = c.read_object::<GameModule, _>(cams, |g| g.view_man);
    let view = current_camera(c, view_man);

    let new_top = top.wrapping_add(GFX_STATE_SIZE);
    c.bus.write32(gfx.wrapping_add(GFX_STATE_TOP), new_top);
    let template_lo = c.bus.read64(AVALANCHE_TEMPLATE);
    let template_mid = c.bus.read64(AVALANCHE_TEMPLATE.wrapping_add(8));
    let template_hi = c.bus.read32(AVALANCHE_TEMPLATE.wrapping_add(0x10));
    store_u64_bytes(c, new_top, template_lo);
    store_u64_bytes(c, new_top.wrapping_add(8), template_mid);
    c.bus.write32(new_top.wrapping_add(0x10), template_hi);
    let flags = c.bus.read32(new_top.wrapping_add(8));
    c.bus
        .write32(new_top.wrapping_add(8), (flags & 0xffff_fc1f) | 0xe0);
    c.bus.write16(new_top.wrapping_add(0x10), 0xffff);

    // SetViewportRect(&viewMan->m_ViewRect[cur], 1): the rect stays a pointer (its reader
    // finds the typed manager around it).
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let world_now = c.lw(gp.wrapping_sub(GP_AVALANCHE_WORLD)) as u32;
    let cams_now = c.lw(world_now.wrapping_add(WORLD_CAMERA)) as u32;
    let view_man_now = c.read_object::<GameModule, _>(cams_now, |g| g.view_man);
    let cur_now = current_view(c, view_man_now);
    let matrix = view_man_now
        .wrapping_add(VIEW_RECT)
        .wrapping_add(cur_now.wrapping_mul(RECT_STRIDE));
    let matrix_delta = c.lh(vt.wrapping_add(GFX_SET_MATRIX_DELTA));
    let matrix_fn = c.lw(vt.wrapping_add(GFX_SET_MATRIX_FN)) as u32;
    let matrix_this = sx(gfx.wrapping_add(matrix_delta as u32));
    let _ = call_full(c, matrix_fn, [matrix_this, sx(matrix), 1, 0, 0, 0, 0, 0])?;

    // setPos(fov, near, far).
    let vt_pos = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let (fov, near, far) = c.read_object::<GameCamera, _>(view, |g| (g.fov, g.near, g.far));
    c.f[12] = fov;
    let pos_delta = c.lh(vt_pos.wrapping_add(GFX_SET_POS_DELTA));
    let pos_fn = c.lw(vt_pos.wrapping_add(GFX_SET_POS_FN)) as u32;
    c.f[13] = near;
    let pos_this = sx(gfx.wrapping_add(pos_delta as u32));
    c.f[14] = far;
    let _ = call_full(c, pos_fn, [pos_this, 0, 0, 0, 0, 0, 0, 0])?;

    // setRot(view + 0x10 floats): the callee reads the camera's matrix from its block.
    c.release_object(view);
    let vt_rot = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let rot_ptr = view.wrapping_add(VIEW_ROTATION);
    let rot_delta = c.lh(vt_rot.wrapping_add(GFX_SET_ROT_DELTA));
    let rot_fn = c.lw(vt_rot.wrapping_add(GFX_SET_ROT_FN)) as u32;
    let rot_this = sx(gfx.wrapping_add(rot_delta as u32));
    let _ = call_full(c, rot_fn, [rot_this, sx(rot_ptr), 0, 0, 0, 0, 0, 0])?;

    if c.lw(gp.wrapping_add(GP_AVALANCHE_ENABLED)) != 0 {
        let mut slot = AVALANCHE_SLOTS;
        let end = AVALANCHE_SLOTS.wrapping_add(AVALANCHE_SLOT_SIZE * AVALANCHE_SLOT_COUNT);
        loop {
            let _ = call_full(c, AVALANCHE_RENDER_ACTIVE, [sx(slot), 0, 0, 0, 0, 0, 0, 0])?;
            slot = sx(slot.wrapping_add(AVALANCHE_SLOT_SIZE)) as u32;
            let more = (sx(slot) as i64) < (sx(end) as i64);
            if !more {
                break;
            }
        }
    }

    let top_now = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    c.bus.write32(
        gfx.wrapping_add(GFX_STATE_TOP),
        top_now.wrapping_sub(GFX_STATE_SIZE),
    );
    Ok(())
}

// --- Avalanche_ApplyHistoryData (0x2da028). ----------------------------------------------------

/// `void Avalanche_ApplyHistoryData(void)` (0x2da028): once, when there are groups and loaded
/// history data, walk the data alongside the groups: each node takes its position (w = 1) and
/// points at its slice of the data (freeing data it owned), each group reads its pairs and
/// swapped index pairs, then the data counts as applied.
pub fn avalanche_apply_history_data(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let groups = c.lw(gp.wrapping_add(GP_AVALANCHE_GROUPS));
    if groups == 0 {
        return Ok(());
    }
    let data = c.lw(gp.wrapping_add(GP_AVALANCHE_DATA));
    if data == 0 {
        return Ok(());
    }
    let applied = c.lw(gp.wrapping_add(GP_AVALANCHE_APPLIED));
    if applied != 0 {
        return Ok(());
    }

    let mut cursor = (data as u32).wrapping_add(8);
    let mut group = groups as u32;
    let mut node = c.lw(group.wrapping_add(GROUP_NODES));
    loop {
        if node != 0 {
            loop {
                let node_addr = node as u32;
                cursor = cursor.wrapping_add(4);
                let x = c.bus.read32(cursor);
                let y = c.bus.read32(cursor.wrapping_add(4));
                let z = c.bus.read32(cursor.wrapping_add(8));
                cursor = cursor.wrapping_add(12);
                let owned = c.bus.read8(node_addr.wrapping_add(NODE_OWNED));
                let vec = (x as u128)
                    | ((y as u128) << 32)
                    | ((z as u128) << 64)
                    | ((ONE_F32_BITS as u128) << 96);
                c.bus.write128(node_addr.wrapping_add(NODE_POSITION), vec);
                if owned != 0 {
                    let old = c.lw(node_addr.wrapping_add(NODE_HISTORY));
                    if old != 0 {
                        let _ = call_full(c, C_MEMMAN_FREE, [old, 0, 0, 0, 0, 0, 0, 0])?;
                    }
                }
                let count_bits = c.bus.read32(node_addr.wrapping_add(NODE_LENGTH));
                let count = FpuF32(count_bits).to_i32();
                c.bus.write32(node_addr.wrapping_add(NODE_HISTORY), cursor);
                c.bus.write8(node_addr.wrapping_add(NODE_OWNED), 0);
                node = c.lw(node_addr.wrapping_add(NODE_NEXT));
                cursor = cursor.wrapping_add((count as u32).wrapping_mul(10));
                if node == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002d_a088);
                }
            }
        }

        let pairs = c.bus.read16(cursor) as u32;
        cursor = cursor.wrapping_add(2);
        c.bus
            .write16(group.wrapping_add(GROUP_PAIR_COUNT), pairs as u16);
        let indices = c.bus.read16(cursor) as u32;
        cursor = cursor.wrapping_add(2);
        c.bus
            .write16(group.wrapping_add(GROUP_INDEX_COUNT), indices as u16);

        if pairs != 0 {
            for i in 0..pairs {
                let value = c.bus.read32(cursor);
                cursor = cursor.wrapping_add(GROUP_PAIR_STRIDE);
                let at = group
                    .wrapping_add(GROUP_PAIR_ARRAY)
                    .wrapping_add(i.wrapping_mul(GROUP_PAIR_STRIDE));
                c.bus.write32(at.wrapping_add(4), 0);
                c.bus.write32(at, value);
                if i + 1 < pairs && event_due(c) {
                    deliver_event_here(c, 0x002d_a120);
                }
            }
        }

        if indices != 0 {
            let mut src = cursor;
            for i in 0..indices {
                let first = c.bus.read16(src);
                src = src.wrapping_add(2);
                let second = c.bus.read16(src);
                src = src.wrapping_add(2);
                let at = group
                    .wrapping_add(GROUP_INDEX_ARRAY)
                    .wrapping_add(i.wrapping_mul(GROUP_INDEX_STRIDE));
                c.bus.write16(at.wrapping_add(2), first);
                c.bus.write16(at, second);
                if i + 1 < indices && event_due(c) {
                    deliver_event_here(c, 0x002d_a158);
                }
            }
            cursor = src;
        }

        c.bus.write16(group.wrapping_add(GROUP_PAIR_COUNT), 0);
        let next = c.lw(group.wrapping_add(GROUP_NEXT)) as u32;
        if next == 0 {
            c.bus.write32(gp.wrapping_add(GP_AVALANCHE_APPLIED), 1);
            break;
        }
        group = next;
        node = c.lw(group.wrapping_add(GROUP_NODES));
        if event_due(c) {
            deliver_event_here(c, 0x002d_a070);
        }
    }
    Ok(())
}

// --- VfxAvalanche_Update (0x2d8948). -----------------------------------------------------------

/// `void VfxAvalanche_Update(void)` (0x2d8948): the avalanche manager's per-frame update: when
/// enabled, run a pending bake, re-apply the history data, start a requested avalanche and,
/// with histories loaded and an update requested, update the 16 active slots. Negative
/// one-shot requests are cleared after use.
pub fn vfx_avalanche_update(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_AVALANCHE_ENABLED)) == 0 {
        return Ok(());
    }

    if c.lw(gp.wrapping_add(GP_AVALANCHE_BAKE_PENDING)) != 0 {
        let _ = call_full(c, AVALANCHE_BAKE_ALL, [0, 0, 0, 0, 0, 0, 0, 0])?;
        c.bus.write32(gp.wrapping_add(GP_AVALANCHE_BAKE_PENDING), 0);
        c.bus.write32(gp.wrapping_add(GP_AVALANCHE_BAKE_CLEAR), 0);
    }

    let _ = call_full(c, AVALANCHE_APPLY_HISTORY_DATA, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let start = c.lw(gp.wrapping_add(GP_AVALANCHE_START_PENDING));
    let enabled_before = c.lw(gp.wrapping_add(GP_AVALANCHE_ENABLED));
    let enabled_after = if start != 0 {
        let start_id = c.lw(gp.wrapping_add(GP_AVALANCHE_START_ID));
        let _ = call_full(c, AVALANCHE_START, [start_id, 0, 0, 0, 0, 0, 0, 0])?;
        let pending = c.lw(gp.wrapping_add(GP_AVALANCHE_START_PENDING));
        if (pending as i64) < 0 {
            c.bus
                .write32(gp.wrapping_add(GP_AVALANCHE_START_PENDING), 0);
        }
        c.lw(gp.wrapping_add(GP_AVALANCHE_ENABLED))
    } else {
        enabled_before
    };
    let have_data = c.lw(gp.wrapping_add(GP_AVALANCHE_VISIBLE));
    if enabled_after == 0 || have_data == 0 {
        return Ok(());
    }
    if c.lw(gp.wrapping_add(GP_AVALANCHE_UPDATE_PENDING)) == 0 {
        return Ok(());
    }

    let mut slot = AVALANCHE_SLOTS;
    let end = AVALANCHE_SLOTS.wrapping_add(AVALANCHE_SLOT_SIZE * AVALANCHE_SLOT_COUNT);
    let pending = loop {
        let _ = call_full(c, AVALANCHE_UPDATE_ACTIVE, [sx(slot), 0, 0, 0, 0, 0, 0, 0])?;
        slot = sx(slot.wrapping_add(AVALANCHE_SLOT_SIZE)) as u32;
        let more = (sx(slot) as i64) < (sx(end) as i64);
        let pending = c.lw(gp.wrapping_add(GP_AVALANCHE_UPDATE_PENDING));
        if !more {
            break pending;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002d_89c8);
        }
    };
    if (pending as i64) < 0 {
        c.bus
            .write32(gp.wrapping_add(GP_AVALANCHE_UPDATE_PENDING), 0);
    }
    Ok(())
}

// --- Avalanche_SaveState (0x2d9cb0). -----------------------------------------------------------

/// `void Avalanche_SaveState(cPbStream* s)` (0x2d9cb0): write the 16 active slots' definition
/// indices (-1 idle) and playback times (0.0 idle) as one 0x80-byte record through `Write`.
pub fn avalanche_save_state(c: &mut Cpu, stream: u32) -> R<()> {
    with_stack(c, 0x90, |c, buffer| -> R<()> {
        for i in 0..AVALANCHE_SLOT_COUNT {
            let slot = AVALANCHE_SLOTS.wrapping_add(i.wrapping_mul(AVALANCHE_SLOT_SIZE));
            let def = c.lw(slot);
            let index = if def == 0 {
                0xffff_ffffu32
            } else {
                c.lw(def as u32) as u32
            };
            c.bus.write32(buffer.wrapping_add(4 * i), index);
            let def_now = c.lw(slot);
            let time = if def_now == 0 {
                0
            } else {
                c.bus.read32(slot.wrapping_add(SAVE_SLOT_TIME))
            };
            c.bus
                .write32(buffer.wrapping_add(0x40).wrapping_add(4 * i), time);
            if i + 1 < AVALANCHE_SLOT_COUNT && event_due(c) {
                deliver_event_here(c, 0x002d_9ce0);
            }
        }
        let vt = c.lw(stream) as u32;
        let delta = c.lh(vt.wrapping_add(STREAM_WRITE_DELTA));
        let write = c.lw(vt.wrapping_add(STREAM_WRITE_FN)) as u32;
        let this = sx(stream.wrapping_add(delta as u32));
        let _ = call_full(
            c,
            write,
            [this, sx(buffer), SAVE_RECORD_BYTES as u64, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- Avalanche_RenderActive (0x2d8ea8). --------------------------------------------------------

/// `group->pairs[j].v < this->limit` (`c.lt.s`, PS2 total order).
fn pair_below_limit(c: &mut Cpu, this: u32, pair_off: u32) -> bool {
    let group = c.lw(this) as u32;
    let limit = FpuF32(c.bus.read32(this.wrapping_add(AVALANCHE_SLOT_LIMIT)));
    let value = FpuF32(
        c.bus
            .read32(group.wrapping_add(pair_off).wrapping_add(GROUP_PAIRS)),
    );
    value.lt(limit)
}

/// `this->limit <= group->pairs[j].v` (`c.le.s`, PS2 total order).
fn pair_at_limit(c: &mut Cpu, this: u32, pair_off: u32) -> bool {
    let group = c.lw(this) as u32;
    let limit = FpuF32(c.bus.read32(this.wrapping_add(AVALANCHE_SLOT_LIMIT)));
    let value = FpuF32(
        c.bus
            .read32(group.wrapping_add(pair_off).wrapping_add(GROUP_PAIRS)),
    );
    limit.le(value)
}

/// `void tActiveAvalanche::render(tActiveAvalanche* this)` (0x2d8ea8): the avalanche debug view.
/// For each active node with data: its lines (first `gp+0x968` nodes) and its emitter
/// (`gp+0x964`); then, with lines on, one line per group pair from the pair node's position to
/// the rider's, drawn through GrMan with the draw state's bits 23-24 forced to 2.
pub fn avalanche_render_active(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let group = c.lw(this.wrapping_add(AVALANCHE_SLOT_GROUP));
    let grman = c.lw(gp.wrapping_add(GP_AVALANCHE_GRMAN)) as u32;
    if group == 0 {
        return Ok(());
    }

    let mut node_full = c.lw(this.wrapping_add(AVALANCHE_SLOT_NODES));
    let mut index: i32 = 0;
    while node_full != 0 {
        let node = node_full as u32;
        let data = c.lw(node.wrapping_add(ACTIVE_NODE_DATA));
        let lines_limit = c.lw(gp.wrapping_add(GP_AVALANCHE_DEBUG_LINES));
        if data != 0 {
            if (index as i64) < (lines_limit as i64) {
                let _ = call_full(
                    c,
                    AVALANCHE_DEBUG_DRAW_INSTANCE,
                    [node_full, 0, 0, 0, 0, 0, 0, 0],
                )?;
            }
            let fx_flag = c.lw(gp.wrapping_add(GP_AVALANCHE_DEBUG_FX));
            if fx_flag != 0 {
                let data_now = c.lw(node.wrapping_add(ACTIVE_NODE_DATA)) as u32;
                let visible = c.bus.read8(data_now.wrapping_add(ACTIVE_DATA_VISIBLE));
                if visible != 0 {
                    let emitter = sx(node.wrapping_add(ACTIVE_NODE_EMITTER));
                    let _ = call_full(c, EMITTER_RENDER, [emitter, 7, 0, 0, 0, 0, 0, 0])?;
                }
            }
        }
        node_full = c.lw(node.wrapping_add(ACTIVE_NODE_NEXT));
        index = index.wrapping_add(1);
        if node_full != 0 && event_due(c) {
            deliver_event_here(c, 0x002d_8ef0);
        }
    }

    let lines = c.lw(gp.wrapping_add(GP_AVALANCHE_DEBUG_LINES));
    if lines == 0 {
        return Ok(());
    }

    let group_now = c.lw(this.wrapping_add(AVALANCHE_SLOT_GROUP)) as u32;
    let pair_count = c.bus.read16(group_now.wrapping_add(GROUP_PAIR_COUNT)) as u32;
    if pair_count != 0 {
        let mut j: u32 = 0;
        let mut second_stride: u32 = 1;
        loop {
            let group_pair = c.lw(this.wrapping_add(AVALANCHE_SLOT_GROUP)) as u32;
            let pair_off = j.wrapping_shl(3);
            let pair_ptr = group_pair.wrapping_add(pair_off);
            let pair_node = c.lw(pair_ptr.wrapping_add(PAIR_NODE)) as u32;
            let j60 = j.wrapping_mul(LINE_STRIDE);
            let first_vertex = LINE_VERTS.wrapping_add(j60);
            let pair_vec = c.bus.read128(pair_node.wrapping_add(PAIR_NODE_POSITION));
            c.bus
                .write128(first_vertex.wrapping_add(VERTEX_Q), pair_vec);

            let below = pair_below_limit(c, this, pair_off);
            let below_color = if below { 0xff } else { 0 };
            c.bus
                .write32(first_vertex.wrapping_add(VERTEX_COLOR_BELOW), below_color);
            let at = pair_at_limit(c, this, pair_off);
            let at_color = if at { 0xff } else { 0 };
            c.bus
                .write32(first_vertex.wrapping_add(VERTEX_COLOR_AT), at_color);

            // Rider position through `avatar->getPos()`.
            let world = c.lw(gp.wrapping_sub(GP_AVALANCHE_WORLD)) as u32;
            let game = c.lw(world.wrapping_add(WORLD_CAMERA)) as u32;
            let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
            let rider = c.read_object::<Ai, _>(ai, |a| a.riders[0]);
            let avatar = rider.wrapping_add(RIDER_AVATAR);
            let vt = c.lw(avatar) as u32;
            let delta = c.lh(vt.wrapping_add(AVATAR_GET_POS_DELTA));
            let get_pos = c.lw(vt.wrapping_add(AVATAR_GET_POS_FN)) as u32;
            let pos_this = sx(avatar.wrapping_add(delta as u32));
            let pos_full = call_full(c, get_pos, [pos_this, delta, 0, 0, 0, 0, 0, 0])?;
            let pos_ptr = pos_full as u32;
            let rider_vec = c.peek_at(&[pos_ptr], |c| c.bus.read128(pos_ptr));
            let second_vec = LINE_VERTS
                .wrapping_add(VERTEX_STRIDE + VERTEX_Q)
                .wrapping_add(j60);
            c.bus.write128(second_vec, rider_vec);
            let second_vertex = LINE_VERTS.wrapping_add(second_stride.wrapping_mul(VERTEX_STRIDE));

            let below_rider = pair_below_limit(c, this, pair_off);
            let rider_below_color = if below_rider { 0xff } else { 0 };
            c.bus.write32(
                second_vertex.wrapping_add(VERTEX_COLOR_BELOW),
                rider_below_color,
            );
            let at_rider = pair_at_limit(c, this, pair_off);
            let rider_at_color = if at_rider { 0xff } else { 0 };
            c.bus
                .write32(second_vertex.wrapping_add(VERTEX_COLOR_AT), rider_at_color);

            j = j.wrapping_add(1);
            let group_after = c.lw(this.wrapping_add(AVALANCHE_SLOT_GROUP)) as u32;
            let count = c.bus.read16(group_after.wrapping_add(GROUP_PAIR_COUNT)) as i64;
            let more = (j as i32 as i64) < count;
            second_stride = second_stride.wrapping_add(2);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_8f70);
            }
        }
    }

    let ds = c.lw(grman.wrapping_add(GRMAN_DRAW_STATE)) as u32;
    let word = c.lw(ds.wrapping_add(DRAW_STATE_WORD)) as u32;
    let saved = (word & DRAW_STATE_SAVE_MASK) >> 23;
    c.bus.write32(
        ds.wrapping_add(DRAW_STATE_WORD),
        (word & DRAW_STATE_MASK) | DRAW_STATE_DRAW,
    );
    let vt = c.lw(grman.wrapping_add(GRMAN_DRAW_VTABLE)) as u32;
    let group_draw = c.lw(this.wrapping_add(AVALANCHE_SLOT_GROUP)) as u32;
    let delta = c.lh(vt.wrapping_add(GRMAN_DRAW_DELTA));
    let draw_fn = c.lw(vt.wrapping_add(GRMAN_DRAW_FN)) as u32;
    let link_count = c.bus.read16(group_draw.wrapping_add(GROUP_PAIR_COUNT)) as u64;
    let draw_this = sx(grman.wrapping_add(delta as u32));
    let _ = call_full(
        c,
        draw_fn,
        [draw_this, link_count, sx(LINE_VERTS), 0, 0, 0, 0, 0],
    )?;
    let ds_after = c.lw(grman.wrapping_add(GRMAN_DRAW_STATE)) as u32;
    let word_after = c.lw(ds_after.wrapping_add(DRAW_STATE_WORD)) as u32;
    c.bus.write32(
        ds_after.wrapping_add(DRAW_STATE_WORD),
        (word_after & DRAW_STATE_MASK) | ((saved << 23) & DRAW_STATE_SAVE_MASK),
    );
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_vfx_avalanche_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_avalanche_render(c);
    done_void(c, ra, r);
}

fn a_avalanche_apply_history_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_apply_history_data(c);
    done_void(c, ra, r);
}

fn a_vfx_avalanche_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_avalanche_update(c);
    done_void(c, ra, r);
}

fn a_avalanche_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_save_state(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_avalanche_render_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_render_active(c, arg(c, 0) as u64);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_9130, a_vfx_avalanche_render, "VfxAvalanche_Render"),
    (
        0x002d_a028,
        a_avalanche_apply_history_data,
        "Avalanche_ApplyHistoryData",
    ),
    (0x002d_8948, a_vfx_avalanche_update, "VfxAvalanche_Update"),
    (0x002d_9cb0, a_avalanche_save_state, "Avalanche_SaveState"),
    (
        0x002d_8ea8,
        a_avalanche_render_active,
        "Avalanche_RenderActive",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, LiveQuads, Rng, fill, hold_live};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `avalanche_2`).
    const GATE: u32 = DATA + 0x3cc0;
    const MAGIC: u32 = 0x5e27_0004;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x300;

    // Synthetic virtual targets (not game functions; in the fixture data range).
    const T_GET_POS: u32 = fakes::FAKE + 0x40;
    const T_DRAW: u32 = fakes::FAKE + 0x20;

    // VfxAvalanche_Render fixture.
    const R_WORLD: u32 = FIX + 0x4000;
    const R_CAMS: u32 = FIX + 0x4100;
    const R_CAM: u32 = FIX + 0x4200;
    const R_VIEW: u32 = FIX + 0x4400;
    const R_GFX: u32 = FIX + 0x5000;
    const R_VT: u32 = FIX + 0x7000;
    const R_TOP: u32 = FIX + 0x8000;

    // Avalanche_SaveState fixture.
    const S_STREAM: u32 = FIX + 0x8000;
    const S_VT: u32 = FIX + 0x8100;
    const S_DEFS: u32 = FIX + 0x8200;

    // Avalanche_ApplyHistoryData fixture.
    const A_GROUPS: u32 = FIX + 0x10000;
    const A_NODES: u32 = FIX + 0x11000;
    const A_DATA: u32 = FIX + 0x14000;

    // Avalanche_RenderActive fixture.
    const RA_THIS: u32 = FIX + 0x1c000;
    const RA_GROUP: u32 = FIX + 0x1c100;
    const RA_NODE: u32 = FIX + 0x1c400;
    const RA_DATA: u32 = FIX + 0x1d000;
    const RA_PNODE: u32 = FIX + 0x1e000;
    const RA_PVEC: u32 = FIX + 0x1e800;
    const RA_WORLD: u32 = FIX + 0x24000;
    const RA_GAME: u32 = FIX + 0x24100;
    const RA_AI: u32 = FIX + 0x24200;
    const RA_RIDER: u32 = FIX + 0x24300;
    const RA_GRMAN: u32 = FIX + 0x20000;
    const RA_GFXVT: u32 = FIX + 0x22000;
    const RA_DS: u32 = FIX + 0x23000;
    const RA_RIDEVT: u32 = FIX + 0x24800;

    // CFG words.
    const CFG_START_MUTATE: u32 = 0x00;
    const CFG_START_ENABLED: u32 = 0x04;
    const CFG_START_PENDING: u32 = 0x08;
    const CFG_UPDATE_VALUE: u32 = 0x0c;
    const CFG_UPDATE_MUTATE: u32 = 0x10;
    const CFG_UNWIND: u32 = 0x14;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_render_active(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_render_active),
                ssx3_ee::s09::f_002d8ea8__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bake_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bake_all),
                ssx3_ee::s09::f_002d96e0__generated,
            );
        }
        c.pc = if c.bus.read32(CFG + CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_apply_history_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply_history_data),
                ssx3_ee::s09::f_002da028__generated,
            );
        }
        c.pc = if c.bus.read32(CFG + CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_start),
                ssx3_ee::s09::f_002d97a8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_START_MUTATE) != 0 {
            let gp = c.g[GP][0] as u32;
            let enabled = c.bus.read32(CFG + CFG_START_ENABLED);
            c.bus
                .write32(gp.wrapping_add(GP_AVALANCHE_ENABLED), enabled);
            let start_pending = c.bus.read32(CFG + CFG_START_PENDING);
            c.bus
                .write32(gp.wrapping_add(GP_AVALANCHE_START_PENDING), start_pending);
        }
        c.pc = if c.bus.read32(CFG + CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_update_active(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_active),
                ssx3_ee::s09::f_002d7ef8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UPDATE_MUTATE) != 0 {
            let gp = c.g[GP][0] as u32;
            let update_value = c.bus.read32(CFG + CFG_UPDATE_VALUE);
            c.bus
                .write32(gp.wrapping_add(GP_AVALANCHE_UPDATE_PENDING), update_value);
        }
        c.pc = if c.bus.read32(CFG + CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_debug_draw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_debug_draw),
                ssx3_ee::s09::f_002d8a00__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_emitter_render(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emitter_render),
                ssx3_ee::s12::f_00371688__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D8EA8),
                fake_render_active,
                prev_cell(fake_render_active),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D96E0),
                fake_bake_all,
                prev_cell(fake_bake_all),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DA028),
                fake_apply_history_data,
                prev_cell(fake_apply_history_data),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D97A8),
                fake_start,
                prev_cell(fake_start),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D7EF8),
                fake_update_active,
                prev_cell(fake_update_active),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D8A00),
                fake_debug_draw,
                prev_cell(fake_debug_draw),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371688),
                fake_emitter_render,
                prev_cell(fake_emitter_render),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x1000u32 / 4) {
            c.bus.write32(FIX + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Custom miss hooks (journal record contents / return fixture pointer). -----------------

    fn render_miss(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE + 0x10 {
            c.bus.write32(JOURNAL + 0x20, c.f[12]);
            c.bus.write32(JOURNAL + 0x24, c.f[13]);
            c.bus.write32(JOURNAL + 0x28, c.f[14]);
        }
        fakes::fake_call(c, target);
    }

    fn save_state_miss(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE {
            let src = c.g[A1][0] as u32;
            for i in 0..SAVE_RECORD_WORDS {
                let v = c.bus.read32(src.wrapping_add(4 * i));
                c.bus.write32(JOURNAL.wrapping_add(4 * i), v);
            }
        }
        fakes::fake_call(c, target);
    }

    fn render_active_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == T_GET_POS {
            c.g[V0][0] = RA_PVEC as u64;
        }
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- VfxAvalanche_Render. ------------------------------------------------------------------
    // Branches: enabled off / on without visible or forced (no draw); on+visible, forced alone and
    // on+forced (draw path); all three vtable calls with their arguments, f12..f14 for setPos,
    // the template push (unaligned top states), the state flags/template writes, the 16-slot
    // RenderActive loop while enabled (skipped when enabled is off during the forced draw) and the
    // pop. Fake virtual methods via the miss hook; journal checks f14 of setPos.

    pair_void!(
        old_render,
        new_render,
        ssx3_ee::s09::f_002d9130__generated,
        a_vfx_avalanche_render
    );

    #[test]
    fn vfx_avalanche_render_boundary() {
        fakes::boundary(old_render, new_render, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_9130);
            c.hooks.miss = render_miss;
            let world = R_WORLD;
            let cams = R_CAMS;
            let cam = R_CAM;
            let view = R_VIEW;
            let gfx = R_GFX;
            let vt = R_VT;
            let top = R_TOP + 4 * (seed % 4);
            put32(
                c,
                GAME_GP + GP_AVALANCHE_ENABLED,
                ((seed % 8) & 1) * (1 + r.next_u32() % 5),
            );
            put32(c, GAME_GP + GP_AVALANCHE_VISIBLE, ((seed % 8) >> 1) & 1);
            put32(c, GAME_GP + GP_AVALANCHE_FORCED, ((seed % 8) >> 2) & 1);
            put32(c, GAME_GP.wrapping_sub(GP_AVALANCHE_WORLD), world);
            put32(c, GAME_GP + GP_AVALANCHE_GRMAN, gfx);
            put32(c, world + WORLD_CAMERA, cams);
            put32(c, cams + GAME_VIEW_MAN, cam);
            let cur = r.next_u32() % 3;
            put32(c, cam + CAMERA_CURRENT, cur);
            put32(c, cam + CAMERA_VIEWS + 4 * cur, view);
            for off in (0x18u32..0x88).step_by(4) {
                put32(c, cam + off, r.next_u32());
            }
            fill(c, &mut r, view, 0x18);
            put32(c, gfx + GFX_STATE_TOP, top);
            fill(c, &mut r, top, 0x10);
            for i in 0..5u32 {
                put32(c, AVALANCHE_TEMPLATE + 4 * i, r.next_u32());
            }
            put32(c, gfx + GFX_VTABLE, vt);
            fill(c, &mut r, vt, 0x50);
            for (i, slot) in [GFX_SET_MATRIX_DELTA, GFX_SET_POS_DELTA, GFX_SET_ROT_DELTA]
                .into_iter()
                .enumerate()
            {
                let delta = r.next_u32() as i16;
                put16(c, vt + slot, delta as u16);
                put32(c, vt + slot + 4, fakes::FAKE + 0x10 * i as u32);
            }
            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 8) % 2 == 1 {
                hold_live::<ssx3_game_base::view_man::GameViewMan>(c, cam);
            }
        });
    }

    // --- Avalanche_ApplyHistoryData. -----------------------------------------------------------
    // Branches: no groups, no data, already applied; 1-3 groups of 0-3 nodes (owned/non-owned,
    // null/non-null old history pointer and the free call), pairs 0-4 and indices 0-4, fractional
    // and integral frame counts (PS2 cvt truncation), pair/index cursor walk and applied flag.

    pair_void!(
        old_apply,
        new_apply,
        ssx3_ee::s09::f_002da028__generated,
        a_avalanche_apply_history_data
    );

    #[test]
    fn avalanche_apply_history_data_boundary() {
        fakes::boundary(old_apply, new_apply, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_a028);
            let groups_at = A_GROUPS;
            let nodes_at = A_NODES;
            let data = A_DATA;
            let mut p = data + 8;
            let n_groups = 1 + r.next_u32() % 3;
            for g in 0..n_groups {
                let group = groups_at + 0x400 * g;
                for off in (0..0x200u32).step_by(4) {
                    put32(c, group + off, r.next_u32());
                }
                let next = if g + 1 < n_groups { group + 0x400 } else { 0 };
                put32(c, group + GROUP_NEXT, next);
                let n_nodes = r.next_u32() % 4;
                let mut prev_link = group + GROUP_NODES;
                for k in 0..n_nodes {
                    let node = nodes_at + 0x1000 * g + 0x200 * k;
                    for off in (0xe0..0x110u32).step_by(4) {
                        put32(c, node + off, r.next_u32());
                    }
                    put32(c, prev_link, node);
                    prev_link = node + NODE_NEXT;
                    let count_i: u32 = match r.next_u32() % 5 {
                        0 => 0,
                        1 => 2,
                        2 => 4,
                        3 => 2,
                        _ => 4,
                    };
                    let count_f = match r.next_u32() % 3 {
                        0 => count_i as f32,
                        1 => count_i as f32 + 0.5,
                        _ => count_i as f32 + 0.9,
                    };
                    put32(c, node + NODE_LENGTH, count_f.to_bits());
                    let owned = r.next_u32() % 3;
                    put8(c, node + NODE_OWNED, (owned != 0) as u8);
                    let old = if owned == 1 {
                        if r.next_u32() % 3 == 0 {
                            0
                        } else {
                            data + 0x8000 + 0x10 * (g * 4 + k)
                        }
                    } else {
                        r.next_u32()
                    };
                    put32(c, node + NODE_HISTORY, old);
                    put32(c, p, r.next_u32());
                    p += 4;
                    for _ in 0..3 {
                        put32(c, p, r.f32(1000.0));
                        p += 4;
                    }
                    let adv = count_i.wrapping_mul(10);
                    for _ in 0..adv / 4 {
                        put32(c, p, r.next_u32());
                        p += 4;
                    }
                }
                put32(c, prev_link, 0);
                let pairs = r.next_u32() % 5;
                let indices = r.next_u32() % 5;
                put16(c, p, pairs as u16);
                p += 2;
                put16(c, p, indices as u16);
                p += 2;
                for _ in 0..pairs {
                    put32(c, p, r.f32(10.0));
                    put32(c, p + 4, r.next_u32());
                    p += 8;
                }
                for _ in 0..indices {
                    put16(c, p, (r.next_u32() & 0xffff) as u16);
                    put16(c, p + 2, (r.next_u32() & 0xffff) as u16);
                    p += 4;
                }
            }
            let groups = if seed % 9 == 0 { 0 } else { groups_at };
            let buffer = if seed % 9 == 1 { 0 } else { data };
            let applied = if seed % 9 == 2 { 1 } else { 0 };
            put32(c, GAME_GP + GP_AVALANCHE_GROUPS, groups);
            put32(c, GAME_GP + GP_AVALANCHE_DATA, buffer);
            put32(c, GAME_GP + GP_AVALANCHE_APPLIED, applied);
        });
    }

    // --- VfxAvalanche_Update. ------------------------------------------------------------------
    // Branches: enabled off; bake pending off/on (clears both flags); Start pending zero, positive
    // and negative (cleared after Start), Start mutating enabled and pending (re-read enabled,
    // negative pending clear); have_data off/on; update pending zero/positive/negative; the 16
    // UpdateActive calls with a fake mutating update pending (read after each call) and the
    // negative clear; callee unwind.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s09::f_002d8948__generated,
        a_vfx_avalanche_update
    );

    #[test]
    fn vfx_avalanche_update_boundary() {
        fakes::boundary(old_update, new_update, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_8948);
            let enabled = if seed % 16 == 0 { 0 } else { 1 };
            let bake = (seed >> 1) & 1;
            let start_mode = (seed >> 2) % 4;
            let have = if ((seed >> 4) % 4) == 0 { 0 } else { 1 };
            let update_mode = (seed / 16) % 3;
            put32(c, GAME_GP + GP_AVALANCHE_ENABLED, enabled);
            put32(c, GAME_GP + GP_AVALANCHE_BAKE_PENDING, bake);
            put32(c, GAME_GP + GP_AVALANCHE_BAKE_CLEAR, r.next_u32());
            put32(
                c,
                GAME_GP + GP_AVALANCHE_START_PENDING,
                match start_mode {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => 0x0000_0002,
                },
            );
            put32(
                c,
                GAME_GP + GP_AVALANCHE_START_ID,
                FIX + (r.next_u32() & 0xfff0),
            );
            put32(c, GAME_GP + GP_AVALANCHE_VISIBLE, have);
            put32(
                c,
                GAME_GP + GP_AVALANCHE_UPDATE_PENDING,
                match update_mode {
                    0 => 0,
                    1 => 1 + r.next_u32() % 0x7fff,
                    _ => 0x8000_0000 | r.next_u32(),
                },
            );
            if start_mode == 3 {
                put32(c, CFG + CFG_START_MUTATE, 1);
                put32(
                    c,
                    CFG + CFG_START_ENABLED,
                    if (seed / 8) % 2 == 0 { 0 } else { 1 },
                );
                put32(
                    c,
                    CFG + CFG_START_PENDING,
                    if (seed / 8) % 3 == 0 {
                        0x8000_0000
                    } else {
                        0x0000_0002
                    },
                );
            }
            if update_mode == 1 {
                put32(c, CFG + CFG_UPDATE_MUTATE, 1);
                put32(
                    c,
                    CFG + CFG_UPDATE_VALUE,
                    match (seed / 8) % 3 {
                        0 => 0x8000_0000,
                        1 => 0,
                        _ => 1,
                    },
                );
            } else if update_mode == 2 {
                put32(c, CFG + CFG_UPDATE_MUTATE, 1);
                put32(c, CFG + CFG_UPDATE_VALUE, 0x8000_0002);
            }
            if seed % 19 == 0 {
                put32(c, CFG + CFG_UNWIND, 1);
            }
        });
    }

    // --- Avalanche_SaveState. ------------------------------------------------------------------
    // Branches: the 16 slots each idle (def 0) with time 0.0 or active with a definition index and
    // playback time, plus the stream Write vtable call with positive/negative/zero delta. The miss
    // hook journals the 0x80-byte record so the RAM diff checks its contents.

    pair_void!(
        old_save,
        new_save,
        ssx3_ee::s09::f_002d9cb0__generated,
        a_avalanche_save_state
    );

    #[test]
    fn avalanche_save_state_boundary() {
        fakes::boundary(old_save, new_save, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_9cb0);
            c.hooks.miss = save_state_miss;
            for i in 0..AVALANCHE_SLOT_COUNT {
                let slot = AVALANCHE_SLOTS.wrapping_add(i * AVALANCHE_SLOT_SIZE);
                for off in (0..AVALANCHE_SLOT_SIZE).step_by(4) {
                    put32(c, slot + off, r.next_u32());
                }
                let idle = (seed + i) % 3 == 0 || seed % 11 == 0;
                put32(c, slot, if idle { 0 } else { S_DEFS + 0x10 * i });
                put32(c, S_DEFS + 0x10 * i, r.next_u32());
                put32(c, slot + SAVE_SLOT_TIME, r.edge_f32());
            }
            put32(c, S_STREAM, S_VT);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 0x10,
                2 => -0x10,
                3 => 0x7ff0,
                _ => r.next_u32() as i16,
            };
            put16(c, S_VT + STREAM_WRITE_DELTA, delta as u16);
            put32(c, S_VT + STREAM_WRITE_FN, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | S_STREAM as u64;
        });
    }

    // --- Avalanche_RenderActive. ---------------------------------------------------------------
    // Branches: null group; active chains of 0-3 nodes with data null/non-null, lines limit
    // 0/1/2/3/negative (DebugDrawInstance call vs skip), debug fx off/on, data visible flag
    // 0/non-zero (emitter render call); lines off returning after the node loop; pairs 0-3 with
    // below/at/above limit colours for both vertices, rider getPos vector copy, GrMan draw state
    // bits saved/restored (0-3) and draw call; positive/negative vtable deltas.

    pair_void!(
        old_render_active,
        new_render_active,
        ssx3_ee::s09::f_002d8ea8__generated,
        a_avalanche_render_active
    );

    #[test]
    fn avalanche_render_active_boundary() {
        fakes::boundary(old_render_active, new_render_active, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_8ea8);
            c.hooks.miss = render_active_miss;
            fill(c, &mut r, RA_THIS, 0x10);
            put32(
                c,
                RA_THIS + AVALANCHE_SLOT_GROUP,
                if seed % 23 == 0 { 0 } else { RA_GROUP },
            );
            put32(c, RA_THIS + AVALANCHE_SLOT_LIMIT, 5.0f32.to_bits());
            let pairs = (seed % 4) as u32;
            for off in (0..0x200u32).step_by(4) {
                put32(c, RA_GROUP + off, r.next_u32());
            }
            put16(c, RA_GROUP + GROUP_PAIR_COUNT, pairs as u16);
            for j in 0..pairs {
                let value = match ((seed / 4) + j) % 3 {
                    0 => 3.0f32,
                    1 => 5.0f32,
                    _ => 7.0f32,
                };
                put32(c, RA_GROUP + GROUP_PAIRS + 8 * j, value.to_bits());
                let pnode = RA_PNODE + 0x100 * j;
                put32(c, RA_GROUP + GROUP_PAIRS + 4 + 8 * j, pnode);
                fill(c, &mut r, pnode + 0x40, 4);
            }
            let node_count = (seed / 2) % 4;
            let lines_choice = [0u32, 1, 2, 3, 4, 0xffff_ffff][((seed / 7) % 6) as usize];
            put32(c, GAME_GP + GP_AVALANCHE_DEBUG_LINES, lines_choice);
            put32(c, GAME_GP + GP_AVALANCHE_DEBUG_FX, (seed / 13) % 2);
            for k in 0..node_count {
                let node = RA_NODE + 0x400 * k;
                fill(c, &mut r, node, 0x2f0 / 4);
                let data = RA_DATA + 0x200 * k;
                fill(c, &mut r, data, 0x40);
                put8(
                    c,
                    data + ACTIVE_DATA_VISIBLE,
                    if (seed / (3 + k)) % 2 == 0 { 0 } else { 1 },
                );
                let has_data = (seed / (5 + k)) % 3 != 0;
                put32(c, node + ACTIVE_NODE_DATA, if has_data { data } else { 0 });
                let next = if k + 1 < node_count { node + 0x400 } else { 0 };
                put32(c, node + ACTIVE_NODE_NEXT, next);
            }
            put32(
                c,
                RA_THIS + AVALANCHE_SLOT_NODES,
                if node_count == 0 { 0 } else { RA_NODE },
            );

            // GrMan, its draw state and draw vtable.
            put32(c, GAME_GP + GP_AVALANCHE_GRMAN, RA_GRMAN);
            put32(c, RA_GRMAN + GRMAN_DRAW_STATE, RA_DS);
            for i in 0..8u32 {
                put32(c, RA_DS + 4 * i, r.next_u32());
            }
            let saved = (seed / 3) % 4;
            let word = (r.next_u32() & !DRAW_STATE_SAVE_MASK) | (saved << 23);
            put32(c, RA_DS + DRAW_STATE_WORD, word);
            put32(c, RA_GRMAN + GRMAN_DRAW_VTABLE, RA_GFXVT);
            fill(c, &mut r, RA_GFXVT, 0xa0);
            let draw_delta: i16 = match seed % 5 {
                0 => 0,
                1 => 0x20,
                2 => -0x20,
                3 => 0x7ff0,
                _ => r.next_u32() as i16,
            };
            put16(c, RA_GFXVT + GRMAN_DRAW_DELTA, draw_delta as u16);
            put32(c, RA_GFXVT + GRMAN_DRAW_FN, T_DRAW);

            // World -> game -> AI -> rider -> avatar getPos vtable.
            put32(c, GAME_GP.wrapping_sub(GP_AVALANCHE_WORLD), RA_WORLD);
            put32(c, RA_WORLD + WORLD_CAMERA, RA_GAME);
            put32(c, RA_GAME + GAME_AI, RA_AI);
            put32(c, RA_AI + AI_RIDER, RA_RIDER);
            put32(c, RA_RIDER + RIDER_AVATAR, RA_RIDEVT);
            fill(c, &mut r, RA_RIDEVT, 0x10);
            let pos_delta: i16 = match seed % 4 {
                0 => 0,
                1 => 0x10,
                2 => -0x10,
                _ => r.next_u32() as i16,
            };
            put16(c, RA_RIDEVT + AVATAR_GET_POS_DELTA, pos_delta as u16);
            put32(c, RA_RIDEVT + AVATAR_GET_POS_FN, T_GET_POS);
            fill(c, &mut r, RA_PVEC, 4);
            hold_live::<LiveQuads>(c, RA_PVEC);
            c.g[A0][0] = high_bits(&mut r, seed) | RA_THIS as u64;
        });
    }
}
