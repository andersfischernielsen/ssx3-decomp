//! `worldview_3` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldview-3`): the `cPS2ChunkResolve_Release` message handler.
//!
//! `cPS2ChunkResolve_Release` (0x003a_b498) is native: the item's bounding box is read as Rust
//! words and its spatial key is the owned result of
//! `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value`, so no box or key frame is
//! written by a callee and read back. The hash root is picked from the key's signs; only the
//! 16-byte key (`level, x, y, z`) lent to the register-level `SpatialHash_Remove` (0x003284b8) is
//! a one-call `with_frame` buffer this body fills (the accepted bridge).
//!
//! Messages 1/3/5/6/7/8 re-file items in the spatial hash (box from the item, key, hash remove
//! and delete an empty root node); 9/10 forward `param >> 8` (plus `self+0x10` for 10) to the
//! mission manager's vtable slot 50; 11/13-22 call one subsystem each (occluders, world sound,
//! painter/script paths, camera triggers, locators, mission data, mission stub, track paths,
//! race paths, avalanche reset). Returns `data` (whole 64-bit lane; 0 for message 14).
//!
//! Not reproduced on purpose: cycle charges, guest stack frame saves and register restores
//! (except the key lent to `SpatialHash_Remove`), event delivery at the old loop back edges (native code
//! charges no cycles, so 60 Hz boundary fixtures never make an event due), stale argument
//! registers for callees that ignore them, and register/FPU leftovers. Kernel services: none.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x003a_b498,
    native::a_cps2_chunk_resolve_release,
    "cPS2ChunkResolve_Release",
)];

mod native {
    use crate::abi::{addu, arg64, ret};
    use crate::call::{JOB_RA, Unwound, call_ptr};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_game_base::race::GameModule;
    use ssx3_game_base::world::{current_world, world_painter_man};
    use ssx3_game_intersect::aifwddiff::{Key, spatial_key_from_aabb_value};

    type R<T> = Result<T, Unwound>;

    // --- Guest functions still called by address. ---------------------------------------------

    const HASH_REMOVE: u32 = 0x0032_84b8;
    const DELETE: u32 = 0x0031_7e50;
    const GET_GAME_MODULE: u32 = 0x0028_b1c8;
    const UNLOAD_SECTION_SOUND: u32 = 0x002b_6b30;
    const CAMERA_RELOAD: u32 = 0x0016_cf18;
    const UNLOAD_WP_FILE: u32 = 0x002b_b5a8;
    const SET_LOCATOR_TABLE: u32 = 0x0027_8a58;
    const GET_AUDIO_INSTANCE: u32 = 0x0028_b180;
    const UNLOAD_MEMORY_BANK: u32 = 0x0028_6d18;
    const GET_BE: u32 = 0x0014_dc80;
    const BE_INTERFACE: u32 = 0x0014_dd58;
    const MISSION_STUB: u32 = 0x0015_47e0;
    const CLEAR_PATH_DATA: u32 = 0x0021_0608;
    const GET_OCCLUSION_MAN: u32 = 0x003a_d198;
    const REMOVE_OCCLUDER: u32 = 0x0024_2570;
    const SET_TRACK_PATHS: u32 = 0x0012_a490;
    const AVALANCHE_RESET: u32 = 0x002d_9b40;

    // --- Guest layouts and constants. ---------------------------------------------------------

    /// The key lent to `SpatialHash_Remove`: level, x, y, z.
    const KEY_BYTES: u32 = 0x10;

    /// `cPS2ChunkResolve` fields.
    const SELF_VT: u32 = 0x8;
    const SELF_HASH: u32 = 0xc;
    const SELF_BASE: u32 = 0x10;

    /// Spatial hash: update counter and the eight 0x14-byte records (root at +0x10).
    const HASH_UPDATES: u32 = 0xa0;
    const ROOT_NODE: u32 = 0x10;

    /// Item fields.
    const ITEM_KIND: u32 = 0x8;
    const LIST_COUNT: u32 = 0x20;
    const LIST_FIRST: u32 = 0x24;
    const ITEM_NEXT: u32 = 0x64;
    const ITEM_BOX: u32 = 0x6c;

    /// Virtual slots.
    const VT_SLOT6_DELTA: u32 = 0xb0;
    const VT_SLOT6_FN: u32 = 0xb4;
    const MISSION_VTABLE: u32 = 0x10d8;
    const MISSION_SLOT_DELTA: u32 = 0x190;
    const MISSION_SLOT_FN: u32 = 0x194;

    /// `gp`-relative globals.
    const GP_MISSION_MAN: u32 = 0x2a90;
    const GP_LOCATORS_NEG: u32 = 0x84c;
    const GP_WORLD_NEG: u32 = 0x848;

