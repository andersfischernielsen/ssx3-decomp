//! `crowdrender2d` (visual effects), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-crowdrender2d-1`): the 2D crowd animation record, its update and
//! frame step, and the crowd sprite-sheet loader/releaser/owner helpers.
//!
//! The animation table (`0x0044_5d38`, `0xd8`-byte entries: frame count at `+4`, frame
//! textures at `+0x98`), the transition table (`0x0044_5e10`, 12-byte entries: next animation,
//! direction mode, kind) and the per-type base indices (`0x0044_5e20`) stay in guest RAM at
//! their real addresses; the crowd render table at `0x0044_5d3c` (count, 5-byte shape names,
//! shape pointers, texture handles) stays in guest RAM too. Calls into code that is still
//! register-level stay whole-64-bit `call_full` calls by address (same-unit calls included),
//! so the call logs match the generated bodies'.
//!
//! No floats and no kernel services. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers, incidental `v0` of void bodies (`cCrowdAnim2D_Update`,
//! `cCrowdRender2D_LoadTextures`, `cCrowdRender2D_dtor`, `cCrowdRender2D_ReleaseTextures`),
//! stale argument registers for callees that ignore them, and event back-edge delivery timing
//! (native code charges no cycles). `cCrowdAnim2D_Update` keeps the 60 Hz frame-interval
//! conversion at other tick rates (a no-op at 60 Hz).

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EAFile_LoadFileEx` (file name, flags).
const FILE_LOAD: u32 = 0x003e_18c8;
/// `SHPS_Find` (file, shape name).
const SHAPE_LOCATE: u32 = 0x003b_39b8;
/// `EA_MemAllocNamed` (size, name, flags, 0).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `cCrowdAnim2D_ctor` (this, data).
const CROWD_ANIM_CTOR: u32 = 0x002d_b9c8;
/// `cCrowdAnim2D_StepFrame` (self, frame, count, &dir).
const CROWD_ANIM_STEP_FRAME: u32 = 0x002d_ba08;
/// `cCrowdRender2D_LoadTextures` (this).
const CROWD_RENDER_LOAD_TEXTURES: u32 = 0x002d_b748;
/// `cCrowdRender2D_ReleaseTextures` (this).
const CROWD_RENDER_RELEASE_TEXTURES: u32 = 0x002d_b890;
/// `operator delete` (this).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `MEM_Free` (file).
const MEM_FREE: u32 = 0x0025_23a8;

// --- Guest data, tables and field offsets. -----------------------------------------------------

/// `D_00445D38`: `0xd8`-byte animation entries (`+4` count, `+0x98` frame textures).
const ANIMS: u32 = 0x0044_5d38;
const ANIM_STRIDE: u32 = 0xd8;
const ANIM_COUNT_OFF: u32 = 0x04;
const ANIM_TEX_OFF: u32 = 0x98;
/// `D_00445E10`: 12-byte transitions `(next anim, mode, kind)`.
const TRANSITIONS: u32 = 0x0044_5e10;
const TRANSITION_STRIDE: u32 = 12;
const TRANSITION_ANIM: u32 = 0x00;
const TRANSITION_MODE: u32 = 0x04;
const TRANSITION_KIND: u32 = 0x08;
/// `D_00445E20`: per-type base index into [`TRANSITIONS`].
const TRANSITION_BASE: u32 = 0x0044_5e20;

/// The crowd render table at `0x00445d3c` (record 0 of the loader/releaser table).
const CROWD_RENDER_TABLE: u32 = 0x0044_5d3c;
const CROWD_RENDER_COUNT: u32 = 0x00;
const CROWD_RENDER_NAMES: u32 = 0x04;
const CROWD_RENDER_SHAPES: u32 = 0x54;
const CROWD_RENDER_HANDLES: u32 = 0x94;
const CROWD_NAME_STRIDE: u32 = 5;

/// `cCrowdAnim2D` fields.
const ANIM_TYPE: u32 = 0x00;
const ANIM_INDEX: u32 = 0x04;
const ANIM_DIR: u32 = 0x08;
const ANIM_FRAME: u32 = 0x0c;
const ANIM_TEX: u32 = 0x10;
const ANIM_INTERVAL: u32 = 0x14;
const ANIM_LAST: u32 = 0x18;
const ANIM_DATA: u32 = 0x1c;

/// `cCrowdRender2D` fields.
const RENDER_FILE: u32 = 0x00;
const RENDER_WIDTH: u32 = 0x04;
const RENDER_HEIGHT: u32 = 0x08;
const RENDER_FORMAT: u32 = 0x0c;

/// GP-relative globals (`gp + offset`).
const GP_APP_MANAGER: u32 = 0x2a74;
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `cAppMan` update counter at `+0x1c`.
const APP_NOW: u32 = 0x1c;
/// Graphics manager vtable pointer and virtual slot pairs (`{ delta, fn }`).
const GRAPHICS_MAN_VT: u32 = 0x10d8;
const LOAD_TEXTURE_SLOT: u32 = 0x170;
const RELEASE_TEXTURE_SLOT: u32 = 0x190;
const SLOT_FN: u32 = 0x04;

/// Fixed data read by the constructor/creator (the sheet name/flags and alloc name/flags).
const CROWD_SHEET_NAME: u32 = 0x0048_75c0;
const CROWD_SHEET_FLAGS: u64 = 0x0500_0000;
const CROWD_ANIM_ALLOC_NAME: u32 = 0x0048_75d8;
const CROWD_ANIM_ALLOC_FLAGS: u64 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn sw(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- cCrowdAnim2D_ctor (0x2db9c8). ------------------------------------------------------------

/// `cCrowdAnim2D* cCrowdAnim2D_ctor(cCrowdAnim2D* this, cCrowdAnim2DData* data)`: initialise the
/// animation record (type 0, animation 0, direction 4, frame 0, interval 3, texture = animation
/// 0's first frame, last tick = the app manager's counter) and return the whole `this`.
pub fn c_crowd_anim2d_ctor(c: &mut Cpu, this: u64, data: u64) -> u64 {
    let me = this as u32;
    c.sw(me.wrapping_add(ANIM_DATA), data);
    sw(c, me.wrapping_add(ANIM_DIR), 4);
    sw(c, me.wrapping_add(ANIM_INDEX), 0);
    sw(c, me.wrapping_add(ANIM_FRAME), 0);
    let app = c.lw((c.g[GP][0] as u32).wrapping_add(GP_APP_MANAGER)) as u32;
    let tex = c.lw(ANIMS.wrapping_add(ANIM_TEX_OFF));
    sw(c, me.wrapping_add(ANIM_TYPE), 0);
    c.sw(me.wrapping_add(ANIM_TEX), tex);
    let now = c.lw(app.wrapping_add(APP_NOW));
    sw(c, me.wrapping_add(ANIM_INTERVAL), 3);
    c.sw(me.wrapping_add(ANIM_LAST), now);
    this
}

// --- cCrowdAnim2D_Update (0x2dbac0). ----------------------------------------------------------

enum UpdateTail {
    Step { frame: u64, count: u64 },
    Store(u64),
    Keep,
}

/// `void cCrowdAnim2D_Update(cCrowdAnim2D* self)`: once per tick, when `interval` ticks have
/// passed since `last` (against the app manager's counter), follow the transition table for the
/// sprite's type and animation and step or switch the frame, then store the frame's texture.
pub fn c_crowd_anim2d_update(c: &mut Cpu, this: u64) -> R<()> {
    let me = this as u32;
    let gp = c.g[GP][0] as u32;
    let app = c.lw(gp.wrapping_add(GP_APP_MANAGER)) as u32;
    let last = c.lw(me.wrapping_add(ANIM_LAST));
    let now = c.lw(app.wrapping_add(APP_NOW));
    let mut interval = c.lw(me.wrapping_add(ANIM_INTERVAL));
    if ssx3_game_base::tick::rate(c) != 60 && (interval as i64) >= 0 {
        interval = ssx3_game_base::tick::ticks_from_frames60(c, interval as u32) as u64;
    }
    let elapsed = sx((now as u32).wrapping_sub(last as u32));
    if (elapsed as i64) < (interval as i64) {
        return Ok(());
    }
    c.sw(me.wrapping_add(ANIM_LAST), now);

    let anim_type = c.lw(me.wrapping_add(ANIM_TYPE));
    let base = c.lw(TRANSITION_BASE.wrapping_add((anim_type as u32) << 2));
    let anim = c.lw(me.wrapping_add(ANIM_INDEX));
    let tr_addr = TRANSITIONS
        .wrapping_add((base as u32).wrapping_mul(TRANSITION_STRIDE))
        .wrapping_add((anim as u32).wrapping_mul(TRANSITION_STRIDE));
    let tr_anim = c.lw(tr_addr.wrapping_add(TRANSITION_ANIM));

    let action = if tr_anim == anim {
        let frame = c.lw(me.wrapping_add(ANIM_FRAME));
        let count = c.lw(ANIMS
            .wrapping_add((anim as u32).wrapping_mul(ANIM_STRIDE))
            .wrapping_add(ANIM_COUNT_OFF));
        UpdateTail::Step { frame, count }
    } else {
        let kind = c.lw(tr_addr.wrapping_add(TRANSITION_KIND));
        match kind as u32 {
            1 => {
                let dir = c.lw(me.wrapping_add(ANIM_DIR));
                if dir == kind {
                    sw(c, me.wrapping_add(ANIM_DIR), 0);
                }
                let anim1 = c.lw(me.wrapping_add(ANIM_INDEX));
                let frame1 = c.lw(me.wrapping_add(ANIM_FRAME));
                let count1 = c.lw(ANIMS
                    .wrapping_add((anim1 as u32).wrapping_mul(ANIM_STRIDE))
                    .wrapping_add(ANIM_COUNT_OFF));
                let last1 = sx((count1 as u32).wrapping_sub(1));
                if frame1 != last1 {
                    UpdateTail::Step {
                        frame: frame1,
                        count: count1,
                    }
                } else {
                    let new_anim = c.lw(tr_addr.wrapping_add(TRANSITION_ANIM));
                    c.sw(me.wrapping_add(ANIM_INDEX), new_anim);
                    let new_dir = c.lw(tr_addr.wrapping_add(TRANSITION_MODE));
                    c.sw(me.wrapping_add(ANIM_DIR), new_dir);
                    if new_dir != kind {
                        UpdateTail::Store(0)
                    } else {
                        let count_new = c.lw(ANIMS
                            .wrapping_add((new_anim as u32).wrapping_mul(ANIM_STRIDE))
                            .wrapping_add(ANIM_COUNT_OFF));
                        UpdateTail::Store(sx((count_new as u32).wrapping_sub(1)))
                    }
                }
            }
            2 => {
                c.sw(me.wrapping_add(ANIM_INDEX), tr_anim);
                let mode = c.lw(tr_addr.wrapping_add(TRANSITION_MODE));
                let frame2 = c.lw(me.wrapping_add(ANIM_FRAME));
                c.sw(me.wrapping_add(ANIM_DIR), mode);
                let count2 = c.lw(ANIMS
                    .wrapping_add((tr_anim as u32).wrapping_mul(ANIM_STRIDE))
                    .wrapping_add(ANIM_COUNT_OFF));
                UpdateTail::Step {
                    frame: frame2,
                    count: count2,
                }
            }
            0 => {
                let dir0 = c.lw(me.wrapping_add(ANIM_DIR));
                if dir0 == 0 {
                    sw(c, me.wrapping_add(ANIM_DIR), 1);
                }
                let frame0 = c.lw(me.wrapping_add(ANIM_FRAME));
                if frame0 != 0 {
                    let anim0 = c.lw(me.wrapping_add(ANIM_INDEX));
                    let count0 = c.lw(ANIMS
                        .wrapping_add((anim0 as u32).wrapping_mul(ANIM_STRIDE))
                        .wrapping_add(ANIM_COUNT_OFF));
                    UpdateTail::Step {
                        frame: frame0,
                        count: count0,
                    }
                } else {
                    let new_anim = c.lw(tr_addr.wrapping_add(TRANSITION_ANIM));
                    c.sw(me.wrapping_add(ANIM_INDEX), new_anim);
                    let new_mode = c.lw(tr_addr.wrapping_add(TRANSITION_MODE));
                    c.sw(me.wrapping_add(ANIM_DIR), new_mode);
                    if new_mode != 1 {
                        UpdateTail::Store(0)
                    } else {
                        let count_new = c.lw(ANIMS
                            .wrapping_add((new_anim as u32).wrapping_mul(ANIM_STRIDE))
                            .wrapping_add(ANIM_COUNT_OFF));
                        UpdateTail::Store(sx((count_new as u32).wrapping_sub(1)))
                    }
                }
            }
            _ => UpdateTail::Keep,
        }
    };

    let stored = match action {
        UpdateTail::Step { frame, count } => {
            let dir_addr = sx(me.wrapping_add(ANIM_DIR));
            let step = call_full(
                c,
                CROWD_ANIM_STEP_FRAME,
                [this, frame, count, dir_addr, 0, 0, 0, 0],
            )?;
            Some(step as u32)
        }
        UpdateTail::Store(v) => Some(v as u32),
        UpdateTail::Keep => None,
    };
    if let Some(frame) = stored {
        c.sw(me.wrapping_add(ANIM_FRAME), frame as u64);
    }
    let anim_now = c.lw(me.wrapping_add(ANIM_INDEX));
    let frame_now = c.lw(me.wrapping_add(ANIM_FRAME));
    let tex_addr = ANIMS
        .wrapping_add((anim_now as u32).wrapping_mul(ANIM_STRIDE))
        .wrapping_add(ANIM_TEX_OFF)
        .wrapping_add((frame_now as u32) << 2);
    let tex = c.lw(tex_addr);
    c.sw(me.wrapping_add(ANIM_TEX), tex);
    Ok(())
}

// --- cCrowdAnim2D_StepFrame (0x2dba08). -------------------------------------------------------

/// `int cCrowdAnim2D_StepFrame(void* self, int frame, int count, int* mode)`: the next frame of a
/// 2D crowd animation of `count` frames. Mode 0 plays forward and holds the last frame, 1
/// backward to frame 0, 2/3 ping-pong (switching `*mode` at the ends), 4 loops; single-frame
/// animations stay put in modes 2-4, unknown modes return `frame` unchanged.
pub fn crowd_anim2d_step_frame(c: &mut Cpu, frame: u64, count: u64, mode_ptr: u32) -> u64 {
    let mode = c.lw(mode_ptr);
    match mode as u32 {
        0 => {
            let next = sx((frame as u32).wrapping_add(1));
            if (next as i64) < (count as i64) {
                next
            } else {
                sx((count as u32).wrapping_sub(1))
            }
        }
        1 => {
            let next = sx((frame as u32).wrapping_sub(1));
            if -1i64 < next as i64 {
                next
            } else {
                0
            }
        }
        2 => {
            if count == 1 {
                frame
            } else {
                let next = sx((frame as u32).wrapping_add(1));
                if (next as i64) < (count as i64) {
                    next
                } else {
                    c.sw(mode_ptr, 3);
                    sx((count as u32).wrapping_sub(2))
                }
            }
        }
        3 => {
            if count == 1 {
                frame
            } else {
                let next = sx((frame as u32).wrapping_sub(1));
                if (next as i64) >= 0 {
                    next
                } else {
                    c.sw(mode_ptr, 2);
                    1
                }
            }
        }
        4 => {
            if count == 1 {
                frame
            } else {
                let next = sx((frame as u32).wrapping_add(1));
                if (next as i64) < (count as i64) {
                    next
                } else {
                    0
                }
            }
        }
        _ => frame,
    }
}

// --- cCrowdRender2D_LoadTextures (0x2db748). --------------------------------------------------

/// `void cCrowdRender2D::LoadTextures(cCrowdRender2D* this)`: load the crowd sprite sheet
/// (`CROWD_SHEET_NAME`, flags `0x5000000`) into `this+0`, then for the one record of the table
/// at [`CROWD_RENDER_TABLE`] find each 5-byte-stride shape name with [`SHAPE_LOCATE`], store the
/// shape pointer and register it with the graphics manager's virtual slot `+0x170` (handle
/// stored in the table). Finally copy the first shape's `short +4`, `short +6` and `byte +0`
/// into `this+4`, `+8`, `+0xc`.
pub fn ccrowd_render2d_load_textures(c: &mut Cpu, this: u32) -> R<()> {
    let file = call_full(
        c,
        FILE_LOAD,
        [CROWD_SHEET_NAME as u64, CROWD_SHEET_FLAGS, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(RENDER_FILE), file);

    let count = c.lw(CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_COUNT));
    if (count as i64) > 0 {
        let gp = c.g[GP][0] as u32;
        let mut name = CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_NAMES);
        let mut shape_slot = CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_SHAPES);
        let mut handle_slot = CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_HANDLES);
        let mut j: u64 = 0;
        loop {
            j = sx((j as u32).wrapping_add(1));
            let file_ptr = c.lw(this.wrapping_add(RENDER_FILE));
            let shape = call_full(c, SHAPE_LOCATE, [file_ptr, sx(name), 0, 0, 0, 0, 0, 0])?;
            let manager = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN));
            c.sw(shape_slot, shape);
            let vt = c.lw((manager as u32).wrapping_add(GRAPHICS_MAN_VT));
            let delta = c.lh((vt as u32).wrapping_add(LOAD_TEXTURE_SLOT));
            let func = c.lw((vt as u32).wrapping_add(LOAD_TEXTURE_SLOT + SLOT_FN)) as u32;
            let a0 = sx((manager as u32).wrapping_add(delta as u32));
            let handle = call_full(c, func, [a0, shape, sx(name), 0, 0, u64::MAX, manager, 0])?;
            c.sw(handle_slot, handle);
            let count_now = c.lw(CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_COUNT));
            let more = (j as i64) < (count_now as i64);
            shape_slot = shape_slot.wrapping_add(4);
            handle_slot = handle_slot.wrapping_add(4);
            name = name.wrapping_add(CROWD_NAME_STRIDE);
            if !more {
                break;
            }
        }
    }

    let shape0 = c.lw(CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_SHAPES));
    let shape = shape0 as u32;
    let width = c.lh(shape.wrapping_add(4));
    c.sw(this.wrapping_add(RENDER_WIDTH), width);
    let height = c.lh(shape.wrapping_add(6));
    c.sw(this.wrapping_add(RENDER_HEIGHT), height);
    let format = c.lbu(shape);
    c.sw(this.wrapping_add(RENDER_FORMAT), format);
    Ok(())
}

// --- cCrowdAnim2D_Create (0x2db980). ----------------------------------------------------------

/// `cCrowdAnim2D* cCrowdAnim2D_Create(void* data)`: allocate `0x20` bytes with
/// `EA_MemAllocNamed(0x20, "cCrowdAnim2D", 0x20000000, 0)` and run `cCrowdAnim2D_ctor` on it;
/// returns the constructor's whole result.
pub fn ccrowd_anim2d_create(c: &mut Cpu, data: u64) -> R<u64> {
    let alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            0x20,
            CROWD_ANIM_ALLOC_NAME as u64,
            CROWD_ANIM_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, CROWD_ANIM_CTOR, [alloc, data, 0, 0, 0, 0, 0, 0])
}

// --- cCrowdRender2D_ctor (0x2db6d8). ----------------------------------------------------------

/// `cCrowdRender2D* cCrowdRender2D_ctor(cCrowdRender2D* this)`: run `LoadTextures(this)` and
/// return `this`.
pub fn crowd_render_2d_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let _ = call_full(c, CROWD_RENDER_LOAD_TEXTURES, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- cCrowdRender2D_dtor (0x2db700). ----------------------------------------------------------

/// `void cCrowdRender2D::~cCrowdRender2D(cCrowdRender2D* this, int flags)`: release the
/// textures, then, when bit 0 of `flags` is set, free `this` with `operator delete`.
pub fn ccrowd_render2d_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let _ = call_full(
        c,
        CROWD_RENDER_RELEASE_TEXTURES,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if flags & 1 != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cCrowdRender2D_ReleaseTextures (0x2db890). -----------------------------------------------

/// `void cCrowdRender2D::ReleaseTextures(cCrowdRender2D* this)`: for the one record of
/// [`CROWD_RENDER_TABLE`], call the graphics manager's virtual release slot `+0x190` with each
/// handle pointer in the list at `+0x94` (re-reading the manager and count after each call),
/// then free the file pointer at `this+0` with `MEM_Free`.
pub fn ccrowd_render2d_release_textures(c: &mut Cpu, this: u32) -> R<()> {
    let count = c.lw(CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_COUNT));
    if (count as i64) > 0 {
        let gp = c.g[GP][0] as u32;
        let mut manager = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN));
        let mut handle_slot = CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_HANDLES);
        let mut j: u64 = 0;
        loop {
            j = sx((j as u32).wrapping_add(1));
            let handle = c.lw(handle_slot);
            let vt = c.lw((manager as u32).wrapping_add(GRAPHICS_MAN_VT));
            handle_slot = handle_slot.wrapping_add(4);
            let delta = c.lh((vt as u32).wrapping_add(RELEASE_TEXTURE_SLOT));
            let func = c.lw((vt as u32).wrapping_add(RELEASE_TEXTURE_SLOT + SLOT_FN)) as u32;
            let a0 = sx((manager as u32).wrapping_add(delta as u32));
            let _ = call_full(c, func, [a0, handle, 0, 0, 0, 0, 0, 0])?;
            let count_now = c.lw(CROWD_RENDER_TABLE.wrapping_add(CROWD_RENDER_COUNT));
            let more = (j as i64) < (count_now as i64);
            manager = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN));
            if !more {
                break;
            }
        }
    }
    let file = c.lw(this.wrapping_add(RENDER_FILE));
    let _ = call_full(c, MEM_FREE, [file, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_crowd_anim2d_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let data = arg64(c, 1);
    let r = c_crowd_anim2d_ctor(c, this, data);
    done_u64(c, ra, Ok(r));
}

fn a_c_crowd_anim2d_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = c_crowd_anim2d_update(c, this);
    done_void(c, ra, r);
}

fn a_crowd_anim2d_step_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let frame = arg64(c, 1);
    let count = arg64(c, 2);
    let mode = arg(c, 3);
    let r = crowd_anim2d_step_frame(c, frame, count, mode);
    done_u64(c, ra, Ok(r));
}

fn a_ccrowd_render2d_load_textures(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = ccrowd_render2d_load_textures(c, this);
    done_void(c, ra, r);
}

fn a_ccrowd_anim2d_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let data = arg64(c, 0);
    let r = ccrowd_anim2d_create(c, data);
    done_u64(c, ra, r);
}

fn a_crowd_render_2d_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = crowd_render_2d_ctor(c, this);
    done_u64(c, ra, r);
}

fn a_ccrowd_render2d_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = ccrowd_render2d_dtor(c, this, flags);
    done_void(c, ra, r);
}

fn a_ccrowd_render2d_release_textures(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = ccrowd_render2d_release_textures(c, this);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_b9c8, a_c_crowd_anim2d_ctor, "cCrowdAnim2D_ctor"),
    (0x002d_bac0, a_c_crowd_anim2d_update, "cCrowdAnim2D_Update"),
    (
        0x002d_ba08,
        a_crowd_anim2d_step_frame,
        "cCrowdAnim2D_StepFrame",
    ),
    (
        0x002d_b748,
        a_ccrowd_render2d_load_textures,
        "cCrowdRender2D_LoadTextures",
    ),
    (0x002d_b980, a_ccrowd_anim2d_create, "cCrowdAnim2D_Create"),
    (0x002d_b6d8, a_crowd_render_2d_ctor, "cCrowdRender2D_ctor"),
    (0x002d_b700, a_ccrowd_render2d_dtor, "cCrowdRender2D_dtor"),
    (
        0x002d_b890,
        a_ccrowd_render2d_release_textures,
        "cCrowdRender2D_ReleaseTextures",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `crowdrender2d`).
    const GATE: u32 = DATA + 0x3ea0;
    const MAGIC: u32 = 0x5e27_0022;

    // This module's private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_RET_FILE: u32 = CFG + 0x00;
    const CFG_RET_SHAPE: u32 = CFG + 0x08;
    const CFG_RET_ALLOC: u32 = CFG + 0x10;
    const CFG_RET_CTOR: u32 = CFG + 0x18;
    const CFG_RET_STEP: u32 = CFG + 0x20;
    const CFG_RET_LOADTEX: u32 = CFG + 0x28;
    const CFG_RET_RELTEX: u32 = CFG + 0x30;
    const CFG_RET_DELETE: u32 = CFG + 0x38;
    const CFG_RET_UNLOAD: u32 = CFG + 0x40;
    const CFG_N_FILE: u32 = CFG + 0x50;
    const CFG_N_SHAPE: u32 = CFG + 0x54;
    const CFG_N_ALLOC: u32 = CFG + 0x58;
    const CFG_N_CTOR: u32 = CFG + 0x5c;
    const CFG_N_STEP: u32 = CFG + 0x60;
    const CFG_N_LOADTEX: u32 = CFG + 0x64;
    const CFG_N_RELTEX: u32 = CFG + 0x68;
    const CFG_N_DELETE: u32 = CFG + 0x6c;
    const CFG_N_UNLOAD: u32 = CFG + 0x70;
    const CFG_U_FILE: u32 = CFG + 0x80;
    const CFG_U_SHAPE: u32 = CFG + 0x84;
    const CFG_U_ALLOC: u32 = CFG + 0x88;
    const CFG_U_CTOR: u32 = CFG + 0x8c;
    const CFG_U_STEP: u32 = CFG + 0x90;
    const CFG_U_LOADTEX: u32 = CFG + 0x94;
    const CFG_U_RELTEX: u32 = CFG + 0x98;
    const CFG_U_DELETE: u32 = CFG + 0x9c;
    const CFG_U_UNLOAD: u32 = CFG + 0xa0;
    const CFG_MUT_ADDR: u32 = CFG + 0xc0;
    const CFG_MUT_VAL: u32 = CFG + 0xc4;
    const CROWD: u32 = BASE + 0x1000;
    const SHAPE: u32 = BASE + 0x2000;
    const FILE: u32 = BASE + 0x3000;
    const MANAGER: u32 = BASE + 0x4000;
    const VT: u32 = BASE + 0x5000;
    const MANAGER2: u32 = BASE + 0x6000;
    const VT2: u32 = BASE + 0x7000;
    const SPRITE: u32 = BASE + 0x8000;
    const APP: u32 = BASE + 0x9000;
    const MODE: u32 = BASE + 0xa000;

    fn reset(c: &mut Cpu) {
        c.bus.write64(RESULT, 0);
        for i in 0..(0x100u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_file_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_file_load),
                ssx3_ee::s14::f_003e18c8__generated,
            );
        }
        let n = c.bus.read32(CFG_N_FILE).wrapping_add(1);
        c.bus.write32(CFG_N_FILE, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_FILE);
        if c.bus.read32(CFG_U_FILE) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_shape_locate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_shape_locate),
                ssx3_ee::s13::f_003b39b8__generated,
            );
        }
        let n = c.bus.read32(CFG_N_SHAPE).wrapping_add(1);
        c.bus.write32(CFG_N_SHAPE, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_SHAPE);
        if c.bus.read32(CFG_U_SHAPE) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_mem_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let n = c.bus.read32(CFG_N_ALLOC).wrapping_add(1);
        c.bus.write32(CFG_N_ALLOC, n);
        let addr = c.bus.read32(CFG_MUT_ADDR);
        if addr != 0 {
            let val = c.bus.read32(CFG_MUT_VAL);
            c.bus.write32(addr, val);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET_ALLOC);
        if c.bus.read32(CFG_U_ALLOC) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_anim_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_ctor),
                ssx3_ee::s09::f_002db9c8__generated,
            );
        }
        let n = c.bus.read32(CFG_N_CTOR).wrapping_add(1);
        c.bus.write32(CFG_N_CTOR, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_CTOR);
        if c.bus.read32(CFG_U_CTOR) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_step_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_step_frame),
                ssx3_ee::s09::f_002dba08__generated,
            );
        }
        let n = c.bus.read32(CFG_N_STEP).wrapping_add(1);
        c.bus.write32(CFG_N_STEP, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_STEP);
        if c.bus.read32(CFG_U_STEP) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_load_textures(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_textures),
                ssx3_ee::s09::f_002db748__generated,
            );
        }
        let n = c.bus.read32(CFG_N_LOADTEX).wrapping_add(1);
        c.bus.write32(CFG_N_LOADTEX, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_LOADTEX);
        if c.bus.read32(CFG_U_LOADTEX) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_release_textures(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_release_textures),
                ssx3_ee::s09::f_002db890__generated,
            );
        }
        let n = c.bus.read32(CFG_N_RELTEX).wrapping_add(1);
        c.bus.write32(CFG_N_RELTEX, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_RELTEX);
        if c.bus.read32(CFG_U_RELTEX) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let n = c.bus.read32(CFG_N_DELETE).wrapping_add(1);
        c.bus.write32(CFG_N_DELETE, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_DELETE);
        if c.bus.read32(CFG_U_DELETE) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_002523a8__generated,
            );
        }
        let n = c.bus.read32(CFG_N_UNLOAD).wrapping_add(1);
        c.bus.write32(CFG_N_UNLOAD, n);
        c.g[V0][0] = c.bus.read64(CFG_RET_UNLOAD);
        if c.bus.read32(CFG_U_UNLOAD) == n {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E18C8),
                fake_file_load,
                prev_cell(fake_file_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B39B8),
                fake_shape_locate,
                prev_cell(fake_shape_locate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc_named,
                prev_cell(fake_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB9C8),
                fake_anim_ctor,
                prev_cell(fake_anim_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DBA08),
                fake_step_frame,
                prev_cell(fake_step_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB748),
                fake_load_textures,
                prev_cell(fake_load_textures),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB890),
                fake_release_textures,
                prev_cell(fake_release_textures),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
        });
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    /// Seed the animation table entries 0, 8 and 9 (1..5 frames, 16 texture slots each),
    /// the per-type transition bases (types 0..2, base 20 + 4*type) and random transition
    /// entries for those animation ids.
    fn seed_anim_tables(c: &mut Cpu, r: &mut Rng, kind: Option<u32>) {
        const IDS: [u32; 3] = [0, 8, 9];
        for &a in &IDS {
            let e = ANIMS + ANIM_STRIDE * a;
            c.bus
                .write32(e.wrapping_add(ANIM_COUNT_OFF), 1 + r.next_u32() % 5);
            for f in 0..16u32 {
                c.bus.write32(
                    e.wrapping_add(ANIM_TEX_OFF + 4 * f),
                    0x7e00_0000 | (a << 8) | f,
                );
            }
        }
        for t in 0..3u32 {
            let base = 20 + 4 * t;
            c.bus.write32(TRANSITION_BASE + 4 * t, base);
            for &a in &IDS {
                let e = TRANSITIONS + TRANSITION_STRIDE * (base + a);
                c.bus.write32(e, IDS[(r.next_u32() % 3) as usize]);
                c.bus.write32(e + TRANSITION_MODE, r.next_u32() % 2);
                c.bus
                    .write32(e + TRANSITION_KIND, kind.unwrap_or(r.next_u32() % 4));
            }
        }
    }

    // --- cCrowdAnim2D_ctor. -------------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; aliasing of
    // the app-manager pointer with `this` (reads the data just stored at +0x1c), whole `this`
    // returned with noncanonical high bits, full 64-bit data stored low word.

    pair_u64!(
        old_anim_ctor,
        new_anim_ctor,
        ssx3_ee::s09::f_002db9c8__generated,
        a_c_crowd_anim2d_ctor
    );

    #[test]
    fn c_crowd_anim2d_ctor_boundary() {
        fakes::boundary_mapped(
            old_anim_ctor,
            new_anim_ctor,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b9c8, 0);
                c.pc = 0x002d_b9c8;
                reset(c);
                fill(c, &mut r, CROWD, 0x100 / 4);
                let this = CROWD + 0x40 * (seed % 4);
                let app = if seed % 3 == 0 { this } else { APP };
                c.bus.write32(GAME_GP.wrapping_add(GP_APP_MANAGER), app);
                c.bus.write32(app.wrapping_add(APP_NOW), r.next_u32());
                c.bus
                    .write32(ANIMS.wrapping_add(ANIM_TEX_OFF), r.next_u32());
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | this as u64;
                let data_hi = if seed % 4 == 0 {
                    0x8000_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A1][0] = data_hi | (FILE + 4 * (seed % 8)) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cCrowdAnim2D_Update. -----------------------------------------------------------------
    // Gated StepFrame fake answers a bounded frame from CFG so the texture lookup stays in the
    // seeded table; the 20 scenarios reach every branch: not due (normal and negative elapsed),
    // due with negative interval, no transition (frame / count reads and StepFrame), kind 0
    // (dir 0/nonzero, frame 0 mode 0/1/2, frame nonzero), kind 1 (dir 1/0, frame == last with
    // new mode 1/0, frame != last), kind 2 (modes 0/1), other kinds 3 and -1, whole 64-bit
    // `this` forwarding, and unwinds of StepFrame. The rate-conversion branch is typed-only
    // below (boundary runs at 60 Hz).

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s09::f_002dbac0__generated,
        a_c_crowd_anim2d_update
    );

    #[test]
    fn c_crowd_anim2d_update_boundary() {
        fakes::boundary(old_update, new_update, 240, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_bac0, 0);
            c.pc = 0x002d_bac0;
            reset(c);
            arm();
            c.bus.write32(GATE, MAGIC);
            seed_anim_tables(c, &mut r, None);
            c.bus.write32(GAME_GP.wrapping_add(GP_APP_MANAGER), APP);
            c.bus.write32(APP + 0x10, 0);
            let ids = [0u32, 8, 9];
            let scenario = seed % 20;
            let type_idx = (seed / 20) % 3;
            let anim = ids[((seed / 60 + scenario) % 3) as usize];
            let other = ids[(ids.iter().position(|&a| a == anim).unwrap() + 1) % 3];
            let old_count = c.bus.read32(ANIMS + ANIM_STRIDE * anim + ANIM_COUNT_OFF);
            let base = 20 + 4 * type_idx;
            let tr = TRANSITIONS + TRANSITION_STRIDE * (base + anim);
            let mut tr_anim = anim;
            let mut tr_mode = 0u32;
            let mut tr_kind = 3u32;
            let mut dir = 1u32;
            let mut frame = 1u32;
            let mut interval = 3u32;
            let mut since = 3u32;
            let mut unwind = false;
            match scenario {
                0 => {
                    since = 2;
                    interval = 3;
                    tr_kind = 3;
                }
                1 => {
                    since = 0xffff_ffff;
                    interval = 3;
                    tr_kind = 3;
                }
                2 => {
                    tr_anim = anim;
                    since = 1;
                    interval = 0xffff_fffe;
                    frame = old_count.wrapping_sub(1);
                    dir = r.next_u32() % 4;
                }
                3 => {
                    tr_anim = anim;
                    frame = old_count.wrapping_sub(1);
                    dir = r.next_u32() % 4;
                    unwind = seed % 2 == 0;
                }
                4 => {
                    tr_anim = anim;
                    since = 10;
                    frame = 0;
                    dir = 2;
                }
                5 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 0;
                    frame = 0;
                }
                6 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 0;
                    frame = 0;
                }
                7 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 2;
                    frame = 0;
                }
                8 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 2;
                    dir = 1;
                    frame = 0;
                }
                9 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 0;
                    frame = 1;
                    unwind = true;
                }
                10 => {
                    tr_kind = 0;
                    tr_anim = other;
                    tr_mode = 2;
                    dir = 3;
                    frame = 1;
                }
                11 => {
                    tr_kind = 1;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 1;
                    frame = old_count.wrapping_sub(1);
                }
                12 => {
                    tr_kind = 1;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 1;
                    frame = old_count.wrapping_sub(1);
                }
                13 => {
                    tr_kind = 1;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 0;
                    frame = old_count.wrapping_sub(1);
                }
                14 => {
                    tr_kind = 1;
                    tr_anim = other;
                    tr_mode = r.next_u32() % 2;
                    dir = 0;
                    frame = if old_count > 1 { old_count - 2 } else { 1 };
                }
                15 => {
                    tr_kind = 1;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 1;
                    frame = if old_count > 1 { old_count - 2 } else { 1 };
                }
                16 => {
                    tr_kind = 2;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 1;
                    frame = 0;
                    unwind = seed % 2 == 0;
                }
                17 => {
                    tr_kind = 2;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 0;
                    frame = 1;
                }
                18 => {
                    tr_kind = 3;
                    tr_anim = other;
                    tr_mode = 0;
                    dir = 0;
                    frame = 0;
                }
                _ => {
                    tr_kind = 0xffff_ffff;
                    tr_anim = other;
                    tr_mode = 1;
                    dir = 1;
                    frame = 0;
                }
            }
            c.bus.write32(tr, tr_anim);
            c.bus.write32(tr + TRANSITION_MODE, tr_mode);
            c.bus.write32(tr + TRANSITION_KIND, tr_kind);
            let me = SPRITE + 0x40 * (seed % 4);
            fill(c, &mut r, me, 0x20 / 4);
            c.bus.write32(me + ANIM_TYPE, type_idx);
            c.bus.write32(me + ANIM_INDEX, anim);
            c.bus.write32(me + ANIM_DIR, dir);
            c.bus.write32(me + ANIM_FRAME, frame);
            c.bus.write32(me + ANIM_TEX, r.next_u32());
            c.bus.write32(me + ANIM_INTERVAL, interval);
            let now = 0x1000u32.wrapping_add(seed.wrapping_mul(17));
            c.bus.write32(me + ANIM_LAST, now.wrapping_sub(since));
            c.bus.write32(APP + APP_NOW, now);
            c.bus.write32(me + ANIM_DATA, r.next_u32());
            let step_low = r.next_u32() % 6;
            let step_hi = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.bus.write64(CFG_RET_STEP, step_hi | step_low as u64);
            if unwind {
                c.bus.write32(CFG_U_STEP, 1);
            }
            let hi = if seed % 3 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | me as u64;
        });
    }

    /// The sprite steps once per 3 frames at 60 Hz at any rate: 20 steps in one second of ticks
    /// (60, 120 or 240 updates); the boundary oracle runs at 60 Hz only.
    #[test]
    fn c_crowd_anim2d_update_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            let mut r = Rng(0x002d_bac1);
            crate::difftest::scramble(c, &mut r);
            c.g[GP][0] = GAME_GP as u64;
            ssx3_game_base::tick::set_for_test(c, hz);
            let app = c.bus.read32(GAME_GP + GP_APP_MANAGER);
            seed_anim_tables(c, &mut r, Some(3));
            // Force the sprite's transition entry to another animation with kind 3 (no step).
            let base = 20;
            let e = TRANSITIONS + TRANSITION_STRIDE * (base + 8);
            c.bus.write32(e, 9);
            c.bus.write32(e + TRANSITION_MODE, 0);
            c.bus.write32(e + TRANSITION_KIND, 3);
            let me = SPRITE;
            c.bus.write32(me + ANIM_TYPE, 0);
            c.bus.write32(me + ANIM_INDEX, 8);
            c.bus.write32(me + ANIM_DIR, 0);
            c.bus.write32(me + ANIM_FRAME, 0);
            c.bus.write32(me + ANIM_TEX, 0);
            c.bus.write32(me + ANIM_INTERVAL, 3);
            c.bus.write32(me + ANIM_LAST, 0);
            let mut steps = 0;
            for now in 1..=hz {
                c.bus.write32(app + APP_NOW, now);
                let last = c.bus.read32(me + ANIM_LAST);
                c_crowd_anim2d_update(c, me as u64).unwrap();
                if c.bus.read32(me + ANIM_LAST) != last {
                    steps += 1;
                }
            }
            assert_eq!(steps, 20, "{hz} Hz");
        }
    }

    // --- cCrowdAnim2D_StepFrame. --------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges; the real jump table comes from
    // the game image on the old side). Branches: modes 0..4 and out of range (5, -1, high bit,
    // random); single-frame counts (count == 1 whole 64-bit) and longer counts including
    // noncanonical high words; frames 0, count-1, count, -1 and random; forward hold, backward
    // clamp, ping-pong turn-around stores of both modes, loop wrap, and whole-frame return for
    // out-of-range modes.

    pair_u64!(
        old_step_frame,
        new_step_frame,
        ssx3_ee::s09::f_002dba08__generated,
        a_crowd_anim2d_step_frame
    );

    #[test]
    fn c_crowd_anim2d_step_frame_boundary() {
        fakes::boundary_mapped(
            old_step_frame,
            new_step_frame,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_ba08, 0);
                elf_image(c);
                c.pc = 0x002d_ba08;
                reset(c);
                let mode = match seed % 13 {
                    0..=4 => seed % 13,
                    5 => 5,
                    6 => 0xffff_ffff,
                    7 => 0x8000_0000,
                    8 => 0x0000_0005,
                    9 => 0x0000_0004,
                    _ => r.next_u32(),
                };
                c.bus.write32(MODE, mode);
                let count = match (seed / 3) % 8 {
                    0 => 1u64,
                    1 => 2,
                    2 => 3,
                    3 => 0,
                    4 => 0xffff_ffff,
                    5 => 0x0000_0001_0000_0005,
                    6 => 0x8000_0000_0000_0002,
                    _ => r.next_u32() as u64,
                };
                let low = match (seed / 7) % 6 {
                    0 => 0u32,
                    1 => count.wrapping_sub(1) as u32,
                    2 => count as u32,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32() % 16,
                };
                let hi = if seed % 5 == 0 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A1][0] = hi | low as u64;
                c.g[A2][0] = count;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | MODE as u64;
                c.g[A0][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cCrowdRender2D_LoadTextures. ---------------------------------------------------------
    // Gated FILE_load/SHAPE_locate fakes and a miss-hook virtual `+0x170` target. Branches:
    // empty/negative counts (skip the record loop), counts 1..4 (shape/name/handle loops),
    // zero/positive/negative/0x7fff/i16::MIN slot deltas, whole 64-bit SHAPE_locate return
    // forwarded to the virtual call, shape size/format fields (negative shorts, max, zero),
    // whole `this`, and unwinds of FILE_load and the second SHAPE_locate call.

    pair_void!(
        old_load_textures,
        new_load_textures,
        ssx3_ee::s09::f_002db748__generated,
        a_ccrowd_render2d_load_textures
    );

    #[test]
    fn ccrowd_render2d_load_textures_boundary() {
        fakes::boundary(old_load_textures, new_load_textures, 160, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b748, 0);
            c.pc = 0x002d_b748;
            reset(c);
            arm();
            c.bus.write32(GATE, MAGIC);
            let count = [0u32, 1, 2, 3, 4, 0xffff_ffff][(seed % 6) as usize];
            c.bus
                .write32(CROWD_RENDER_TABLE + CROWD_RENDER_COUNT, count);
            for i in 0..8u32 {
                c.bus.write32(
                    CROWD_RENDER_TABLE + CROWD_RENDER_NAMES + 4 * i,
                    r.next_u32(),
                );
            }
            c.bus.write8(SHAPE, r.next_u32() as u8);
            let widths = [0u16, 1, 0x7fff, 0x8000, 0xffff, r.next_u32() as u16];
            let heights = [0u16, 0xffff, 0x8000, 0x7fff, 1, r.next_u32() as u16];
            c.bus.write16(SHAPE + 4, widths[(seed % 6) as usize]);
            c.bus.write16(SHAPE + 6, heights[((seed / 6) % 6) as usize]);
            c.bus
                .write32(CROWD_RENDER_TABLE + CROWD_RENDER_SHAPES, SHAPE);
            c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, MANAGER);
            c.bus.write32(MANAGER + GRAPHICS_MAN_VT, VT);
            let delta = [0i16, 4, -4, 0x7ffc, i16::MIN, r.next_u32() as i16][(seed % 6) as usize];
            c.bus.write16(VT + LOAD_TEXTURE_SLOT, delta as u16);
            c.bus.write32(VT + LOAD_TEXTURE_SLOT + SLOT_FN, fakes::FAKE);
            c.bus
                .write64(CFG_RET_FILE, ((r.next_u32() as u64) << 32) | FILE as u64);
            c.bus
                .write64(CFG_RET_SHAPE, ((r.next_u32() as u64) << 32) | SHAPE as u64);
            match seed % 16 {
                14 => {
                    c.bus.write32(CFG_U_FILE, 1);
                }
                15 => {
                    if count > 0 {
                        c.bus.write32(CFG_U_SHAPE, 2);
                    }
                }
                _ => {}
            }
            fill(c, &mut r, CROWD, 0x20 / 4);
            let hi = if seed % 3 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | CROWD as u64;
        });
    }

    // --- cCrowdAnim2D_Create. -----------------------------------------------------------------
    // Gated allocation and constructor fakes. Branches: allocation answers zero, small high
    // word, noncanonical high word, random; constructor answers zero, high-bit value, random;
    // unwinds of both calls; whole 64-bit data passed through to the constructor and whole 64-bit
    // constructor result returned.

    pair_u64!(
        old_create,
        new_create,
        ssx3_ee::s09::f_002db980__generated,
        a_ccrowd_anim2d_create
    );

    #[test]
    fn ccrowd_anim2d_create_boundary() {
        fakes::boundary(old_create, new_create, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b980, 0);
            c.pc = 0x002d_b980;
            reset(c);
            arm();
            c.bus.write32(GATE, MAGIC);
            let alloc = match seed % 4 {
                0 => 0u64,
                1 => 0x0000_0001_0000_1000,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_RET_ALLOC, alloc);
            let ctor_ret = match seed % 3 {
                0 => 0u64,
                1 => 0x8000_0000_0000_0001,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_RET_CTOR, ctor_ret);
            match seed % 12 {
                10 => {
                    c.bus.write32(CFG_U_ALLOC, 1);
                }
                11 => {
                    c.bus.write32(CFG_U_CTOR, 1);
                }
                _ => {}
            }
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | (FILE + 4 * (seed % 8)) as u64;
        });
    }

    // --- cCrowdRender2D_ctor. -----------------------------------------------------------------
    // Gated LoadTextures fake. Branches: normal return and unwind; whole 64-bit `this` forwarded
    // to LoadTextures and returned by the constructor.

    pair_u64!(
        old_render_ctor,
        new_render_ctor,
        ssx3_ee::s09::f_002db6d8__generated,
        a_crowd_render_2d_ctor
    );

    #[test]
    fn crowd_render_2d_ctor_boundary() {
        fakes::boundary(old_render_ctor, new_render_ctor, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b6d8, 0);
            c.pc = 0x002d_b6d8;
            reset(c);
            arm();
            c.bus.write32(GATE, MAGIC);
            c.bus.write64(CFG_RET_LOADTEX, full64(&mut r));
            if seed % 8 == 7 {
                c.bus.write32(CFG_U_LOADTEX, 1);
            }
            let hi = if seed % 3 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | (CROWD + 0x20 * (seed % 4)) as u64;
        });
    }

    // --- cCrowdRender2D_dtor. -----------------------------------------------------------------
    // Gated ReleaseTextures and operator-delete fakes. Branches: whole bit-0 flag check (0, 1,
    // 2, 3, high-bit-only, 1<<32, 1<<32|1, random), delete/no delete path, whole `this` passed to
    // both callees, and unwinds of ReleaseTextures and delete.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s09::f_002db700__generated,
        a_ccrowd_render2d_dtor
    );

    #[test]
    fn ccrowd_render2d_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 128, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b700, 0);
            c.pc = 0x002d_b700;
            reset(c);
            arm();
            c.bus.write32(GATE, MAGIC);
            fill(c, &mut r, CROWD, 0x20 / 4);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x8000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 0x0000_0001_0000_0001,
                _ => full64(&mut r),
            };
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | CROWD as u64;
            c.g[A1][0] = flags;
            c.bus.write64(CFG_RET_RELTEX, full64(&mut r));
            c.bus.write64(CFG_RET_DELETE, full64(&mut r));
            if seed % 12 == 10 {
                c.bus.write32(CFG_U_RELTEX, 1);
            }
            if seed % 12 == 11 && (flags & 1 != 0) {
                c.bus.write32(CFG_U_DELETE, 1);
            }
            if seed % 16 == 9 && (flags & 1 != 0) {
                c.bus.write32(CFG_U_DELETE, 1);
            }
        });
    }

    // --- cCrowdRender2D_ReleaseTextures. ------------------------------------------------------
    // Gated MEM_Free fake and a gated virtual `+0x190` target that can repoint the graphics
    // manager in GP RAM. Branches: count 0/negative (skip loop) and 1..4 (loop); handle values
    // positive, sign-extended negative, zero, random; slot deltas; manager re-read between calls
    // (second manager/vtable with another delta); whole file pointer passed to MEM_Free; unwinds
    // of the virtual call (first/second) and MEM_Free.

    pair_void!(
        old_release_textures,
        new_release_textures,
        ssx3_ee::s09::f_002db890__generated,
        a_ccrowd_render2d_release_textures
    );

    #[test]
    fn ccrowd_render2d_release_textures_boundary() {
        fakes::boundary(
            old_release_textures,
            new_release_textures,
            192,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_b890, 0);
                c.pc = 0x002d_b890;
                reset(c);
                arm();
                c.bus.write32(GATE, MAGIC);
                let count = [0u32, 1, 2, 3, 4, 0xffff_ffff][(seed % 6) as usize];
                c.bus
                    .write32(CROWD_RENDER_TABLE + CROWD_RENDER_COUNT, count);
                for i in 0..4u32 {
                    let handle = match (seed / 6 + i as u32) % 4 {
                        0 => FILE + 0x10 * i,
                        1 => 0x8000_0000u32 | (FILE + 4 * i),
                        2 => 0,
                        _ => r.next_u32(),
                    };
                    c.bus
                        .write32(CROWD_RENDER_TABLE + CROWD_RENDER_HANDLES + 4 * i, handle);
                }
                c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, MANAGER);
                c.bus.write32(MANAGER + GRAPHICS_MAN_VT, VT);
                let delta1 =
                    [0i16, 4, -4, 0x7ffc, i16::MIN, r.next_u32() as i16][(seed % 6) as usize];
                c.bus.write16(VT + RELEASE_TEXTURE_SLOT, delta1 as u16);
                c.bus
                    .write32(VT + RELEASE_TEXTURE_SLOT + SLOT_FN, MEM_ALLOC_NAMED);
                c.bus.write32(MANAGER2 + GRAPHICS_MAN_VT, VT2);
                let delta2 = delta1.wrapping_add(0x20);
                c.bus.write16(VT2 + RELEASE_TEXTURE_SLOT, delta2 as u16);
                c.bus
                    .write32(VT2 + RELEASE_TEXTURE_SLOT + SLOT_FN, MEM_ALLOC_NAMED);
                if seed % 7 == 3 && count > 1 {
                    c.bus.write32(CFG_MUT_ADDR, GAME_GP + GP_GRAPHICS_MAN);
                    c.bus.write32(CFG_MUT_VAL, MANAGER2);
                }
                c.bus.write64(CFG_RET_ALLOC, full64(&mut r));
                c.bus.write64(CFG_RET_UNLOAD, full64(&mut r));
                match seed % 16 {
                    13 => {
                        c.bus.write32(CFG_U_UNLOAD, 1);
                    }
                    14 => {
                        if count > 0 {
                            c.bus.write32(CFG_U_ALLOC, 2);
                        }
                    }
                    15 => {
                        if count > 0 {
                            c.bus.write32(CFG_U_ALLOC, 1);
                        }
                    }
                    _ => {}
                }
                fill(c, &mut r, CROWD, 0x20 / 4);
                let file_word = match seed % 4 {
                    0 => 0x8000_0000u32 | 0x1234,
                    1 => 0,
                    2 => FILE,
                    _ => r.next_u32(),
                };
                c.bus.write32(CROWD + RENDER_FILE, file_word);
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | CROWD as u64;
            },
        );
    }
}
