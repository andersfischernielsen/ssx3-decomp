//! `ssxapp` (main): the application tick, `MCManager_Get`, the module starters,
//! the 2D crowd manager and the Nash frustum classifiers from
//! `src/main/ssxapp.cpp`.
//!
//! Guest objects and globals stay in guest RAM at their original layout and are
//! reached through the named offsets below because register-level code still
//! reads them. Calls into code that is still register-level stay `call_full`
//! calls by address with whole 64-bit argument lanes (same-unit calls included),
//! so the call logs match the generated bodies'. Floats: `CrowdMan2d_SpawnSprites`
//! computes the two random scalars with `FpuF32` (the old `sub.s`/`add.s` order)
//! and the three vector combinations with `VuF32` (the old VU0 `vmul`/`vadd`
//! lane operations); its sprite quad is lent guest memory (`scratch::lend`),
//! written once and lent to the single `CrowdMan2d_AddSprite` call.
//! `Nash_ClassifyInstance`/`Nash_ClassifyPatch` test on values and share one
//! `CullPass` with the loop that calls them (`ssxapp_2`); their entries by
//! address load and publish their own.
//!
//! `CrowdMan2d_LoadState` lends the `0x200`-byte `ids` buffer (128 words), filled with `-1` and
//! then written by the state's virtual stream read; the ids are read back into Rust right after
//! and the live ones handed to `CrowdMan2d_InitSlot` (still register-level).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event back-edge delivery
//! in the 60 Hz boundary fixtures (the checks stay at the old loop heads),
//! volatile FPU/VU0 scratch registers not read by the next function (the VI1
//! pending result and the vector/box registers above are reproduced), and stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, div};
use crate::call::Unwound;
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::nash_culling::{
    CullPass, INSTANCE_LISTS, PATCH_LISTS, active_instance, file_waiting, set_cache,
};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use crate::ssxapp_2::PATCH_SPHERE;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world::patch_loaded;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PAD_QUEUE_ADVANCE: u32 = 0x0032_6b48;
const COMM_SYSTEM_UPDATE: u32 = 0x0025_5a20;
const USB_KEYBOARD_UPDATE: u32 = 0x0026_68e8;
const PAD_QUEUE_GET_STATUS: u32 = 0x0032_6ca0;
const PAD_QUEUE_GET_DATA: u32 = 0x0032_6cc8;
const INPUT_PAD_UPDATE: u32 = 0x0032_1298;
const MC_MANAGER_GET_INSTANCE: u32 = 0x0023_c808;
const MEM_ALLOC: u32 = 0x0031_7d70;
const GAME_MODULE_CTOR: u32 = 0x0022_e968;
const APP_SET_NEXT_MODULE: u32 = 0x0031_6ef8;
const GAME_MODE_MAN_GET_GM: u32 = 0x0023_7cf8;
const FE_MODULE_CTOR: u32 = 0x001a_1ce8;
const DEBUG_MENU_MODULE_CTOR: u32 = 0x0017_f7b8;
const CROWD_MAN2D_REMOVE_ALL: u32 = 0x0022_9398;
const CROWD_MAN2D_RESET: u32 = 0x0022_92e0;
const CROWD_MAN2D_INIT_SLOT: u32 = 0x0022_9910;
const CROWD_MAN2D_CLEAR_SLOT: u32 = 0x0022_9b90;
const CROWD_RENDER_DTOR: u32 = 0x002d_b700;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const MEMSET: u32 = 0x003e_6448;
const BX_RAND: u32 = 0x0031_77f0;
const CROWD_ANIM2D_UPDATE: u32 = 0x002d_bac0;
const CROWD_MAN2D_SPAWN_SPRITES: u32 = 0x0022_9530;
const CROWD_MAN2D_ADD_SPRITE: u32 = 0x0022_9738;
const CROWD_AUDIO_GET_INSTANCE_REACTION: u32 = 0x002a_77c8;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp`-relative globals read or written here.
const GP_PAD_QUEUE: i32 = -0x850;
const GP_GAME_COMM: i32 = -0x238;
const GP_USB_KEYBOARD: i32 = 0x300;
const GP_GAME_MODE_MAN_GLOBAL: i32 = -0x10b4;
const GP_CROWD_ANIM: i32 = -0x6f0;
const GP_SSX_AUDIO: i32 = 0x410;

/// `SSXApp` fields.
const SSXAPP_USE_FRONT_END: u32 = 0x60;
const SSXAPP_FE_MODULE: u32 = 0x7c;
const SSXAPP_DEBUG_MENU_MODULE: u32 = 0x80;
const SSXAPP_GAME_MODULE: u32 = 0x84;
const SSXAPP_PADS: u32 = 0xa8;
const SSXAPP_GAME_MODE_MAN: u32 = 0xc0;

/// `CrowdMan2d` fields.
#[cfg(test)]
const CROWD_ANIM: u32 = 0x04;
#[cfg(test)]
const CROWD_RENDER: u32 = 0x00;
const CROWD_SLOTS: u32 = 0x08;
const CROWD_SLOT_COUNT: u32 = 0x80;
#[cfg(test)]
const CROWD_EMITTER_STRIDE: u32 = 0x40;
#[cfg(test)]
const CROWD_EMITTER_POS: u32 = 0x210;
#[cfg(test)]
const CROWD_EMITTER_DX: u32 = 0x220;
#[cfg(test)]
const CROWD_EMITTER_DY: u32 = 0x230;
const CROWD_EMITTER_TIMER: u32 = 0x240;
#[cfg(test)]
const CROWD_REACTION: u32 = 0x2210;
#[cfg(test)]
const CROWD_RING_COUNT: u32 = 0x2214;
const CROWD_RING: u32 = 0x2220;
const CROWD_RING_LIFETIME: u32 = 0x2230;
#[cfg(test)]
const CROWD_RING_STRIDE: u32 = 0x20;
const CROWD_RING_SIZE: u32 = 40;

/// The old frames / scratch sizes used by the functions here.
/// The slot ids `CrowdMan2d_LoadState` reads (`0x200` bytes).
const CROWD_LOAD_IDS: u32 = 128;

/// How long a flash sprite of `CrowdMan2d_SpawnSprites` lives, in 60 Hz frames.
const CROWD_SPRITE_LIFETIME: u32 = 3;

/// The sphere and box of an instance, and the box of a patch.
pub(crate) const NASH_INSTANCE_SPHERE: u32 = 0x50;
pub(crate) const NASH_INSTANCE_BOX: u32 = 0x60;
pub(crate) const NASH_PATCH_BOX: u32 = 0x158;
ssx3_ee_rt::guest_struct! {
    /// The 2D crowd manager: the render and animation objects, the 128 slot ids (the
    /// Save/Load stream payload) and the per-id emitters. The 40 flash sprite records at
    /// `+0x2220` are handed by address to the drawer every frame, so they stay guest
    /// (`skip`) with the old bus operations; only the ring cursor is typed.
    pub(crate) struct CrowdMan2d: 0x2720 {
        0x000 => pub render: u32,
        0x004 => pub anim: u32,
        0x008 => pub ids: [i32; 128],
        0x210 => pub emitters: [[u32; 16]; 128],
        0x2210 => pub reaction: u32,
        0x2214 => pub ring_count: u32,
    }
    skip [(0x208, 0x8), (0x2218, 0x8), (0x2220, 0x500)]
}

impl CrowdMan2d {
    /// An emitter's countdown word (`emitter + 0x30`).
    pub const EMITTER_TIMER: usize = 12;
}

#[cfg(test)]
mod crowd_man2d_view_tests {
    use super::CrowdMan2d;
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn view_round_trips_with_other_bytes_in_the_block() {
        CrowdMan2d::check_layout();
        assert_eq!(CrowdMan2d::SIZE, 0x2720);
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        for i in 0..CrowdMan2d::SIZE {
            c.bus.write8(base + i, (i * 5 + 1) as u8);
        }
        let mut m = CrowdMan2d::load(&mut c.bus, base);
        m.ids[3] = -1;
        m.emitters[2][CrowdMan2d::EMITTER_TIMER] = 77;
        m.ring_count = 1;
        m.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0x08 + 12), -1i32 as u32);
        assert_eq!(c.bus.read32(base + 0x210 + 0x40 * 2 + 0x30), 77);
        // The sprite records stay guest: the pattern there survives the view.
        assert_eq!(
            c.bus.read8(base + 0x2220 + 0x20 + 0x10),
            (0x2250 * 5 + 1) as u8
        );
        // The pad bytes between the ids and the emitters survive the view.
        assert_eq!(c.bus.read8(base + 0x20a), (0x20a * 5 + 1) as u8);
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp_addr(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn mul_scalar(v: Vec4, s: u32) -> Vec4 {
    let s = VuF32(s);
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
}

#[inline]
fn add_vec(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

// --- SSXApp_NextTick (0x00227e98). -------------------------------------------------------------

/// `int SSXApp_NextTick(SSXApp* self)` (0x227e98): advance the pad queue and hand both pads to
/// the input system. Returns 0 when there is no queue or the queue is still ahead, else 1.
pub fn ssx_app_next_tick(c: &mut Cpu, this_full: u64) -> R<u32> {
    let this = this_full as u32;
    let queue = c.lw(gp_addr(c, GP_PAD_QUEUE));
    if queue != 0 && call_full(c, PAD_QUEUE_ADVANCE, [queue, 0, 0, 0, 0, 0, 0, 0])? != 0 {
        let comm = c.lw(gp_addr(c, GP_GAME_COMM));
        if comm != 0 {
            call_full(c, COMM_SYSTEM_UPDATE, [comm, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let keyboard = c.lw(gp_addr(c, GP_USB_KEYBOARD));
        if keyboard != 0 {
            call_full(c, USB_KEYBOARD_UPDATE, [keyboard, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let pads = this.wrapping_add(SSXAPP_PADS);
        for i in 0..2u32 {
            let q = c.lw(gp_addr(c, GP_PAD_QUEUE));
            let status = call_full(c, PAD_QUEUE_GET_STATUS, [q, sx(i), 0, 0, 0, 0, 0, 0])?;
            let q = c.lw(gp_addr(c, GP_PAD_QUEUE));
            let data = call_full(c, PAD_QUEUE_GET_DATA, [q, sx(i), 0, 0, 0, 0, 0, 0])?;
            let dest = c.lw(pads.wrapping_add(4 * i));
            call_full(c, INPUT_PAD_UPDATE, [dest, status, data, 0, 0, 0, 0, 0])?;
            if i + 1 < 2 && event_due(c) {
                deliver_event_here(c, 0x0022_7ef8);
            }
        }
        return Ok(1);
    }
    Ok(0)
}

// --- MCManager_Get (0x00227f80). ---------------------------------------------------------------

/// `void* MCManager_Get(SSXApp* self)` (0x227f80): the `cMCOverlayManager` singleton.
pub fn mc_manager_get(c: &mut Cpu) -> R<u64> {
    call_full(c, MC_MANAGER_GET_INSTANCE, [0; 8])
}

// --- SSXApp_StartGameModule (0x002281d8). ------------------------------------------------------

/// `void SSXApp_StartGameModule(SSXApp* self)` (0x2281d8): allocate and construct the game
/// module, store it at `self + 0x84`, hand it to the app manager and then record the game mode
/// manager at `self + 0xc0`.
pub fn ssx_app_start_game_module(c: &mut Cpu, app_full: u64) -> R<()> {
    let app = app_full as u32;
    let alloc = call_full(c, MEM_ALLOC, [0x22c, 0x0047_a808, 0, 0, 0, 0, 0, 0])?;
    let module = call_full(c, GAME_MODULE_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, app.wrapping_add(SSXAPP_GAME_MODULE), module as u32);
    call_full(c, APP_SET_NEXT_MODULE, [app_full, module, 0, 0, 0, 0, 0, 0])?;
    let gm = call_full(c, GAME_MODE_MAN_GET_GM, [0; 8])?;
    wr32(c, app.wrapping_add(SSXAPP_GAME_MODE_MAN), gm as u32);
    Ok(())
}

// --- SSXApp_StartFEModule (0x00228238). --------------------------------------------------------

/// `void SSXApp_StartFEModule(SSXApp* self)` (0x228238): clear the global at `gp-0x10b4`, then
/// allocate and construct the front end module (`self+0x60` nonzero) or the debug menu module,
/// store it at `self+0x7c`/`self+0x80` and hand it to the app manager as the next state.
pub fn ssx_app_start_fe_module(c: &mut Cpu, app_full: u64) -> R<()> {
    let app = app_full as u32;
    wr32(c, gp_addr(c, GP_GAME_MODE_MAN_GLOBAL), 0);
    let use_fe = rd32(c, app.wrapping_add(SSXAPP_USE_FRONT_END)) != 0;
    let (size, ctor, field) = if use_fe {
        (0x000b_5ae0, FE_MODULE_CTOR, SSXAPP_FE_MODULE)
    } else {
        (0x238, DEBUG_MENU_MODULE_CTOR, SSXAPP_DEBUG_MENU_MODULE)
    };
    let alloc = call_full(c, MEM_ALLOC, [size, 0x0047_a818, 0, 0, 0, 0, 0, 0])?;
    let module = call_full(c, ctor, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, app.wrapping_add(field), module as u32);
    call_full(c, APP_SET_NEXT_MODULE, [app_full, module, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- CrowdMan2d_dtor (0x00229278). -------------------------------------------------------------

/// `CrowdMan2d_dtor(CrowdMan2d* self, int flags)` (0x229278): remove all crowd slots, clear the
/// anim global, delete the anim object, destroy the render object if present and delete `self`
/// when the low flag bit is set.
pub fn crowd_man2d_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, CROWD_MAN2D_REMOVE_ALL, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let (anim, render) = c.read_object::<CrowdMan2d, _>(this, |m| (m.anim, m.render));
    let g = gp_addr(c, GP_CROWD_ANIM);
    wr32(c, g, 0);
    call_full(c, OPERATOR_DELETE, [sx(anim), 0, 0, 0, 0, 0, 0, 0])?;
    if render != 0 {
        call_full(c, CROWD_RENDER_DTOR, [sx(render), 3, 0, 0, 0, 0, 0, 0])?;
    }
    if flags_full & 1 != 0 {
        c.release_object(this);
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- CrowdMan2d_Reset (0x002292e0). ------------------------------------------------------------

/// `void CrowdMan2d_Reset(CrowdMan2d* self)` (0x2292e0): clear the 0x2000/0x500 byte blocks, set
/// the 128 ids to -1 with a random 300..599 ms delay each, and clear both counts.
pub fn crowd_man2d_reset(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.object::<CrowdMan2d>(this).reaction = 0;
    // The two memsets write the emitter and sprite blocks as guest bytes.
    c.release_object(this);
    let first = this.wrapping_add(0x210);
    call_full(c, MEMSET, [sx(first), 0, 0x2000, 0, 0, 0, 0, 0])?;
    for i in 0..CROWD_SLOT_COUNT {
        c.object::<CrowdMan2d>(this).ids[i as usize] = -1;
        let rnd = call_full(c, BX_RAND, [0; 8])?;
        let delay = (rnd as u32 % 300).wrapping_add(0x12c);
        c.object::<CrowdMan2d>(this).emitters[i as usize][CrowdMan2d::EMITTER_TIMER] = delay;
        if (i as i64) < 127 && event_due(c) {
            deliver_event_here(c, 0x0022_9330);
        }
    }
    c.object::<CrowdMan2d>(this).ring_count = 0;
    c.release_object(this);
    let rest = this.wrapping_add(0x2220);
    call_full(c, MEMSET, [sx(rest), 0, 0x500, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- CrowdMan2d_RemoveAll (0x00229398). --------------------------------------------------------

/// `void CrowdMan2d_RemoveAll(CrowdMan2d* self)` (0x229398): clear every one of the 128 crowd
/// slots whose word is not already -1.
pub fn crowd_man2d_remove_all(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    // The ids are taken once: ClearSlot only writes the slot it clears, at its own index.
    let ids = c.read_object::<CrowdMan2d, _>(this, |m| m.ids);
    for i in 0..CROWD_SLOT_COUNT {
        if ids[i as usize] != -1 {
            call_full(
                c,
                CROWD_MAN2D_CLEAR_SLOT,
                [this_full, sx(i), 0, 0, 0, 0, 0, 0],
            )?;
        }
        if (i as i64) < 127 && event_due(c) {
            deliver_event_here(c, 0x0022_93c8);
        }
    }
    Ok(())
}

// --- CrowdMan2d_RemoveByType (0x00229408). -----------------------------------------------------

/// `void CrowdMan2d_RemoveByType(CrowdMan2d* self, int id)` (0x229408): clear the 128 slots whose
/// low byte (the type) equals `id`; the comparison is whole 64-bit against the zero-extended
/// byte.
pub fn crowd_man2d_remove_by_type(c: &mut Cpu, this_full: u64, kind_full: u64) -> R<()> {
    let this = this_full as u32;
    let ids = c.read_object::<CrowdMan2d, _>(this, |m| m.ids);
    for i in 0..CROWD_SLOT_COUNT {
        let word = ids[i as usize];
        if word != -1 && u64::from(word as u8) == kind_full {
            call_full(
                c,
                CROWD_MAN2D_CLEAR_SLOT,
                [this_full, sx(i), 0, 0, 0, 0, 0, 0],
            )?;
        }
        if (i as i64) < 127 && event_due(c) {
            deliver_event_here(c, 0x0022_9440);
        }
    }
    Ok(())
}

// --- CrowdMan2d_Clear (0x00229498). ------------------------------------------------------------

/// `void CrowdMan2d_Clear(CrowdMan2d* self)` (0x229498): remove every slot and reset the manager.
pub fn crowd_man2d_clear(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(c, CROWD_MAN2D_REMOVE_ALL, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, CROWD_MAN2D_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- CrowdMan2d_Update (0x002294c8). -----------------------------------------------------------

/// `void CrowdMan2d_Update(CrowdMan2d* self)` (0x2294c8): update the crowd animation, publish
/// its frame (`anim+0x10`) as a half at `0x536690`, age the 40 flash sprites by one tick and
/// spawn new flashes.
pub fn crowd_man2d_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let anim = c.read_object::<CrowdMan2d, _>(this, |m| m.anim);
    call_full(c, CROWD_ANIM2D_UPDATE, [sx(anim), 0, 0, 0, 0, 0, 0, 0])?;
    // The update callee can replace the animation pointer, so it is read again.
    let anim = c.read_object::<CrowdMan2d, _>(this, |m| m.anim);
    let frame = c.lw(anim.wrapping_add(0x10));
    c.sh(0x0053_6690, frame);
    // The sprite records stay guest: age their lifetimes on the bus, as before.
    for i in 0..CROWD_RING_SIZE {
        let life = this
            .wrapping_add(0x2220)
            .wrapping_add(i.wrapping_mul(0x20))
            .wrapping_add(0x10);
        let v = c.lw(life);
        if (v as i64) > 0 {
            wr32(c, life, (v as u32).wrapping_sub(1));
        }
        if (i as i64) < 39 && event_due(c) {
            deliver_event_here(c, 0x0022_94f8);
        }
    }
    // SpawnSprites is called by address and may write the manager in RAM.
    c.release_object(this);
    call_full(
        c,
        CROWD_MAN2D_SPAWN_SPRITES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- CrowdMan2d_SpawnSprites (0x00229530). -----------------------------------------------------

/// `void CrowdMan2d_SpawnSprites(CrowdMan2d* self)` (0x229530): take the crowd reaction
/// (`|CrowdAudio_GetInstanceReaction(gp+0x410, 0)|`), apply it when it changed, and count each
/// used emitter's timer down by `reaction * 10 + 4`; an emitter that runs out adds a flash
/// sprite at `pos + dx*r1 + dy*r2` and reloads its timer with 300..599. The timers count 60 Hz
/// frames.
pub fn crowd_man2d_spawn_sprites(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let audio = c.lw(gp_addr(c, GP_SSX_AUDIO));
    let raw = call_full(
        c,
        CROWD_AUDIO_GET_INSTANCE_REACTION,
        [audio, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let mag = if (raw as i64) >= 0 {
        raw
    } else {
        sx(0u32.wrapping_sub(raw as u32))
    };
    let (prev, anim) = c.read_object::<CrowdMan2d, _>(this, |m| (m.reaction, m.anim));
    if mag != sx(prev) {
        let value = if (mag as i64) > 0 { mag } else { 1 };
        c.object::<CrowdMan2d>(this).reaction = mag as u32;
        wr32(c, anim, value as u32);
    }
    let reaction = c.read_object::<CrowdMan2d, _>(this, |m| m.reaction);
    if !ssx3_game_base::tick::frame60_due(c, this.wrapping_add(CROWD_EMITTER_TIMER), 0) {
        return Ok(());
    }
    let lifetime = ssx3_game_base::tick::ticks_from_frames60(c, CROWD_SPRITE_LIFETIME);
    let dec = reaction.wrapping_mul(10).wrapping_add(4);
    // The ids and emitters are taken once; the loop only counts its own timers down.
    let (ids, mut emitters) = c.read_object::<CrowdMan2d, _>(this, |m| (m.ids, m.emitters));
    for i in 0..CROWD_SLOT_COUNT {
        if ids[i as usize] == -1 {
            if (i as i64) < 127 && event_due(c) {
                deliver_event_here(c, 0x0022_95f8);
            }
            continue;
        }
        let timer = emitters[i as usize][CrowdMan2d::EMITTER_TIMER].wrapping_sub(dec);
        emitters[i as usize][CrowdMan2d::EMITTER_TIMER] = timer;
        c.object::<CrowdMan2d>(this).emitters[i as usize][CrowdMan2d::EMITTER_TIMER] = timer;
        if (timer as i32) <= 0 {
            let first = call_full(c, BX_RAND, [0; 8])?;
            let x1 = FpuF32((first as u32 & 0x007f_ffff) | 0x3f80_0000);
            let t1 = x1 - FpuF32::ONE;
            let r1 = (t1 + t1) + FpuF32(0xbf80_0000);
            let second = call_full(c, BX_RAND, [0; 8])?;
            let x2 = FpuF32((second as u32 & 0x007f_ffff) | 0x3f80_0000);
            let t2 = x2 - FpuF32::ONE;
            let r2 = (t2 + t2) + FpuF32(0xbf80_0000);

            let e = emitters[i as usize];
            let vec_of = |w: &[u32]| {
                Vec4::from_bits(
                    (w[0] as u128)
                        | (w[1] as u128) << 32
                        | (w[2] as u128) << 64
                        | (w[3] as u128) << 96,
                )
            };
            let pos = vec_of(&e[0..4]);
            let dx = vec_of(&e[4..8]);
            let dy = vec_of(&e[8..12]);
            let scaled_dx = mul_scalar(dx, r1.0);
            let pos_dx = add_vec(pos, scaled_dx);
            let scaled_dy = mul_scalar(dy, r2.0);
            let final_vec = add_vec(pos_dx, scaled_dy);
            // The old VU0 macro sequence leaves VF3 = pos+dx*r1, VF4 = dy*r2, VF5 = final.
            vu0_scratch::set_vf(c, 3, 0b1111, pos_dx);
            vu0_scratch::set_vf(c, 4, 0b1111, scaled_dy);
            vu0_scratch::set_vf(c, 5, 0b1111, final_vec);

            // The sprite quad goes to AddSprite by address.
            lend(c, 0x10, |c, sprite| {
                c.bus.write128(sprite, final_vec.to_bits());
                // AddSprite is called by address and may write the ring in RAM.
                c.release_object(this);
                call_full(
                    c,
                    CROWD_MAN2D_ADD_SPRITE,
                    [this_full, sx(sprite), u64::from(lifetime), 0, 0, 0, 0, 0],
                )
            })?;
            let third = call_full(c, BX_RAND, [0; 8])?;
            let delay = (third as u32 % 300).wrapping_add(0x12c);
            c.object::<CrowdMan2d>(this).emitters[i as usize][CrowdMan2d::EMITTER_TIMER] = delay;
        }
        if (i as i64) < 127 && event_due(c) {
            deliver_event_here(c, 0x0022_95f8);
        }
    }
    Ok(())
}

// --- CrowdMan2d_AddSprite (0x00229738). --------------------------------------------------------

/// `void CrowdMan2d_AddSprite(CrowdMan2d* self, const void* sprite, int value)` (0x229738):
/// append the 16-byte sprite quad and its value to the 40-entry pool at `self + 0x2220`
/// (`self + (count << 5)`), wrap `count + 1` modulo 40 and return the wrapped count.
pub fn crowd_man_2d_add_sprite(
    c: &mut Cpu,
    man_full: u64,
    sprite_full: u64,
    value_full: u64,
) -> R<u32> {
    let man = man_full as u32;
    // The count is taken once; only this function writes it, at the end.
    let count = c.read_object::<CrowdMan2d, _>(man, |m| m.ring_count);
    let quad = c.bus.read128(sprite_full as u32);
    // The records stay guest: write the quad and its lifetime on the bus, as before.
    let slot = man.wrapping_add(count.wrapping_shl(5));
    c.bus.write128(slot.wrapping_add(CROWD_RING), quad);
    wr32(c, slot.wrapping_add(CROWD_RING_LIFETIME), value_full as u32);
    let next = count.wrapping_add(1);
    let (_, rem) = div(c, next, CROWD_RING_SIZE);
    c.object::<CrowdMan2d>(man).ring_count = rem;
    Ok(rem)
}

// --- CrowdMan2d_Add (0x00229788). --------------------------------------------------------------

const CROWD_ADD_ENTRY: u32 = 0x0022_9788;
const CROWD_ADD_RESUME: u32 = 0x0022_97a8;
const CROWD_ADD_END: u32 = 0x0022_97d8;

#[derive(Clone, Copy, Default)]
struct CrowdAddState {
    this_full: u64,
    mode_full: u64,
    index: u32,
    slot_ptr: u32,
    ra: u64,
}

/// `void CrowdMan2d_Add(CrowdMan2d* self, int mode)` (0x229788): find the first of the 64 slot
/// words at `self+8` that is -1 and initialise it with `mode`; when the scan continues past a
/// non-empty slot the old body checks for an event at the loop head `0x2297a8` and resumes there
/// with the open frame and `a1`/`v1` loop state. Returns the caller's return address on
/// completion; `Err(Unwound)` leaves `pc` at `0x2297a8` and the saved state in `Cpu::state`.
pub fn crowd_man2d_add(c: &mut Cpu, this_full: u64, mode_full: u64, resume: bool) -> R<u64> {
    let (mut idx, mut slot_ptr, this_full, mode_full, ra) = if resume {
        let st = *c.state::<CrowdAddState>();
        (
            st.index.wrapping_add(1),
            st.slot_ptr,
            st.this_full,
            st.mode_full,
            st.ra,
        )
    } else {
        (
            0u32,
            (this_full as u32).wrapping_add(CROWD_SLOTS),
            this_full,
            mode_full,
            c.g[RA][0],
        )
    };
    loop {
        if (sx(idx) as i64) >= 64 {
            break;
        }
        let word = c.read_object::<CrowdMan2d, _>(this_full as u32, |m| m.ids[idx as usize]);
        let next_ptr = sx(slot_ptr.wrapping_add(4)) as u32;
        if word != -1 {
            if back_edge_unwinds(c, CROWD_ADD_RESUME) {
                *c.state::<CrowdAddState>() = CrowdAddState {
                    this_full,
                    mode_full,
                    index: idx,
                    slot_ptr: next_ptr,
                    ra,
                };
                c.g[RA][0] = ra;
                return Err(Unwound);
            }
            idx = idx.wrapping_add(1);
            slot_ptr = next_ptr;
            continue;
        }
        call_full(
            c,
            CROWD_MAN2D_INIT_SLOT,
            [this_full, sx(idx), mode_full, 0, 0, 0, 0, 0],
        )?;
        break;
    }
    Ok(ra)
}

// --- CrowdMan2d_ClearSlot (0x00229b90). --------------------------------------------------------

/// `void CrowdMan2d_ClearSlot(CrowdMan2d* self, int slot)` (0x229b90): write -1 to the 32-bit
/// slot at `self + slot * 4 + 8`.
pub fn crowd_man2d_clear_slot(c: &mut Cpu, this_full: u64, slot_full: u64) {
    let this = this_full as u32;
    let slot = slot_full as u32;
    c.object::<CrowdMan2d>(this).ids[slot as usize] = -1;
}

// --- Nash_EmptyHook (0x00229f80). --------------------------------------------------------------

/// `void Nash_EmptyHook(void)` (0x229f80): the empty Nash callback.
pub fn nash_empty_hook(_c: &mut Cpu) {}

// --- Vu0_UploadOccluder (0x00229f88). ----------------------------------------------------------

/// `void Vu0_UploadOccluder(int index, const Vec4* v, const Mat4* m)` (0x229f88): load the vertex
/// and the four matrix rows into VF1..VF5 and store them to five consecutive VU0 data quads
/// starting at quad `index * 5 + 0x50` through VI1.
///
/// VU0's data memory is reached on the bus (its 256 quads wrap); VF1..VF5 and the advanced VI1
/// are left as the old macro sequence left them.
pub fn vu0_upload_occluder(c: &mut Cpu, index: u32, vector: u32, matrix: u32) {
    // VI1 is 16 bits wide.
    let quad = index.wrapping_shl(2).wrapping_add(index).wrapping_add(0x50) as u16;
    // `lqc2` ignores the low four address bits; every row is loaded before the first store.
    let sources = [0, 0x10, 0x20, 0x30].map(|off| matrix.wrapping_add(off));
    let rows = [vector, sources[0], sources[1], sources[2], sources[3]]
        .map(|addr| c.bus.read128(addr & !0xf));
    for (k, row) in rows.into_iter().enumerate() {
        let at = u32::from(quad.wrapping_add(k as u16)) & (VU0_DATA_QWORDS - 1);
        c.bus.write128(VU0_DATA + 16 * at, row);
        vu0_scratch::set_vf(c, 1 + k, 0b1111, Vec4::from_bits(row));
    }
    vu0_scratch::set_vi(c, 1, u32::from(quad.wrapping_add(5)));
}

/// VU0's data memory on the bus, and its size in quads.
const VU0_DATA: u32 = 0x1100_4000;
const VU0_DATA_QWORDS: u32 = 256;

// --- Nash_ClassifyInstance (0x00229fc8). -------------------------------------------------------

/// `void Nash_ClassifyInstance(Nash* self, Instance* instance, int occluders)` (0x229fc8): test
/// the box and sphere of an instance whose sections are loaded, and file the instance before it
/// by its answer. A null instance only files the last one.
pub(crate) fn nash_classify_instance(
    c: &mut Cpu,
    pass: &mut CullPass,
    this: u32,
    cache: u32,
    instance: u64,
    occluders: u32,
) {
    let answer = pass.answer();
    let item = instance as u32;
    if instance != 0 {
        if !active_instance(c, cache, item) {
            return;
        }
        pass.test_item(
            c,
            item.wrapping_add(NASH_INSTANCE_BOX),
            item.wrapping_add(NASH_INSTANCE_SPHERE),
            occluders,
        );
    }
    file_waiting(c, this, &INSTANCE_LISTS, answer, item);
}

// --- Nash_ClassifyPatch (0x0022a128). ----------------------------------------------------------

/// `void Nash_ClassifyPatch(Nash* self, Patch* patch, int occluders)` (0x22a128): as
/// `nash_classify_instance`, for a patch.
pub(crate) fn nash_classify_patch(
    c: &mut Cpu,
    pass: &mut CullPass,
    this: u32,
    cache: u32,
    patch: u64,
    occluders: u32,
) {
    let answer = pass.answer();
    let item = patch as u32;
    if patch != 0 {
        if !patch_loaded(c, cache, item) {
            return;
        }
        pass.test_item(
            c,
            item.wrapping_add(NASH_PATCH_BOX),
            item.wrapping_add(PATCH_SPHERE),
            occluders,
        );
    }
    file_waiting(c, this, &PATCH_LISTS, answer, item);
}

// --- CrowdMan2d_LoadState (0x00229e58). --------------------------------------------------------

/// `void CrowdMan2d_LoadState(CrowdMan2d* self, State* state)` (0x229e58): empty the manager
/// (`CrowdMan2d_RemoveAll`, `CrowdMan2d_Reset`), read the 128 slot ids from `state` through its
/// virtual `read(ids, 0x200)` (entries it does not write stay `-1`) and call
/// `CrowdMan2d_InitSlot(self, i, id)` for every id that is not `-1`.
pub fn crowd_man2d_load_state(c: &mut Cpu, this_full: u64, state_full: u64) -> R<()> {
    call_full(c, CROWD_MAN2D_REMOVE_ALL, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, CROWD_MAN2D_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    // The state's read fills the lent id buffer through its address; the ids are read back
    // right after.
    let state = state_full as u32;
    let vt = c.lw(state) as u32;
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let read = c.lw(vt.wrapping_add(0x14)) as u32;
    let ids = lend(
        c,
        4 * CROWD_LOAD_IDS,
        |c, buf| -> R<[u64; CROWD_LOAD_IDS as usize]> {
            for i in 0..CROWD_LOAD_IDS {
                c.sw(buf.wrapping_add(4 * i), 0xffff_ffff);
            }
            call_full(
                c,
                read,
                [sx(state.wrapping_add(delta)), sx(buf), 0x200, 0, 0, 0, 0, 0],
            )?;
            let mut ids = [0u64; CROWD_LOAD_IDS as usize];
            for (i, id) in ids.iter_mut().enumerate() {
                *id = c.lw(buf.wrapping_add(4 * i as u32));
            }
            Ok(ids)
        },
    )?;
    for (i, &id) in ids.iter().enumerate() {
        if id != u64::MAX {
            call_full(
                c,
                CROWD_MAN2D_INIT_SLOT,
                [this_full, i as u64, id, 0, 0, 0, 0, 0],
            )?;
        }
        if i != 127 && event_due(c) {
            deliver_event_here(c, 0x0022_9ee8);
        }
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

fn a_ssx_app_next_tick(c: &mut Cpu) {
    adapt(c, e_ssx_app_next_tick)
}

fn e_ssx_app_next_tick(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_app_next_tick(c, a.d(0))?))
}

fn a_mc_manager_get(c: &mut Cpu) {
    adapt(c, e_mc_manager_get)
}

fn e_mc_manager_get(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mc_manager_get(c)?))
}

fn a_ssx_app_start_game_module(c: &mut Cpu) {
    adapt(c, e_ssx_app_start_game_module)
}

fn e_ssx_app_start_game_module(c: &mut Cpu, a: &Args) -> Done {
    ssx_app_start_game_module(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_ssx_app_start_fe_module(c: &mut Cpu) {
    adapt(c, e_ssx_app_start_fe_module)
}

fn e_ssx_app_start_fe_module(c: &mut Cpu, a: &Args) -> Done {
    ssx_app_start_fe_module(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_dtor(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_dtor)
}

fn e_crowd_man2d_dtor(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_reset(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_reset)
}

fn e_crowd_man2d_reset(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_reset(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_remove_all(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_remove_all)
}

fn e_crowd_man2d_remove_all(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_remove_all(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_remove_by_type(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_remove_by_type)
}

fn e_crowd_man2d_remove_by_type(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_remove_by_type(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_clear(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_clear)
}

fn e_crowd_man2d_clear(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_clear(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_update(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_update)
}

fn e_crowd_man2d_update(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_spawn_sprites(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_spawn_sprites)
}

fn e_crowd_man2d_spawn_sprites(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_spawn_sprites(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_crowd_man_2d_add_sprite(c: &mut Cpu) {
    adapt(c, e_crowd_man_2d_add_sprite)
}

fn e_crowd_man_2d_add_sprite(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(crowd_man_2d_add_sprite(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_crowd_man2d_add(c: &mut Cpu) {
    match c.pc {
        CROWD_ADD_ENTRY => {
            let r = crowd_man2d_add(c, arg64(c, 0), arg64(c, 1), false);
            if let Ok(ra) = r {
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
        }
        CROWD_ADD_RESUME => {
            let r = crowd_man2d_add(c, 0, 0, true);
            if let Ok(ra) = r {
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
        }
        pc => c.jump_out(pc, CROWD_ADD_ENTRY, CROWD_ADD_END),
    }
}

fn a_crowd_man2d_load_state(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_load_state)
}

fn e_crowd_man2d_load_state(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_load_state(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_crowd_man2d_clear_slot(c: &mut Cpu) {
    adapt(c, e_crowd_man2d_clear_slot)
}

fn e_crowd_man2d_clear_slot(c: &mut Cpu, a: &Args) -> Done {
    crowd_man2d_clear_slot(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_nash_empty_hook(c: &mut Cpu) {
    adapt(c, e_nash_empty_hook)
}

fn e_nash_empty_hook(c: &mut Cpu, _: &Args) -> Done {
    nash_empty_hook(c);
    Ok(Out::VOID)
}

fn a_vu0_upload_occluder(c: &mut Cpu) {
    adapt(c, e_vu0_upload_occluder)
}

fn e_vu0_upload_occluder(c: &mut Cpu, a: &Args) -> Done {
    vu0_upload_occluder(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_nash_classify_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut pass = CullPass::load(c);
    let this = arg(c, 0);
    let cache = set_cache(c, this);
    nash_classify_instance(c, &mut pass, this, cache, arg64(c, 1), arg(c, 2));
    pass.publish(c);
    c.pc = ra as u32;
}

fn a_nash_classify_patch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut pass = CullPass::load(c);
    let this = arg(c, 0);
    let cache = set_cache(c, this);
    nash_classify_patch(c, &mut pass, this, cache, arg64(c, 1), arg(c, 2));
    pass.publish(c);
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// CrowdMan2d_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_man2d_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00229278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_man2d_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = crowd_man2d_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdMan2d_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_man2d_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00229498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_man2d_clear)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = crowd_man2d_clear(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdMan2d_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_man2d_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002294c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_man2d_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = crowd_man2d_update(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0022_9e58,
        a_crowd_man2d_load_state,
        "CrowdMan2d_LoadState",
    ),
    (0x0022_7e98, a_ssx_app_next_tick, "SSXApp_NextTick"),
    (0x0022_7f80, a_mc_manager_get, "MCManager_Get"),
    (
        0x0022_81d8,
        a_ssx_app_start_game_module,
        "SSXApp_StartGameModule",
    ),
    (
        0x0022_8238,
        a_ssx_app_start_fe_module,
        "SSXApp_StartFEModule",
    ),
    (0x0022_9278, a_crowd_man2d_dtor, "CrowdMan2d_dtor"),
    (0x0022_92e0, a_crowd_man2d_reset, "CrowdMan2d_Reset"),
    (
        0x0022_9398,
        a_crowd_man2d_remove_all,
        "CrowdMan2d_RemoveAll",
    ),
    (
        0x0022_9408,
        a_crowd_man2d_remove_by_type,
        "CrowdMan2d_RemoveByType",
    ),
    (0x0022_9498, a_crowd_man2d_clear, "CrowdMan2d_Clear"),
    (0x0022_94c8, a_crowd_man2d_update, "CrowdMan2d_Update"),
    (
        0x0022_9530,
        a_crowd_man2d_spawn_sprites,
        "CrowdMan2d_SpawnSprites",
    ),
    (
        0x0022_9738,
        a_crowd_man_2d_add_sprite,
        "CrowdMan2d_AddSprite",
    ),
    (0x0022_9788, a_crowd_man2d_add, "CrowdMan2d_Add"),
    (
        0x0022_9b90,
        a_crowd_man2d_clear_slot,
        "CrowdMan2d_ClearSlot",
    ),
    (0x0022_9f80, a_nash_empty_hook, "Nash_EmptyHook"),
    (0x0022_9f88, a_vu0_upload_occluder, "Vu0_UploadOccluder"),
    (
        0x0022_9fc8,
        a_nash_classify_instance,
        "Nash_ClassifyInstance",
    ),
    (0x0022_a128, a_nash_classify_patch, "Nash_ClassifyPatch"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, hold_live};
    use crate::nash_culling::{
        self,
        scene::{
            self, INSTANCE_LOGICAL, INSTANCE_SECTION, LOGICAL_STATE, LOGICAL_STRIDE, PATCH_LOGICAL,
            PATCH_SECTION, SECTION_STATE,
        },
    };
    use crate::ssxapp_2::NASH_SECTION_HOLDER;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `ssxapp`).
    const GATE: u32 = DATA + 0x35c0;
    const MAGIC: u32 = 0x5e24_002d;

    /// This module's private fixture range: `DATA + 0x120_0000 .. DATA + 0x124_0000`.
    const FIX: u32 = DATA + 0x120_0000;
    const RESULT: u32 = FIX + 0x0000;
    const CFG: u32 = FIX + 0x0100;

    // CFG words (the fake controls).
    const CFG_PAD_ADVANCE: u32 = CFG + 0x00; // u64
    const CFG_STATUS_N: u32 = CFG + 0x08;
    const CFG_STATUS_0: u32 = CFG + 0x10; // u64
    const CFG_STATUS_1: u32 = CFG + 0x18; // u64
    const CFG_DATA_N: u32 = CFG + 0x20;
    const CFG_DATA_0: u32 = CFG + 0x28; // u64
    const CFG_DATA_1: u32 = CFG + 0x30; // u64
    const CFG_RET_ALLOC: u32 = CFG + 0x38; // u64
    const CFG_RET_GAME_CTOR: u32 = CFG + 0x40; // u64
    const CFG_RET_GM: u32 = CFG + 0x48; // u64
    const CFG_RET_FE_CTOR: u32 = CFG + 0x50; // u64
    const CFG_RET_DEBUG_CTOR: u32 = CFG + 0x58; // u64
    const CFG_RAND_N: u32 = CFG + 0x60;
    const CFG_RAND_SEQ: u32 = CFG + 0x68; // 8 u32
    const CFG_RAND_SALT: u32 = CFG + 0x90;
    const CFG_MUT_ADDR: u32 = CFG + 0x98;
    const CFG_MUT_VAL: u32 = CFG + 0xa0;
    const CFG_RET_AUDIO: u32 = CFG + 0xa8; // u64
    const CFG_RET_MC: u32 = CFG + 0xb0; // u64

    // Per-test fixture objects.
    const APP_NT: u32 = FIX + 0x1000;
    const PAD0: u32 = FIX + 0x1200;
    const PAD1: u32 = FIX + 0x1300;
    const QUEUE_NT: u32 = FIX + 0x1400;
    const COMM_NT: u32 = FIX + 0x1410;
    const KBD_NT: u32 = FIX + 0x1420;

    const APP_SG: u32 = FIX + 0x1500;
    const APP_SF: u32 = FIX + 0x1700;
    const MAN_DTOR: u32 = FIX + 0x1900;
    const MAN_RESET: u32 = FIX + 0x2800;
    const MAN_REMALL: u32 = FIX + 0x5200;
    const MAN_REMTYPE: u32 = FIX + 0x5500;
    const MAN_CLEAR: u32 = FIX + 0x5800;
    const MAN_UPDATE: u32 = FIX + 0x5900;
    const ANIM_A: u32 = FIX + 0x8100;
    const ANIM_B: u32 = FIX + 0x8140;
    const MAN_SPAWN: u32 = FIX + 0x9000;
    const ANIM_SPAWN: u32 = FIX + 0xb800;
    const AUDIO_SPAWN: u32 = FIX + 0xb900;
    const MAN_ADDSPR: u32 = FIX + 0xc000;
    const SPRITE: u32 = FIX + 0xe900;
    const MAN_ADD: u32 = FIX + 0xea00;
    const MAN_CLRSLOT: u32 = FIX + 0xed00;
    const V_OC: u32 = FIX + 0xf000;
    const M_OC: u32 = FIX + 0xf100;
    const VU_SNAP_OC: u32 = FIX + 0xf200;

    const CELL_I: u32 = FIX + 0x11000;
    const NODE_I: u32 = FIX + 0x19000;
    const HEAP_I: u32 = FIX + 0x19400;
    const HOLDER_I: u32 = FIX + 0x1e000;

    const CELL_P: u32 = FIX + 0x1f000;
    const NODE_P: u32 = FIX + 0x27000;
    const HEAP_P: u32 = FIX + 0x27400;
    const HOLDER_P: u32 = FIX + 0x2b800;
    const VU_SNAP_CLASS: u32 = FIX + 0x2c000;

    const INSTANCE_TABLE_WORDS: [u32; 5] = [
        0x0022_a0d0,
        0x0022_a11c,
        0x0022_a11c,
        0x0022_a0d0,
        0x0022_a0f8,
    ];
    const PATCH_TABLE_WORDS: [u32; 5] = [
        0x0022_a214,
        0x0022_a260,
        0x0022_a260,
        0x0022_a214,
        0x0022_a23c,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_pad_advance s10 OVERRIDE_00326B48 f_00326b48__generated |c| {
            let v = c.bus.read64(CFG_PAD_ADVANCE);
            answer(c, v);
        };
        fake_comm_update s06 OVERRIDE_00255A20 f_00255a20__generated |c| {
            answer(c, 0);
        };
        fake_usb_update s07 OVERRIDE_002668E8 f_002668e8__generated |c| {
            answer(c, 0);
        };
        fake_pad_status s10 OVERRIDE_00326CA0 f_00326ca0__generated |c| {
            let n = c.bus.read32(CFG_STATUS_N);
            c.bus.write32(CFG_STATUS_N, n.wrapping_add(1));
            let v = if n == 0 {
                c.bus.read64(CFG_STATUS_0)
            } else {
                c.bus.read64(CFG_STATUS_1)
            };
            answer(c, v);
        };
        fake_pad_data s10 OVERRIDE_00326CC8 f_00326cc8__generated |c| {
            let n = c.bus.read32(CFG_DATA_N);
            c.bus.write32(CFG_DATA_N, n.wrapping_add(1));
            let v = if n == 0 {
                c.bus.read64(CFG_DATA_0)
            } else {
                c.bus.read64(CFG_DATA_1)
            };
            answer(c, v);
        };
        fake_input_pad_update s10 OVERRIDE_00321298 f_00321298__generated |c| {
            answer(c, 0);
        };
        fake_mc_manager_get s06 OVERRIDE_0023C808 f_0023c808__generated |c| {
            let v = c.bus.read64(CFG_RET_MC);
            answer(c, v);
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let v = c.bus.read64(CFG_RET_ALLOC);
            answer(c, v);
        };
        fake_game_ctor s05 OVERRIDE_0022E968 f_0022e968__generated |c| {
            let v = c.bus.read64(CFG_RET_GAME_CTOR);
            answer(c, v);
        };
        fake_set_next s10 OVERRIDE_00316EF8 f_00316ef8__generated |c| {
            answer(c, 0);
        };
        fake_get_gm s06 OVERRIDE_00237CF8 f_00237cf8__generated |c| {
            let v = c.bus.read64(CFG_RET_GM);
            answer(c, v);
        };
        fake_fe_ctor s03 OVERRIDE_001A1CE8 f_001a1ce8__generated |c| {
            let v = c.bus.read64(CFG_RET_FE_CTOR);
            answer(c, v);
        };
        fake_debug_ctor s02 OVERRIDE_0017F7B8 f_0017f7b8__generated |c| {
            let v = c.bus.read64(CFG_RET_DEBUG_CTOR);
            answer(c, v);
        };
        fake_remove_all s05 OVERRIDE_00229398 f_00229398__generated |c| {
            answer(c, 0);
        };
        fake_reset s05 OVERRIDE_002292E0 f_002292e0__generated |c| {
            answer(c, 0);
        };
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer(c, 0);
        };
        fake_render_dtor s09 OVERRIDE_002DB700 f_002db700__generated |c| {
            answer(c, 0);
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            answer(c, 0);
        };
        fake_bxrand s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
            let n = c.bus.read32(CFG_RAND_N);
            c.bus.write32(CFG_RAND_N, n.wrapping_add(1));
            let v = if n < 8 {
                c.bus.read32(CFG_RAND_SEQ + 4 * n)
            } else {
                let salt = c.bus.read32(CFG_RAND_SALT) as u64;
                fakes::mix((n as u64) << 32 ^ salt) as u32
            };
            answer(c, v as u64);
        };
        fake_clear_slot s05 OVERRIDE_00229B90 f_00229b90__generated |c| {
            answer(c, 0);
        };
        fake_anim_update s09 OVERRIDE_002DBAC0 f_002dbac0__generated |c| {
            let addr = c.bus.read32(CFG_MUT_ADDR);
            if addr != 0 {
                let val = c.bus.read32(CFG_MUT_VAL);
                c.bus.write32(addr, val);
            }
            answer(c, 0);
        };
        fake_spawn_sprites s05 OVERRIDE_00229530 f_00229530__generated |c| {
            answer(c, 0);
        };
        add_sprite s05 OVERRIDE_00229738 f_00229738__generated |c| {
            // The installed port owns a library copy of the manager. Write its ring count
            // back and drop that copy before either caller resumes changing the timers.
            let man = c.g[A0][0] as u32;
            fall_back_from(c, add_sprite);
            c.release_object(man);
        };
        fake_audio_reaction s08 OVERRIDE_002A77C8 f_002a77c8__generated |c| {
            let v = c.bus.read64(CFG_RET_AUDIO);
            answer(c, v);
        };
        fake_init_slot s05 OVERRIDE_00229910 f_00229910__generated |c| {
            answer(c, 0);
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_result {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        put64(c, RESULT, 0);
        r
    }

    /// Copy VU0's data memory to `dst`.
    fn snapshot_vu_data(c: &mut Cpu, dst: u32) {
        let data = c.bus.vu0_data.clone();
        for (i, w) in data.chunks_exact(4).take(0x400).enumerate() {
            let v = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
            c.bus.write32(dst + 4 * i as u32, v);
        }
    }

    fn snapshot_vu(c: &mut Cpu, dst: u32) {
        snapshot_vu_data(c, dst);
        let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
        let (vf, vi) = (m.hw.vu0.vf, m.hw.vu0.vi);
        let vf_base = dst + 0x1000;
        for (i, r) in vf.iter().enumerate() {
            for (k, w) in r.iter().enumerate() {
                c.bus.write32(vf_base + 16 * i as u32 + 4 * k as u32, *w);
            }
        }
        let vi_base = dst + 0x1200;
        for (i, w) in vi.iter().enumerate() {
            c.bus.write32(vi_base + 4 * i as u32, *w as u32);
        }
    }

    // --- SSXApp_NextTick. ---------------------------------------------------------------------
    // Branches: read queue null; queue advance returns 0; returns nonzero with high-only bits;
    // comm null/nonzero; keyboard null/nonzero; both pad iterations; event check kept but not due
    // at 60 Hz. Whole 64-bit status/data answers are forwarded to InputPadUpdate.

    pair_result!(new_next_tick, a_ssx_app_next_tick);

    #[test]
    fn ssx_app_next_tick_boundary() {
        fakes::boundary(new_next_tick, 48, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_7e98);
            fill(c, &mut r, APP_NT, 0x100 / 4);
            put32(c, APP_NT + SSXAPP_PADS, PAD0);
            put32(c, APP_NT + SSXAPP_PADS + 4, PAD1);
            fill(c, &mut r, PAD0, 0x40 / 4);
            fill(c, &mut r, PAD1, 0x40 / 4);
            let gp = GAME_GP;
            let queue = match seed % 12 {
                0 => 0,
                1 => 0x8000_0000,
                _ => QUEUE_NT,
            };
            put32(c, gp.wrapping_sub(0x850), queue);
            let adv = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => 0xdead_beef_1234_5678,
                _ => full64(&mut r) | 1,
            };
            put64(c, CFG_PAD_ADVANCE, adv);
            let comm = if (seed / 2) % 3 == 0 { 0 } else { COMM_NT };
            let kbd = if (seed / 3) % 2 == 0 { 0 } else { KBD_NT };
            put32(c, gp.wrapping_sub(0x238), comm);
            put32(c, gp.wrapping_add(0x300), kbd);
            let s0 = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            let s1 = match (seed / 2) % 4 {
                0 => 0,
                1 => 0x1_0000_0000,
                2 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            let d0 = match (seed / 3) % 4 {
                0 => 0,
                1 => 0x0000_0002_0000_0000,
                2 => 0x8000_0000_0000_0000,
                _ => full64(&mut r),
            };
            let d1 = full64(&mut r);
            put64(c, CFG_STATUS_0, s0);
            put64(c, CFG_STATUS_1, s1);
            put64(c, CFG_DATA_0, d0);
            put64(c, CFG_DATA_1, d1);
            let hi = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | APP_NT as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- MCManager_Get. -----------------------------------------------------------------------
    // Branches: none; the singleton getter is called once and its whole 64-bit answer returned.
    // The callee takes no arguments.

    pair_result!(new_mc_manager_get, a_mc_manager_get);

    #[test]
    fn mc_manager_get_boundary() {
        fakes::boundary(new_mc_manager_get, 32, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_7f80);
            let v = match seed % 5 {
                0 => 0,
                1 => 0x1_0000_0000,
                2 => 0xdead_beef_1234_5678,
                3 => 0x8000_0000_0000_0001,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET_MC, v);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SSXApp_StartGameModule. --------------------------------------------------------------
    // Branches: none; four calls in order (alloc, ctor, set-next, get game mode manager), with
    // whole 64-bit alloc/module answers and high bits on the app argument.

    pair_void!(new_start_game_module, a_ssx_app_start_game_module);

    #[test]
    fn ssx_app_start_game_module_boundary() {
        fakes::boundary(new_start_game_module, 32, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_81d8);
            fill(c, &mut r, APP_SG, 0x100 / 4);
            let alloc = match seed % 4 {
                0 => 0,
                1 => 0x1_0000_0abc,
                2 => 0xdead_beef_1234_0000,
                _ => full64(&mut r),
            };
            let module = match seed % 3 {
                0 => 0,
                1 => 0x2_0000_def0,
                _ => full64(&mut r),
            };
            let gm = full64(&mut r);
            put64(c, CFG_RET_ALLOC, alloc);
            put64(c, CFG_RET_GAME_CTOR, module);
            put64(c, CFG_RET_GM, gm);
            let hi = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | APP_SG as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- SSXApp_StartFEModule. ----------------------------------------------------------------
    // Branches: self+0x60 nonzero (front end module: 0xb5ae0, 0x1a1ce8, +0x7c) and zero (debug
    // menu: 0x238, 0x17f7b8, +0x80); the global at gp-0x10b4 is cleared before the call.

    pair_void!(new_start_fe_module, a_ssx_app_start_fe_module);

    #[test]
    fn ssx_app_start_fe_module_boundary() {
        fakes::boundary(new_start_fe_module, 32, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_8238);
            fill(c, &mut r, APP_SF, 0x100 / 4);
            let use_fe = match seed % 4 {
                0 | 1 => 0,
                _ => 0x1234_5678,
            };
            put32(c, APP_SF + SSXAPP_USE_FRONT_END, use_fe);
            put32(c, GAME_GP.wrapping_sub(0x10b4), 0xdead_beef);
            let alloc = full64(&mut r);
            let module = match seed % 3 {
                0 => 0,
                1 => 0x0000_0001_0000_1234,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET_ALLOC, alloc);
            put64(c, CFG_RET_FE_CTOR, module);
            put64(c, CFG_RET_DEBUG_CTOR, module ^ 0xff00);
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | APP_SF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- CrowdMan2d_dtor. ---------------------------------------------------------------------
    // Branches: anim pointer zero/nonzero, render pointer zero/nonzero (with high-bit word),
    // low flag bit zero/one (including high bits only); calls RemoveAll, operator_delete(anim),
    // crowd-render dtor (render, 3) and operator_delete(self).

    pair_void!(new_crowd_man2d_dtor, a_crowd_man2d_dtor);

    #[test]
    fn crowd_man2d_dtor_boundary() {
        fakes::boundary(new_crowd_man2d_dtor, 48, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_9278);
            fill(c, &mut r, MAN_DTOR, 0x100 / 4);
            let anim = match seed % 3 {
                0 => 0,
                1 => 0x8000_0001,
                _ => FIX + 0x1a00,
            };
            let render = if (seed / 2) % 2 == 0 { 0 } else { 0xdead_beef };
            put32(c, MAN_DTOR + CROWD_ANIM, anim);
            put32(c, MAN_DTOR + CROWD_RENDER, render);
            let flags = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0x1_0000_0001,
                _ => full64(&mut r),
            };
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_DTOR as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- CrowdMan2d_Reset. --------------------------------------------------------------------
    // Branches: 128-slot loop (no data branch), two memsets (self+0x210/0x2000, self+0x2220/0x500),
    // signed/unsigned random answers including 0x80000000 and 0xffffffff for divu remainder;
    // self with high bits; event check kept but not due at 60 Hz.

    pair_void!(new_crowd_man2d_reset, a_crowd_man2d_reset);

    #[test]
    fn crowd_man2d_reset_boundary() {
        fakes::boundary(new_crowd_man2d_reset, 24, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_92e0);
            fill(c, &mut r, MAN_RESET, 0x2720 / 4);
            let seq = [
                0u32,
                1,
                299,
                300,
                301,
                0xffff_ffff,
                0x8000_0000,
                0x7fff_ffff,
            ];
            for (i, v) in seq.iter().enumerate() {
                put32(c, CFG_RAND_SEQ + 4 * i as u32, *v);
            }
            put32(c, CFG_RAND_SALT, fakes::mix(seed as u64) as u32);
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_RESET as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- CrowdMan2d_RemoveAll. ----------------------------------------------------------------
    // Branches: each of the 128 slots empty (-1) vs occupied (including 0x80000000 and random
    // words); ClearSlot is called with the full self and the slot index; event check not due.

    pair_void!(new_crowd_man2d_remove_all, a_crowd_man2d_remove_all);

    #[test]
    fn crowd_man2d_remove_all_boundary() {
        fakes::boundary(new_crowd_man2d_remove_all, 32, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_9398);
            fill(c, &mut r, MAN_REMALL, 0x220 / 4);
            for i in 0..CROWD_SLOT_COUNT {
                let word = match (i + seed) % 4 {
                    0 => 0xffff_ffff,
                    1 => 0x8000_0000,
                    2 => 0x0000_0000,
                    _ => fakes::mix(((seed as u64) << 32) ^ i as u64) as u32,
                };
                put32(c, MAN_REMALL + CROWD_SLOTS + 4 * i, word);
            }
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_REMALL as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- CrowdMan2d_RemoveByType. -------------------------------------------------------------
    // Branches: empty slot, occupied with a different low byte, occupied with the matching low
    // byte (only when the 64-bit kind argument has no high bits); kind with high bits nonzero
    // never matches; slot index and full self forwarded to ClearSlot.

    pair_void!(new_crowd_man2d_remove_by_type, a_crowd_man2d_remove_by_type);

    #[test]
    fn crowd_man2d_remove_by_type_boundary() {
        fakes::boundary(new_crowd_man2d_remove_by_type, 48, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_9408);
            fill(c, &mut r, MAN_REMTYPE, 0x220 / 4);
            let kind_low = (seed % 5) as u32;
            let kind_high = match seed % 3 {
                0 => 0u64,
                1 => 0x1_0000_0000,
                _ => 0xdead_beef_0000_0000,
            };
            for i in 0..CROWD_SLOT_COUNT {
                let word = if (i + seed) % 4 == 0 {
                    0xffff_ffff
                } else {
                    let ty = ((i + seed) % 6) as u32;
                    ((i as u32).wrapping_mul(0x0101_0101) & 0xffff_ff00) | ty
                };
                put32(c, MAN_REMTYPE + CROWD_SLOTS + 4 * i, word);
            }
            let hi = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_REMTYPE as u64;
            c.g[A1][0] = kind_high | kind_low as u64;
        });
    }

    // --- CrowdMan2d_Clear. --------------------------------------------------------------------
    // Branches: none; RemoveAll then Reset with the whole self (high bits preserved in the calls).

    pair_void!(new_crowd_man2d_clear, a_crowd_man2d_clear);

    #[test]
    fn crowd_man2d_clear_boundary() {
        fakes::boundary(new_crowd_man2d_clear, 16, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_9498);
            fill(c, &mut r, MAN_CLEAR, 0x40 / 4);
            let hi = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_CLEAR as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- CrowdMan2d_Update. -------------------------------------------------------------------
    // Branches: anim pointer changed by the update callee (re-read before reading +0x10) or
    // unchanged; each of the 40 sprite lifetimes positive (decremented), zero and negative
    // (skipped); SpawnSprites called with the full self; event check not due.

    pair_void!(new_crowd_man2d_update, a_crowd_man2d_update);

    #[test]
    fn crowd_man2d_update_boundary() {
        fakes::boundary(new_crowd_man2d_update, 32, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_94c8);
            fill(c, &mut r, MAN_UPDATE, 0x2740 / 4);
            fill(c, &mut r, ANIM_A, 0x20 / 4);
            fill(c, &mut r, ANIM_B, 0x20 / 4);
            put32(c, MAN_UPDATE + CROWD_ANIM, ANIM_A);
            put32(c, ANIM_A + 0x10, r.next_u32());
            put32(c, ANIM_B + 0x10, r.next_u32());
            put32(c, CFG_MUT_ADDR, 0);
            if seed % 2 == 0 {
                put32(c, CFG_MUT_ADDR, MAN_UPDATE + CROWD_ANIM);
                put32(c, CFG_MUT_VAL, ANIM_B);
            }
            for i in 0..40u32 {
                let v = match (i + seed as u32) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    4 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(
                    c,
                    MAN_UPDATE + CROWD_RING_LIFETIME + i * CROWD_RING_STRIDE,
                    v,
                );
            }
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_UPDATE as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    /// Typed only: a second takes an emitter's timer down by 60 * 4 at any rate, and a flash lives
    /// three frames of 60 Hz.
    #[test]
    fn crowd_man2d_flashes_follow_the_rate() {
        for hz in [60u32, 120, 240] {
            let mut c = crate::difftest::fresh();
            machine(&mut c, 0, 0x0022_9530);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            put32(&mut c, MAN_SPAWN + CROWD_ANIM, ANIM_SPAWN);
            put32(&mut c, GAME_GP.wrapping_add(0x410), AUDIO_SPAWN);
            for i in 0..CROWD_SLOT_COUNT {
                put32(&mut c, MAN_SPAWN + CROWD_SLOTS + 4 * i, 0xffff_ffff);
            }
            put32(&mut c, MAN_SPAWN + CROWD_SLOTS, 1);
            put32(&mut c, MAN_SPAWN + CROWD_EMITTER_TIMER, 1000);
            put32(&mut c, MAN_SPAWN + CROWD_SLOTS + 4, 2);
            let second = MAN_SPAWN + CROWD_EMITTER_STRIDE + CROWD_EMITTER_TIMER;
            put32(&mut c, second, 1);
            for _ in 0..hz {
                crowd_man2d_spawn_sprites(&mut c, MAN_SPAWN as u64).unwrap();
            }
            let left = c.read_object::<CrowdMan2d, _>(MAN_SPAWN, |m| {
                m.emitters[0][CrowdMan2d::EMITTER_TIMER]
            });
            assert_eq!(left, 1000 - 60 * 4, "{hz} Hz");
            let life = c.bus.read32(MAN_SPAWN + CROWD_RING_LIFETIME);
            assert_eq!(life, 3 * hz / 60, "{hz} Hz");
        }
    }

    // --- CrowdMan2d_SpawnSprites. -------------------------------------------------------------
    // Branches: reaction raw >=0 / negative (64-bit abs), same as previous (skip update) /
    // changed, changed value >0 / <=0, free slot vs occupied, timer still >0 vs expired, spawn
    // (two randoms, VU vector arithmetic, AddSprite, third random and 300..599 reload); 128
    // emitter loop; event check not due. The installed AddSprite writes the manager ring,
    // so its RAM is compared.

    pair_void!(new_spawn_sprites, a_crowd_man2d_spawn_sprites);

    #[test]
    fn crowd_man2d_spawn_sprites_boundary() {
        fakes::boundary(new_spawn_sprites, 64, &|c, seed| {
            let mut r = machine(c, seed, 0x0022_9530);
            fill(c, &mut r, MAN_SPAWN, 0x2740 / 4);
            put32(c, MAN_SPAWN + CROWD_ANIM, ANIM_SPAWN);
            put32(c, MAN_SPAWN + CROWD_RING_COUNT, (seed % 40) as u32);
            let raw = match seed % 8 {
                0 => 0u64,
                1 => 0x1_0000_0000,
                2 => 0xffff_ffff_ffff_fffb, // -5
                3 => 0xffff_ffff_8000_0000,
                4 => 0x0000_0001_0000_0005,
                5 => 0x7fff_ffff,
                6 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET_AUDIO, raw);
            let mag = if (raw as i64) >= 0 {
                raw
            } else {
                sx(0u32.wrapping_sub(raw as u32))
            };
            let prev_word = match seed % 5 {
                0 => 0u32,
                1 => mag as u32,
                2 => 0xffff_ffff,
                3 => 5,
                _ => r.next_u32(),
            };
            put32(c, MAN_SPAWN + CROWD_REACTION, prev_word);
            put32(c, GAME_GP.wrapping_add(0x410), AUDIO_SPAWN);
            for i in 0..CROWD_SLOT_COUNT {
                let active = (i % 7) == (seed % 7) as u32 % 7;
                put32(
                    c,
                    MAN_SPAWN + CROWD_SLOTS + 4 * i,
                    if active { i + 1 } else { 0xffff_ffff },
                );
                let em = MAN_SPAWN + i * CROWD_EMITTER_STRIDE;
                for k in 0..4u32 {
                    put32(c, em + CROWD_EMITTER_POS + 4 * k, r.edge_f32());
                    put32(c, em + CROWD_EMITTER_DX + 4 * k, r.edge_f32());
                    put32(c, em + CROWD_EMITTER_DY + 4 * k, r.edge_f32());
                }
                let timer = match (i + seed as u32) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 1000,
                    _ => 0xffff_ffff,
                };
                put32(c, em + CROWD_EMITTER_TIMER, timer);
            }
            put32(c, CFG_RAND_SALT, fakes::mix(seed as u64) as u32);
            let seq = [
                0u32, 1, 0x7fffff, 0x800000, 0x123456, 0xabcdef, 0x7fffffff, 0x80000000,
            ];
            for (i, v) in seq.iter().enumerate() {
                put32(c, CFG_RAND_SEQ + 4 * i as u32, *v);
            }
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_SPAWN as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- CrowdMan2d_AddSprite. ----------------------------------------------------------------
    // Branches: no data branches; signed div-by-40 count wrap with counts 0, 1, 38, 39,
    // 0xffffffff, 0x80000000, 0x7fffffff and random; sprite quad aligned down to 16 and value
    // low word stored; whole 64-bit arguments.

    pair_result!(new_add_sprite, a_crowd_man_2d_add_sprite);

    #[test]
    fn crowd_man2d_add_sprite_boundary() {
        fakes::boundary_mapped(
            new_add_sprite,
            48,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_9738);
                fill(c, &mut r, MAN_ADDSPR, 0x2800 / 4);
                fill(c, &mut r, SPRITE, 0x20 / 4);
                let counts = [
                    0u32,
                    1,
                    38,
                    39,
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    r.next_u32() & 0x3f,
                ];
                put32(
                    c,
                    MAN_ADDSPR + CROWD_RING_COUNT,
                    counts[(seed % counts.len() as u32) as usize],
                );
                let value = match seed % 4 {
                    0 => 0u64,
                    1 => 0x1_0000_0000,
                    2 => 0xdead_beef_1234_5678,
                    _ => full64(&mut r),
                };
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | MAN_ADDSPR as u64;
                c.g[A1][0] = hi | SPRITE as u64;
                c.g[A2][0] = value;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdMan2d_Add. ----------------------------------------------------------------------
    // Branches: free slot at varied indices / all slots occupied (no call); mode argument with
    // zero, small and high-bit values; event unwind path kept (not due at 60 Hz; resumable via
    // Cpu::state at 0x2297a8). The init-slot call gets full self, index and whole mode.

    pair_void!(new_crowd_man2d_add, a_crowd_man2d_add);

    #[test]
    fn crowd_man2d_add_boundary() {
        fakes::boundary(new_crowd_man2d_add, 40, &|c, seed| {
            let mut r = machine(c, seed, CROWD_ADD_ENTRY);
            fill(c, &mut r, MAN_ADD, 0x220 / 4);
            for i in 0..64u32 {
                put32(c, MAN_ADD + CROWD_SLOTS + 4 * i, 0x1111_0000 | i);
            }
            if seed % 5 != 0 {
                let free = (seed * 7) % 64;
                put32(c, MAN_ADD + CROWD_SLOTS + 4 * free, 0xffff_ffff);
            }
            let mode = match seed % 5 {
                0 => 0u64,
                1 => 7,
                2 => 0x1_0000_0007,
                3 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | MAN_ADD as u64;
            c.g[A1][0] = mode;
        });
    }

    // --- CrowdMan2d_ClearSlot. ----------------------------------------------------------------
    // Branches: none; 32-bit slot/index address arithmetic with low words of both arguments
    // (high bits ignored) and all-ones stored.

    pair_void!(new_clear_slot, a_crowd_man2d_clear_slot);

    #[test]
    fn crowd_man2d_clear_slot_boundary() {
        fakes::boundary_mapped(
            new_clear_slot,
            32,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_9b90);
                fill(c, &mut r, MAN_CLRSLOT, 0x220 / 4);
                let slot = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x7f,
                    _ => 3,
                };
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | MAN_CLRSLOT as u64;
                c.g[A1][0] = hi | slot;
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Nash_EmptyHook. ----------------------------------------------------------------------
    // Branches: none; makes no calls and touches no guest memory.

    pair_void!(new_nash_empty_hook, a_nash_empty_hook);

    #[test]
    fn nash_empty_hook_boundary() {
        fakes::boundary_mapped(
            new_nash_empty_hook,
            16,
            &|c, seed| {
                let _ = machine(c, seed, 0x0022_9f80);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Vu0_UploadOccluder. ------------------------------------------------------------------
    // Branches: none; VF1..VF5 loaded from vector/matrix and stored to five VU0 data quads at
    // VI1 = index*5+0x50 (post-incrementing VI1). The wrappers snapshot the whole VU0 data
    // memory, all VF registers and all VI registers into fixture RAM for comparison.

    fn new_vu0_upload(c: &mut Cpu) {
        a_vu0_upload_occluder(c);
        snapshot_vu(c, VU_SNAP_OC);
    }

    #[test]
    fn vu0_upload_occluder_boundary() {
        fakes::boundary_mapped(
            new_vu0_upload,
            24,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_9f88);
                fill(c, &mut r, V_OC, 0x20 / 4);
                fill(c, &mut r, M_OC, 0x50 / 4);
                let index = (seed % 8) as u64;
                for k in 0..32u32 {
                    put32(
                        c,
                        VU_SNAP_OC + k * 4,
                        fakes::mix(((seed as u64) << 32) ^ k as u64) as u32,
                    );
                }
                {
                    for (i, b) in c.bus.vu0_data.iter_mut().enumerate() {
                        *b = (i as u8).wrapping_mul(37).wrapping_add(seed as u8);
                    }
                    let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
                    for reg in 1..32usize {
                        m.hw.vu0.vf[reg] = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                    }
                    for reg in 1..16usize {
                        m.hw.vu0.vi[reg] = (r.next_u32() & 0xffff) as u16;
                    }
                }
                c.g[A0][0] = index;
                c.g[A1][0] = (if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | V_OC as u64;
                c.g[A2][0] = (if seed % 3 == 0 { 0x1_0000_0000u64 } else { 0 }) | M_OC as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn write_class_tables(c: &mut Cpu) {
        for (i, w) in INSTANCE_TABLE_WORDS.iter().enumerate() {
            put32(c, 0x0047_b340 + 4 * i as u32, *w);
        }
        for (i, w) in PATCH_TABLE_WORDS.iter().enumerate() {
            put32(c, 0x0047_b360 + 4 * i as u32, *w);
        }
    }

    /// The state of a classify call: a view with occluders, `vi1` as the answer
    /// of the item before it, and the item.
    fn seed_class_vu(c: &mut Cpu, r: &mut Rng, vi1: u32, bounds: u32, sphere: u32) {
        scene::install(c, r);
        c.vu0().write_ctrl(1, vi1);
        scene::put_item(c, r, bounds, sphere);
    }

    /// The answer, and VU0's data, which holds the matrices and planes of the next pass.
    fn snapshot_class(c: &mut Cpu) {
        snapshot_vu_data(c, VU_SNAP_CLASS);
        scene::record(c, VU_SNAP_CLASS + 0x1000);
    }

    // --- Nash_ClassifyInstance. ---------------------------------------------------------------
    // Branches: null node (VI1 >=5 and handles 0/1/2/3/4), type mismatch, slot byte 0xff,
    // slot word !=6, handle word !=3, valid classify with old head null/nonzero for list A and
    // list B and no-op handles, items on every side of both volumes and of the occluders.
    // Wrappers snapshot the answer and VU0's data into fixture RAM.

    fn new_classify_instance(c: &mut Cpu) {
        a_nash_classify_instance(c);
        snapshot_class(c);
    }

    #[test]
    fn nash_classify_instance_boundary() {
        fakes::boundary_mapped(
            new_classify_instance,
            384,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_9fc8);
                let case = seed % 16;
                write_class_tables(c);
                fill(c, &mut r, CELL_I, 0x8000 / 4);
                fill(c, &mut r, NODE_I, 0x200 / 4);
                fill(c, &mut r, HEAP_I, 0x4000 / 4);
                put32(c, CELL_I + NASH_SECTION_HOLDER, HOLDER_I);
                put32(c, HOLDER_I, HEAP_I);
                hold_live::<World>(c, HOLDER_I);
                let mut vi1 = 7u32;
                let mut node_nonnull = false;
                let mut type_word = 3u32;
                let mut slot_byte = 1u8;
                let mut slot_word = 6u32;
                let mut handle: i16 = 0;
                let mut handle_word = 3u32;
                let mut head = 0u32;
                let mut count_a = 0u32;
                let mut count_b = 0u32;
                match case {
                    0 => vi1 = 7,
                    1 => {
                        vi1 = 2;
                        head = 0x1111_2222;
                        count_a = 1;
                        count_b = 2;
                    }
                    2 => {
                        vi1 = 0;
                        head = 0x1111_2222;
                        count_a = 2;
                    }
                    3 => {
                        vi1 = 4;
                        head = 0x1111_2222;
                        count_b = 3;
                    }
                    4 => {
                        vi1 = 3;
                        head = 0;
                        count_a = 1;
                    }
                    5 => {
                        node_nonnull = true;
                        type_word = 2;
                    }
                    6 => {
                        node_nonnull = true;
                        slot_byte = 0xff;
                        vi1 = 1;
                    }
                    7 => {
                        node_nonnull = true;
                        slot_word = 5;
                    }
                    8 => {
                        node_nonnull = true;
                        handle = 1;
                        handle_word = 0;
                    }
                    9 => {
                        node_nonnull = true;
                        handle = -1;
                        vi1 = 5;
                    }
                    10 => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 0;
                        head = 0;
                        count_a = 2;
                    }
                    11 => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 3;
                        head = 0x2222_3333;
                        count_a = 1;
                    }
                    12 => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 1;
                        head = 0;
                    }
                    13 => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 4;
                        head = 0x3333_4444;
                        count_b = 2;
                    }
                    14 => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 4;
                        head = 0;
                    }
                    _ => {
                        node_nonnull = true;
                        handle = 0;
                        vi1 = 2;
                        head = 0;
                    }
                }
                if slot_byte != 0xff {
                    let slot_addr = HEAP_I
                        .wrapping_add((slot_byte as u32).wrapping_shl(3))
                        .wrapping_add(SECTION_STATE);
                    put32(c, slot_addr, slot_word);
                }
                let h_addr = HEAP_I
                    .wrapping_add((handle as i32 as u32).wrapping_mul(LOGICAL_STRIDE))
                    .wrapping_add(LOGICAL_STATE);
                put32(c, h_addr, handle_word);
                put32(c, NODE_I + nash_culling::KIND, type_word);
                c.bus.write8(NODE_I + INSTANCE_SECTION, slot_byte);
                c.bus.write16(NODE_I + INSTANCE_LOGICAL, handle as u16);
                put32(c, CELL_I + INSTANCE_LISTS.pending, head);
                put32(c, CELL_I + INSTANCE_LISTS.whole, count_a);
                put32(c, CELL_I + INSTANCE_LISTS.clipped, count_b);
                let node_full = if node_nonnull {
                    (if seed % 5 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0
                    }) | NODE_I as u64
                } else {
                    0
                };
                let cell_full = (if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | CELL_I as u64;
                let frustum_full = (if seed % 6 == 0 { 0x1_0000_0000u64 } else { 0 })
                    | if seed % 5 < 2 {
                        0
                    } else {
                        (r.next_u32() & 0xffff) as u64
                    };
                seed_class_vu(
                    c,
                    &mut r,
                    vi1,
                    NODE_I + NASH_INSTANCE_BOX,
                    NODE_I + NASH_INSTANCE_SPHERE,
                );
                c.g[A0][0] = cell_full;
                c.g[A1][0] = node_full;
                c.g[A2][0] = frustum_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Nash_ClassifyPatch. ------------------------------------------------------------------
    // Branches: null node (VI1 >=5 and 0..4), negative handle, slot word !=6, handle word !=3,
    // valid classify with old head null/nonzero for list A/B and no-op handles, items as for the
    // instances. Wrappers snapshot the answer and VU0's data.

    fn new_classify_patch(c: &mut Cpu) {
        a_nash_classify_patch(c);
        snapshot_class(c);
    }

    #[test]
    fn nash_classify_patch_boundary() {
        fakes::boundary_mapped(
            new_classify_patch,
            384,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_a128);
                let case = seed % 16;
                write_class_tables(c);
                fill(c, &mut r, CELL_P, 0x8000 / 4);
                fill(c, &mut r, NODE_P, 0x200 / 4);
                fill(c, &mut r, HEAP_P, 0x4000 / 4);
                put32(c, CELL_P + NASH_SECTION_HOLDER, HOLDER_P);
                put32(c, HOLDER_P, HEAP_P);
                hold_live::<World>(c, HOLDER_P);
                let mut vi1 = 7u32;
                let mut node_nonnull = false;
                let slot_byte = 1u8;
                let mut slot_word = 6u32;
                let mut handle: i16 = 0;
                let mut handle_word = 3u32;
                let mut head = 0u32;
                let mut count_a = 0u32;
                let mut count_b = 0u32;
                match case {
                    0 => vi1 = 7,
                    1 => {
                        vi1 = 2;
                        head = 0x1111_2222;
                        count_a = 1;
                        count_b = 2;
                    }
                    2 => {
                        vi1 = 0;
                        head = 0x1111_2222;
                        count_a = 2;
                    }
                    3 => {
                        vi1 = 4;
                        head = 0x1111_2222;
                        count_b = 3;
                    }
                    4 => {
                        vi1 = 3;
                        head = 0;
                        count_a = 1;
                    }
                    5 => {
                        node_nonnull = true;
                        handle = -1;
                    }
                    6 => {
                        node_nonnull = true;
                        slot_word = 5;
                    }
                    7 => {
                        node_nonnull = true;
                        handle = 1;
                        handle_word = 0;
                    }
                    8 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 5;
                    }
                    9 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 0;
                        head = 0;
                    }
                    10 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 3;
                        head = 0x2222_3333;
                        count_a = 1;
                    }
                    11 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 1;
                        head = 0x2222_3333;
                    }
                    12 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 4;
                        head = 0;
                    }
                    13 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 4;
                        head = 0x3333_4444;
                        count_b = 2;
                    }
                    14 => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 2;
                        head = 0;
                    }
                    _ => {
                        node_nonnull = true;
                        handle = 1;
                        vi1 = 2;
                        head = 0;
                    }
                }
                if !(node_nonnull && handle < 0) {
                    let slot_addr = HEAP_P
                        .wrapping_add((slot_byte as u32).wrapping_shl(3))
                        .wrapping_add(SECTION_STATE);
                    put32(c, slot_addr, slot_word);
                    let h_addr = HEAP_P
                        .wrapping_add((handle as i32 as u32).wrapping_mul(LOGICAL_STRIDE))
                        .wrapping_add(LOGICAL_STATE);
                    put32(c, h_addr, handle_word);
                }
                c.bus.write8(NODE_P + PATCH_SECTION, slot_byte);
                c.bus.write16(NODE_P + PATCH_LOGICAL, handle as u16);
                put32(c, CELL_P + PATCH_LISTS.pending, head);
                put32(c, CELL_P + PATCH_LISTS.whole, count_a);
                put32(c, CELL_P + PATCH_LISTS.clipped, count_b);
                let node_full = if node_nonnull {
                    (if seed % 5 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0
                    }) | NODE_P as u64
                } else {
                    0
                };
                let cell_full = (if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | CELL_P as u64;
                let frustum_full = (if seed % 6 == 0 { 0x1_0000_0000u64 } else { 0 })
                    | if seed % 5 < 2 {
                        0
                    } else {
                        (r.next_u32() & 0xffff) as u64
                    };
                seed_class_vu(
                    c,
                    &mut r,
                    vi1,
                    NODE_P + NASH_PATCH_BOX,
                    NODE_P + PATCH_SPHERE,
                );
                c.g[A0][0] = cell_full;
                c.g[A1][0] = node_full;
                c.g[A2][0] = frustum_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdMan2d_LoadState (0x00229e58). ---------------------------------------------------
    // Branches: the stream read writes no ids (all -1: no InitSlot call), a few ids, all 128
    // ids (the loop runs to the end), ids mixing 0, positive and `-1` entries; whole `self`
    // and `state` lanes with high words; the state's v-table delta 0, 4, negative. RemoveAll and
    // Reset are fakes (their own boundary tests cover them); InitSlot is the fake above.

    const MAN_LOADSTATE: u32 = FIX + 0x10000;
    const STATE_LOADSTATE: u32 = FIX + 0x10400;
    const STATE_VT: u32 = FIX + 0x10500;
    const IDS_CFG: u32 = FIX + 0x10600;

    fn fake_load_remove_all(c: &mut Cpu) {
        if c.bus.read32(IDS_CFG + 0x400) == 0 {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_load_reset(c: &mut Cpu) {
        if c.bus.read32(IDS_CFG + 0x400) == 0 {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn arm_load_state() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0022_9398, fake_load_remove_all);
            hook(0x0022_92e0, fake_load_reset);
        });
    }

    /// The state's virtual stream read (`FAKE`): writes the fixture's ids through `a1`.
    fn load_state_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == fakes::FAKE {
            let dst = r[2] as u32;
            for i in 0..128u32 {
                let v = c.bus.read32(IDS_CFG + 4 * i);
                if v != 0xdead_dead {
                    c.bus.write32(dst + 4 * i, v);
                }
            }
        }
        fakes::Map::Keep
    }

    #[test]
    fn crowd_man2d_load_state_boundary() {
        fakes::boundary_mapped(
            a_crowd_man2d_load_state,
            48,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0022_9e58);
                arm_load_state();
                put32(c, IDS_CFG + 0x400, 1);
                fill(c, &mut r, MAN_LOADSTATE, 0x100 / 4);
                put32(c, STATE_LOADSTATE, STATE_VT);
                let delta = [0u16, 4, 0xfffc, 8][(seed / 3 % 4) as usize];
                c.bus.write16(STATE_VT + 0x10, delta);
                put32(c, STATE_VT + 0x14, fakes::FAKE);
                for i in 0..128u32 {
                    let v = match seed % 6 {
                        0 => 0xdead_dead,
                        1 => {
                            if i == 5 || i == 127 {
                                i + 1
                            } else {
                                0xdead_dead
                            }
                        }
                        2 => i,
                        3 => {
                            if i % 3 == 0 {
                                0xffff_ffff
                            } else {
                                i * 7
                            }
                        }
                        4 => 0xffff_ffff,
                        _ => {
                            if i & 1 == 0 {
                                0x8000_0000 | i
                            } else {
                                0xdead_dead
                            }
                        }
                    };
                    put32(c, IDS_CFG + 4 * i, v);
                }
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | MAN_LOADSTATE as u64;
                c.g[A1][0] = hi | STATE_LOADSTATE as u64;
            },
            load_state_map,
            &[],
        );
    }
}