    // --- Helpers. -----------------------------------------------------------------------------

    /// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return
    /// and left lowered when `f` unwinds (the generated body does not restore it either).
    fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let stack = c.g[SP][0];
        let base = (stack as u32).wrapping_sub(bytes);
        c.g[SP][0] = sx(base);
        let r = f(c, base);
        if r.is_ok() {
            c.g[SP][0] = stack;
        }
        r
    }

    /// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
    /// its whole 64-bit `v0`.
    fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
        for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
            c.g[r][0] = v;
        }
        call_ptr(c, target, JOB_RA)?;
        Ok(c.g[V0][0])
    }

    /// The item's box (`base + off`: min xyz, then max xyz) as Rust words.
    fn read_box(c: &mut Cpu, base: u32, off: u32) -> ([u32; 3], [u32; 3]) {
        let src = base.wrapping_add(off);
        let min = [0u32, 4, 8].map(|o| c.lw(src.wrapping_add(o)) as u32);
        let max = [0xcu32, 0x10, 0x14].map(|o| c.lw(src.wrapping_add(o)) as u32);
        (min, max)
    }

    /// Pick one of the eight hash records by the signs of the key's cell (negative x adds 0x50,
    /// y adds 0x28, z adds 0x14). Returns the full record pointer lane as the generated code
    /// computes it.
    fn pick_root(hash_full: u64, key: Key) -> u64 {
        let mut rx = sx((hash_full as u32).wrapping_add(0x50));
        if key.x >= 0 {
            rx = hash_full;
        }
        let mut ry = sx((rx as u32).wrapping_add(0x28));
        if key.y >= 0 {
            ry = rx;
        }
        let mut root = sx((ry as u32).wrapping_add(0x14));
        if key.z >= 0 {
            root = ry;
        }
        root
    }

    /// Read the box, count the hash update, get the key as a value and return the selected hash
    /// record pointer with it.
    fn refile_box(c: &mut Cpu, self_full: u64, data_lo: u32, off: u32) -> R<(u64, Key)> {
        let (min, max) = read_box(c, data_lo, off);
        let hash_full = c.lw((self_full as u32).wrapping_add(SELF_HASH));
        let hash_lo = hash_full as u32;
        let updates = c.lw(hash_lo.wrapping_add(HASH_UPDATES));
        let updates_plus = (updates as u32).wrapping_add(1);
        c.sw(hash_lo.wrapping_add(HASH_UPDATES), updates_plus as u64);
        let key = spatial_key_from_aabb_value(c, min, max)?;
        Ok((pick_root(hash_full, key), key))
    }

    /// `SpatialHash_Remove(node, kind, item, &key, root)` with the key lent as a one-call buffer.
    fn hash_remove(c: &mut Cpu, node_ptr: u64, kind: u64, item: u64, key: Key, root: u64) -> R<()> {
        with_frame(c, KEY_BYTES, |c, buf| {
            c.sw(buf, key.level as u32 as u64);
            c.sw(buf.wrapping_add(4), key.x as u32 as u64);
            c.sw(buf.wrapping_add(8), key.y as u32 as u64);
            c.sw(buf.wrapping_add(0xc), key.z as u32 as u64);
            call_full(
                c,
                HASH_REMOVE,
                [node_ptr, kind, item, sx(buf), root, 0, 0, 0],
            )?;
            Ok(())
        })
    }

    /// True when the node at `node_lo` has none of its eight child words (`+0..+0x1c`) and its
    /// three item words (`+0x20..+0x28`) set, in the generated read order.
    fn node_is_empty(c: &mut Cpu, node_lo: u32) -> bool {
        for i in 0..8u32 {
            if c.lw(node_lo.wrapping_add(4 * i)) != 0 {
                return false;
            }
        }
        for j in 0..3u32 {
            if c.lw(node_lo.wrapping_add(0x20 + 4 * j)) != 0 {
                return false;
            }
        }
        true
    }

    /// The inlined `update_B498`: remove `data` as `kind` from the root selected from the box at
    /// `data+off`, then delete the root's node when it is empty (and clear the root word).
    fn update_box_item(c: &mut Cpu, self_full: u64, data_full: u64, off: u32, kind: u64) -> R<()> {
        let (root, key) = refile_box(c, self_full, data_full as u32, off)?;
        let root_lo = root as u32;
        let node_ptr = c.lw(root_lo.wrapping_add(ROOT_NODE));
        hash_remove(c, node_ptr, kind, data_full, key, root)?;
        let node_lo = c.lw(root_lo.wrapping_add(ROOT_NODE)) as u32;
        if node_is_empty(c, node_lo) {
            let node_ptr = c.lw(root_lo.wrapping_add(ROOT_NODE));
            call_full(c, DELETE, [node_ptr, 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(root_lo.wrapping_add(ROOT_NODE), 0);
        }
        Ok(())
    }

    /// The virtual call of message 6 (`self->vt` at `self+8`, slot 22 at `+0xb0`): returns the
    /// whole 64-bit answer.
    fn call_slot6(c: &mut Cpu, self_full: u64, data_full: u64) -> R<u64> {
        let vt = c.lw((self_full as u32).wrapping_add(SELF_VT));
        let vt_lo = vt as u32;
        let delta = c.lh(vt_lo.wrapping_add(VT_SLOT6_DELTA));
        let target = c.lw(vt_lo.wrapping_add(VT_SLOT6_FN)) as u32;
        let this = addu(self_full, delta);
        call_full(c, target, [this, data_full, 0, 0, 0, 0, 0, 0])
    }

    /// The mission manager's vtable slot 50 (`mgr+0x10d8` vtable, slot at `+0x190/+0x194`).
    fn call_mission(c: &mut Cpu, manager: u64, vt: u64, arg: u64) -> R<()> {
        let vt_lo = vt as u32;
        let delta = c.lh(vt_lo.wrapping_add(MISSION_SLOT_DELTA));
        let target = c.lw(vt_lo.wrapping_add(MISSION_SLOT_FN)) as u32;
        let this = addu(manager, delta);
        let _ = call_full(c, target, [this, arg, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    }

    // --- cPS2ChunkResolve_Release (0x003ab498), held under Rule 4. ----------------------------

    /// `void* cPS2ChunkResolve_Release(self, msg, param, data)` (0x3ab498; the world view's
    /// message handler). See the module header for the held key/box scratch frontier.
    pub(crate) fn cps2_chunk_resolve_release(
        c: &mut Cpu,
        self_full: u64,
        msg_full: u64,
        param_full: u64,
        data_full: u64,
    ) -> R<u64> {
        if msg_full >= 0x17 {
            return Ok(data_full);
        }
        {
            let data_lo = data_full as u32;
            match msg_full {
                1 => {
                    update_box_item(c, self_full, data_full, 0x158, 1)?;
                    Ok(data_full)
                }
                3 => {
                    update_box_item(c, self_full, data_full, 0x60, 0)?;
                    Ok(data_full)
                }
                5 => {
                    c.sw(data_lo.wrapping_add(ITEM_KIND), 7);
                    update_box_item(c, self_full, data_full, 0x68, 2)?;
                    Ok(data_full)
                }
                6 => {
                    let result = call_slot6(c, self_full, data_full)?;
                    if result == 0 {
                        return Ok(data_full);
                    }
                    c.sw(data_lo.wrapping_add(ITEM_KIND), 6);
                    update_box_item(c, self_full, data_full, 0x44, 2)?;
                    Ok(data_full)
                }
                7 => {
                    c.sw(data_lo.wrapping_add(ITEM_KIND), 8);
                    update_box_item(c, self_full, data_full, 0x28, 2)?;
                    Ok(data_full)
                }
                8 => {
                    let count = c.lw(data_lo.wrapping_add(LIST_COUNT)) as i64;
                    if count <= 0 {
                        return Ok(data_full);
                    }
                    let mut item = c.lw(data_lo.wrapping_add(LIST_FIRST));
                    let mut iteration: u32 = 0;
                    loop {
                        let item_lo = item as u32;
                        let (min, max) = read_box(c, item_lo, ITEM_BOX);
                        c.sw(item_lo.wrapping_add(ITEM_KIND), 1);
                        let hash_full = c.lw((self_full as u32).wrapping_add(SELF_HASH));
                        let hash_lo = hash_full as u32;
                        let updates = c.lw(hash_lo.wrapping_add(HASH_UPDATES));
                        let updates_plus = (updates as u32).wrapping_add(1);
                        c.sw(hash_lo.wrapping_add(HASH_UPDATES), updates_plus as u64);
                        let key = spatial_key_from_aabb_value(c, min, max)?;
                        let root = pick_root(hash_full, key);
                        let root_lo = root as u32;
                        let node_ptr = c.lw(root_lo.wrapping_add(ROOT_NODE));
                        hash_remove(c, node_ptr, 2, item, key, root)?;
                        let node_lo = c.lw(root_lo.wrapping_add(ROOT_NODE)) as u32;
                        // S2 advances exactly once per list item: at the first non-empty child
                        // 0..5, else unconditionally at child 6.
                        let next_iteration = iteration.wrapping_add(1);
                        let mut empty = true;
                        for i in 0..8u32 {
                            let child = c.lw(node_lo.wrapping_add(4 * i));
                            if child != 0 {
                                empty = false;
                                break;
                            }
                        }
                        if empty {
                            for j in 0..3u32 {
                                if c.lw(node_lo.wrapping_add(0x20 + 4 * j)) != 0 {
                                    empty = false;
                                    break;
                                }
                            }
                        }
                        if empty {
                            let node_ptr = c.lw(root_lo.wrapping_add(ROOT_NODE));
                            call_full(c, DELETE, [node_ptr, 0, 0, 0, 0, 0, 0, 0])?;
                            c.sw(root_lo.wrapping_add(ROOT_NODE), 0);
                        }
                        let count_now = c.lw(data_lo.wrapping_add(LIST_COUNT));
                        let more = (sx(next_iteration) as i64) < (count_now as i64);
                        let next = c.lw(item_lo.wrapping_add(ITEM_NEXT));
                        if !more {
                            break;
                        }
                        item = next;
                        iteration = next_iteration;
                    }
                    Ok(data_full)
                }
                9 => {
                    let manager = c.lw((c.g[GP][0] as u32).wrapping_add(GP_MISSION_MAN));
                    let arg = sx((param_full as u32) >> 8);
                    let vt = c.lw((manager as u32).wrapping_add(MISSION_VTABLE));
                    call_mission(c, manager, vt, arg)?;
                    Ok(data_full)
                }
                10 => {
                    let manager = c.lw((c.g[GP][0] as u32).wrapping_add(GP_MISSION_MAN));
                    let shifted = sx((param_full as u32) >> 8);
                    let base = c.lw((self_full as u32).wrapping_add(SELF_BASE));
                    let vt = c.lw((manager as u32).wrapping_add(MISSION_VTABLE));
                    let arg = sx((shifted as u32).wrapping_add(base as u32));
                    call_mission(c, manager, vt, arg)?;
                    Ok(data_full)
                }
                11 => {
                    let occ = call_full(c, GET_OCCLUSION_MAN, [0; 8])?;
                    let _ = call_full(c, REMOVE_OCCLUDER, [occ, data_full, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                13 => {
                    let module = call_full(c, GET_GAME_MODULE, [0; 8])?;
                    let sound =
                        sx(c.read_object::<GameModule, _>(module as u32, |g| g.world_sound));
                    let _ = call_full(
                        c,
                        UNLOAD_SECTION_SOUND,
                        [sound, data_full, param_full, 0, 0, 0, 0, 0],
                    )?;
                    Ok(data_full)
                }
                14 => {
                    let world = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_WORLD_NEG));
                    let arg = param_full & 0xff;
                    let wrap = c.lw((world as u32).wrapping_add(0x84));
                    let handle = sx(c.read_object::<GameModule, _>(wrap as u32, |g| g.ai));
                    let _ = call_full(c, SET_TRACK_PATHS, [handle, arg, 0, 0, 0, 0, 0, 0])?;
                    Ok(0)
                }
                15 => {
                    let world = current_world(c);
                    let byte = param_full & 0xff;
                    if world == 0 {
                        return Ok(data_full);
                    }
                    let slot = (byte as u32).wrapping_mul(0xc);
                    let painter = world_painter_man(c, world);
                    let base = c.lw(painter.wrapping_add(4));
                    let entry = sx((base as u32).wrapping_add(slot));
                    let _ = call_full(c, UNLOAD_WP_FILE, [entry, 0, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                17 => {
                    let _ = call_full(c, CAMERA_RELOAD, [param_full, 0, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                18 => {
                    let ambient = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_LOCATORS_NEG));
                    let byte = param_full & 0xff;
                    let _ = call_full(c, SET_LOCATOR_TABLE, [ambient, byte, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                19 => {
                    let be = call_full(c, GET_BE, [0; 8])?;
                    let iface = call_full(c, BE_INTERFACE, [be, 0xa, 0, 0, 0, 0, 0, 0])?;
                    let byte = param_full & 0xff;
                    let _ = call_full(c, MISSION_STUB, [iface, byte, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                20 => {
                    let audio = call_full(c, GET_AUDIO_INSTANCE, [0; 8])?;
                    let _ = call_full(
                        c,
                        UNLOAD_MEMORY_BANK,
                        [audio, param_full, data_full, 0, 0, 0, 0, 0],
                    )?;
                    Ok(data_full)
                }
                21 => {
                    let _ = call_full(c, CLEAR_PATH_DATA, [data_full, 0, 0, 0, 0, 0, 0, 0])?;
                    Ok(data_full)
                }
                22 => {
                    let _ = call_full(c, AVALANCHE_RESET, [0; 8])?;
                    Ok(data_full)
                }
                _ => Ok(data_full),
            }
        }
    }

    /// Adapter of `cPS2ChunkResolve_Release`.
    pub(crate) fn a_cps2_chunk_resolve_release(c: &mut Cpu) {
        let ra = c.g[RA][0];
        if let Ok(v) =
            cps2_chunk_resolve_release(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3))
        {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            ret(c);
        }
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::native::a_cps2_chunk_resolve_release;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::GameModule;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `worldview_3`).
    const GATE: u32 = DATA + 0x4330;
    const MAGIC: u32 = 0x5e30_0008;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_VIRT6: u32 = CFG + 0x20;
    const CFG_MODULE: u32 = CFG + 0x28;
    const CFG_BE: u32 = CFG + 0x30;
    const CFG_IFACE: u32 = CFG + 0x38;
    const CFG_AUDIO: u32 = CFG + 0x40;
    const CFG_OCC: u32 = CFG + 0x48;

    const SELF: u32 = F + 0x1000;
    const VT6: u32 = F + 0x1100;
    const HASH: u32 = F + 0x1200;
    const NODES: u32 = F + 0x2000;
    const NODE_STRIDE: u32 = 0x40;
    const DATA_ITEM: u32 = F + 0x3000;
    const LIST: u32 = F + 0x4000;
    const ITEM_STRIDE: u32 = 0x100;
    const MISSION: u32 = F + 0x5000;
    const MISSION_VT: u32 = F + 0x6200;
    const WORLD: u32 = F + 0x7000;
    const WORLD_WRAP: u32 = F + 0xa000;
    const MODULE_OBJ: u32 = F + 0x9000;
    const WPF: u32 = F + 0x7200;
    const WPF_TABLE: u32 = F + 0x7300;
    const WPF_ENTRIES: u32 = F + 0x7400;
    const AUDIO: u32 = F + 0x8000;
    const BE_OBJ: u32 = F + 0x8100;
    const IFACE_OBJ: u32 = F + 0x8200;
    const OCC_OBJ: u32 = F + 0x8300;
    const AMBIENT_OBJ: u32 = F + 0x8400;
    const WORLD_PTR: u32 = F + 0x8500;

    /// Virtual call targets (real addresses with override slots; fixture fakes answer them).
    const VIRT_MGR: u32 = 0x003a_bf20;
    const VIRT6: u32 = 0x003a_bf50;

    const ENTRY: u32 = 0x003a_b498;
    const JUMP_TABLE: u32 = 0x0049_5010;
    const TABLE_WORDS: [u32; 23] = [
        0x003a_be10,
        0x003a_b4f0,
        0x003a_be10,
        0x003a_b664,
        0x003a_be10,
        0x003a_bbb0,
        0x003a_b918,
        0x003a_ba70,
        0x003a_b798,
        0x003a_b628,
        0x003a_b638,
        0x003a_bdcc,
        0x003a_be10,
        0x003a_bd04,
        0x003a_bde8,
        0x003a_bd34,
        0x003a_be10,
        0x003a_bd24,
        0x003a_bd60,
        0x003a_bd94,
        0x003a_bd74,
        0x003a_bdbc,
        0x003a_be08,
    ];

    // --- Gated fake callees. -------------------------------------------------------------------

    fn finish(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_zero {
        ($name:ident, $addr:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                c.g[V0][0] = 0;
                finish(c);
            }
        };
    }

    macro_rules! gated_u64 {
        ($name:ident, $addr:expr, $gen:path, $cfg:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                c.g[V0][0] = c.bus.read64($cfg);
                finish(c);
            }
        };
    }

    /// `SpatialHash_Remove` (0x3284b8): records the lanes it was given and the key it was lent
    /// (the key's address is a stack cell and is not compared), answers 0.
    fn fake_hash_remove(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hash_remove),
                ssx3_ee::s10::f_003284b8__generated,
            );
        }
        let n = c.bus.read32(F + 0x80);
        c.bus.write32(F + 0x80, n.wrapping_add(1));
        let rec = F + 0x800 + 0x40 * (n & 15);
        for (i, r) in [A0, A1, A2, T0].into_iter().enumerate() {
            let v = c.g[r][0];
            c.bus.write64(rec + 8 * i as u32, v);
        }
        let key = c.g[A3][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(key.wrapping_add(4 * i));
            c.bus.write32(rec + 0x20 + 4 * i, w);
        }
        c.g[V0][0] = 0;
        finish(c);
    }

    gated_zero!(
        fake_delete,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated_u64!(
        fake_28b1c8,
        0x0028_b1c8,
        ssx3_ee::s07::f_0028b1c8__generated,
        CFG_MODULE
    );
    gated_zero!(
        fake_2b6b30,
        0x002b_6b30,
        ssx3_ee::s08::f_002b6b30__generated
    );
    gated_zero!(
        fake_16cf18,
        0x0016_cf18,
        ssx3_ee::s02::f_0016cf18__generated
    );
    gated_zero!(
        fake_2bb5a8,
        0x002b_b5a8,
        ssx3_ee::s08::f_002bb5a8__generated
    );
    gated_zero!(
        fake_278a58,
        0x0027_8a58,
        ssx3_ee::s07::f_00278a58__generated
    );
    gated_u64!(
        fake_28b180,
        0x0028_b180,
        ssx3_ee::s07::f_0028b180__generated,
        CFG_AUDIO
    );
    gated_zero!(
        fake_286d18,
        0x0028_6d18,
        ssx3_ee::s07::f_00286d18__generated
    );
    gated_u64!(
        fake_14dc80,
        0x0014_dc80,
        ssx3_ee::s01::f_0014dc80__generated,
        CFG_BE
    );
    gated_u64!(
        fake_14dd58,
        0x0014_dd58,
        ssx3_ee::s01::f_0014dd58__generated,
        CFG_IFACE
    );
    gated_zero!(
        fake_1547e0,
        0x0015_47e0,
        ssx3_ee::s01::f_001547e0__generated
    );
    gated_zero!(
        fake_210608,
        0x0021_0608,
        ssx3_ee::s05::f_00210608__generated
    );
    gated_u64!(
        fake_3ad198,
        0x003a_d198,
        ssx3_ee::s13::f_003ad198__generated,
        CFG_OCC
    );
    gated_zero!(
        fake_242570,
        0x0024_2570,
        ssx3_ee::s06::f_00242570__generated
    );
    gated_zero!(
        fake_12a490,
        0x0012_a490,
        ssx3_ee::s00::f_0012a490__generated
    );
    gated_zero!(
        fake_2d9b40,
        0x002d_9b40,
        ssx3_ee::s09::f_002d9b40__generated
    );
    gated_zero!(
        fake_virt_mgr,
        0x003a_bf20,
        ssx3_ee::s13::f_003abf20__generated
    );
    gated_u64!(
        fake_virt6,
        0x003a_bf50,
        ssx3_ee::s13::f_003abf50__generated,
        CFG_VIRT6
    );

    #[allow(unused_unsafe)]
    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        unsafe {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003284B8),
                fake_hash_remove,
                prev_cell(fake_hash_remove),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1C8),
                fake_28b1c8,
                prev_cell(fake_28b1c8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B6B30),
                fake_2b6b30,
                prev_cell(fake_2b6b30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016CF18),
                fake_16cf18,
                prev_cell(fake_16cf18),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB5A8),
                fake_2bb5a8,
                prev_cell(fake_2bb5a8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278A58),
                fake_278a58,
                prev_cell(fake_278a58),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_28b180,
                prev_cell(fake_28b180),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00286D18),
                fake_286d18,
                prev_cell(fake_286d18),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_14dc80,
                prev_cell(fake_14dc80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_14dd58,
                prev_cell(fake_14dd58),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001547E0),
                fake_1547e0,
                prev_cell(fake_1547e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00210608),
                fake_210608,
                prev_cell(fake_210608),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AD198),
                fake_3ad198,
                prev_cell(fake_3ad198),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00242570),
                fake_242570,
                prev_cell(fake_242570),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A490),
                fake_12a490,
                prev_cell(fake_12a490),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D9B40),
                fake_2d9b40,
                prev_cell(fake_2d9b40),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ABF20),
                fake_virt_mgr,
                prev_cell(fake_virt_mgr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ABF50),
                fake_virt6,
                prev_cell(fake_virt6),
            );
        }
        c.bus.write32(GATE, MAGIC);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, sel: u32) -> u64 {
        match sel % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    /// A valid box (min xyz, max xyz as f32 words): the centre in each axis is negative when the
    /// sign bit of `sign_idx` is set, 10..40 units away from zero, with half-extents of 1..3.
    fn put_box(c: &mut Cpu, at: u32, sign_idx: u32, r: &mut Rng) {
        for axis in 0..3u32 {
            let magnitude = 10.0 + (r.next_u32() % 30) as f32;
            let centre = if sign_idx & (1 << axis) != 0 {
                -magnitude
            } else {
                magnitude
            };
            let half = 1.0 + (r.next_u32() % 3) as f32;
            c.bus.write32(at + 4 * axis, (centre - half).to_bits());
            c.bus
                .write32(at + 0xc + 4 * axis, (centre + half).to_bits());
        }
    }

    /// One message per thirty seeds: every message 0..22 has 24 variants covering all eight key
    /// sign combinations and all twelve node patterns (empty, child 0..7, item 0..2); the
    /// remaining seven slots are out-of-range messages (>= 0x17, non-canonical high words,
    /// 0, 16, 22). Message 8 cycles the signed list count through <= 0 and 1..4.
    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);

        let slot = seed % 30;
        let variant = seed / 30;
        let msg: u64 = if slot < 23 {
            slot as u64
        } else {
            match slot {
                23 => 23 + (variant % 7) as u64,
                24 => 0x1_0000_0001,
                25 => 0xffff_ffff_ffff_ffff,
                26 => 0x0000_0001_0000_0016,
                27 => 0,
                28 => 16,
                _ => 22,
            }
        };

        let sign_idx = variant % 8;
        let pattern = variant % 12;
        elf_image(c);
        c.bus.write32(GATE, MAGIC);
        put_words(c, JUMP_TABLE, &TABLE_WORDS);
        c.bus.write32(F + 0x80, 0);
        for i in 0..0x100u32 {
            c.bus.write32(F + 0x800 + 4 * i, 0);
        }

        // self, its vtable slot 22, the base index.
        fill(c, &mut r, SELF, 8);
        c.bus.write32(SELF + 8, VT6);
        c.bus.write32(SELF + 12, HASH);
        let base_word = if variant % 3 == 0 {
            r.next_u32()
        } else {
            0x8000_0000u32 | (r.next_u32() & 0x7fff_ffff)
        };
        c.bus.write32(SELF + 0x10, base_word);
        fill(c, &mut r, VT6, 0x100 / 4);
        let delta6: i16 = match variant % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => -8,
        };
        c.bus.write16(VT6 + 0xb0, delta6 as u16);
        c.bus.write32(VT6 + 0xb4, VIRT6);

        // hash: update counter, eight root records pointing at eight distinct nodes.
        fill(c, &mut r, HASH, 0x30);
        for k in 0..8u32 {
            let node = NODES + NODE_STRIDE * k;
            c.bus.write32(HASH + 0x14 * k + 0x10, node);
            for w in 0..11u32 {
                let value = if pattern != 0 && w == pattern - 1 {
                    0x1111_0000 | (k << 8) | w
                } else {
                    0
                };
                c.bus.write32(node + 4 * w, value);
            }
        }
        c.bus.write32(HASH + 0xa0, r.next_u32());

        // data chunk and message 8 list.
        fill(c, &mut r, DATA_ITEM, 0x180 / 4);
        let count: i32 = match variant % 8 {
            0 => 0,
            1 => -1,
            2 => i32::MIN,
            3 => 1,
            4 => 2,
            5 => 3,
            6 => 4,
            _ => 1,
        };
        let box_off = match msg {
            1 => Some(0x158),
            3 => Some(0x60),
            5 => Some(0x68),
            6 => Some(0x44),
            7 => Some(0x28),
            _ => None,
        };
        if let Some(off) = box_off {
            put_box(c, DATA_ITEM + off, sign_idx, &mut r);
        }
        c.bus.write32(DATA_ITEM + 0x20, count as u32);
        c.bus.write32(DATA_ITEM + 0x24, LIST);
        for k in 0..4u32 {
            let item = LIST + ITEM_STRIDE * k;
            fill(c, &mut r, item, 0x90 / 4);
            put_box(c, item + 0x6c, sign_idx, &mut r);
            c.bus
                .write32(item + 0x64, LIST + ITEM_STRIDE * ((k + 1) % 4));
        }

        // mission manager vtable slot 50.
        c.bus.write32(GAME_GP + 0x2a90, MISSION);
        c.bus.write32(MISSION + 0x10d8, MISSION_VT);
        let delta_m: i16 = match variant % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => -8,
        };
        c.bus.write16(MISSION_VT + 0x190, delta_m as u16);
        c.bus.write32(MISSION_VT + 0x194, VIRT_MGR);

        // message 15 script resources / waypoint table.
        if variant % 3 == 0 {
            c.bus.write32(GAME_GP + 0x16c8, 0);
        } else {
            c.bus.write32(GAME_GP + 0x16c8, WPF);
            c.bus.write32(WPF + 8, WPF_TABLE);
            hold_live::<World>(c, WPF);
            c.bus.write32(WPF_TABLE + 4, WPF_ENTRIES);
        }

        // message 18 locator table owner, message 14 world -> wrap -> handle.
        let ambient = match variant % 4 {
            0 => 0,
            1 => AMBIENT_OBJ,
            2 => 0xdead_beef,
            _ => 0x8000_0000,
        };
        c.bus.write32(GAME_GP.wrapping_sub(0x84c), ambient);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), WORLD);
        c.bus.write32(WORLD + 0x84, WORLD_WRAP);
        let world_arg = match variant % 4 {
            0 => 0,
            1 => WORLD_PTR,
            2 => 0xdead_beef,
            _ => 0x8000_0000,
        };
        c.bus.write32(WORLD_WRAP + 0xc, world_arg);

        // Fixture answers for the callees that return pointers / values.
        let virt6 = match variant % 3 {
            0 => 0u64,
            1 => 1,
            _ => 0x0000_0001_0000_0000,
        };
        c.bus.write64(CFG_VIRT6, virt6);
        c.bus
            .write64(CFG_MODULE, high_bits(&mut r, variant) | MODULE_OBJ as u64);
        c.bus
            .write64(CFG_BE, high_bits(&mut r, variant + 1) | BE_OBJ as u64);
        c.bus
            .write64(CFG_IFACE, high_bits(&mut r, variant + 2) | IFACE_OBJ as u64);
        c.bus
            .write64(CFG_AUDIO, high_bits(&mut r, variant + 3) | AUDIO as u64);
        c.bus
            .write64(CFG_OCC, high_bits(&mut r, variant + 4) | OCC_OBJ as u64);
        fill(c, &mut r, AUDIO, 0x40);
        let sound = match variant % 4 {
            0 => 0,
            1 => AUDIO + 0x100,
            2 => 0xdead_beef,
            _ => 0x8000_0000,
        };
        c.bus.write32(AUDIO + 0x4c, sound);
        c.bus.write32(MODULE_OBJ + 0x4c, sound);
        // The game modules are live; their blocks hold other words.
        c.object::<GameModule>(MODULE_OBJ);
        c.object::<GameModule>(WORLD_WRAP);
        c.bus.write32(MODULE_OBJ + 0x4c, sound ^ 0x1000);
        c.bus.write32(WORLD_WRAP + 0xc, world_arg ^ 0x2000);

        // Entry arguments: noncanonical high lanes forwarded whole where the old body does.
        let byte = [0u32, 1, 0x7f, 0x80, 0xff][variant as usize % 5];
        let param_lo = (r.next_u32() & !0xff) | byte;
        let param_full = high_bits(&mut r, variant + 5) | param_lo as u64;
        let data_full = high_bits(&mut r, variant + 6) | DATA_ITEM as u64;
        let self_full = high_bits(&mut r, variant + 7) | SELF as u64;
        c.g[A0][0] = self_full;
        c.g[A1][0] = msg;
        c.g[A2][0] = param_full;
        c.g[A3][0] = data_full;
        r
    }

    fn old_release(c: &mut Cpu) {
        // The generated body reads the blocks: the live modules are written back first.
        c.release_object(MODULE_OBJ);
        c.release_object(WORLD_WRAP);
        ssx3_ee::s13::f_003ab498__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_release(c: &mut Cpu) {
        a_cps2_chunk_resolve_release(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// The typed side takes the spatial key from the owned `spatial_key_from_aabb_value` core
    /// instead of calling `SpatialKey_FromAabb` (0x328f28): drop that internal call from the old
    /// log (the old body still runs it, so the key lent to `SpatialHash_Remove` is compared).
    fn release_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0032_8f28 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// The world view's message handler against the generated body.
    ///
    /// Branches reached (720 seeds, 24 variants per message): out-of-range `msg >= 0x17` with
    /// high words and every message 0,2,4,12,16 no-op; message 1/3/5/6/7 box refile with all
    /// eight key sign combinations (each selects a distinct root record), all eight child-word
    /// exits, all three item-word exits and the empty node path (delete + root clear); message 5
    /// and 7 kind writes; message 6 slot-22 virtual result zero, 1 and high-word-only (no-refile
    /// vs refile); message 8 signed count <= 0 and 1..4, empty and non-empty nodes, delete + root
    /// clear, next-item chain; mission slots 9/10 with zero/positive/negative/max deltas and
    /// whole-shift arguments; messages 11, 13-15, 17-22 each callee; message 15 null/non-null
    /// script resources; message 14 zero return; whole 64-bit high lanes in param/data/self and
    /// callee results.
    #[test]
    fn cps2_chunk_resolve_release_boundary() {
        fakes::boundary_mapped(
            old_release,
            new_release,
            720,
            &|c, seed| {
                let _ = prepare(c, seed);
            },
            release_map,
            &[],
        );
    }
}
