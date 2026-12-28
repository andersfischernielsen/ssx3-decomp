//! n19 writer 9: the multiplayer progress meter (`cOVStateHUD1P_DrawProgressMeterMP`), the lens
//! splash manager's update and render (`cSplashManager_Update`, `cSplashManager_Render`) and the
//! boot movies update (`ssx_BootMoviesUpdate`, left legacy: its tested candidate lives in
//! `crate::fereal` and is held on dropped argument lanes).
//!
//! `cSplashManager_Render` takes the viewport origin from the graphics manager's owned-result
//! core (`ps2_graphics_man_get_viewport_value`, needs the `ssx3-game-render` dependency), no guest
//! out-rect.
//!
//! Persistent guest layouts (the HUD state, the splash manager, the graphics manager's render
//! state stack, the rider list, the course markers and the static icon/racer tables) keep their
//! addresses and field offsets and are reached through named offsets; every temporary is a Rust
//! local. Calls into code that is not typed here stay address bridges that prepare the argument
//! lanes the old body defined. The vertex arrays and the screen-origin/camera buffer are read-only
//! scratch lent to a single call (below the stack pointer for the duration of that call); nothing
//! of the state lives in the guest stack across calls. Nothing here charges cycles, opens guest
//! stack frames or services kernel objects.
//!
//! Entries that stay legacy, with the exact reason, are listed in
//! `target/gate/native/n19/festatesskip_9/report.txt`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::festatesmisc_5::{meter, meter_f, meter_last_rider, set_meter_last_rider, tex_rect};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::splash::{
    MAX_ELEMENTS, SplashManager, read_crystal, read_drop, read_splash, with_crystal, with_drop,
    with_splash,
};
use ssx3_game_base::view_man::{current_view, view_camera, view_count};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// A typed word of the game module at `module` (sign-extended, as `lw` would give it).
fn game_module_word(c: &mut Cpu, module: u64, f: impl FnOnce(&GameModule) -> u32) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, f))
}

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lwc1 base+field`.
fn fl(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lw(at(base, field)) as u32)
}

/// `swc1 base+field`.
fn fw(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), value.0 as u64);
}

/// `gp + offset` (a global's address).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// `lwc1 gp+offset`.
fn gpf(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Runs `f` with `bytes` of scratch below the stack pointer (a callee's pointer argument needs
/// guest memory; nothing of the state lives there) and restores the stack pointer afterwards.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[ssx3_ee_rt::cpu::reg::SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[ssx3_ee_rt::cpu::reg::SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::SP][0] = stack;
    }
    result
}

/// Eight bytes at `address` as `ldl`/`ldr` (an unaligned doubleword) read them.
fn load64(c: &mut Cpu, address: u32) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= c.lbu(address.wrapping_add(i)) << (8 * i);
    }
    value
}

/// Eight bytes at `address` as `sdl`/`sdr` (an unaligned doubleword) write them.
fn store64(c: &mut Cpu, address: u32, value: u64) {
    for i in 0..8 {
        c.sb(address.wrapping_add(i), value >> (8 * i));
    }
}

/// Copy a 20-byte render-state record (two unaligned doublewords and a word).
fn copy_record(c: &mut Cpu, src: u32, dst: u32) {
    let first = load64(c, src);
    let second = load64(c, src.wrapping_add(8));
    let tail = c.lw(src.wrapping_add(0x10));
    store64(c, dst, first);
    store64(c, dst.wrapping_add(8), second);
    c.sw(dst.wrapping_add(0x10), tail);
}

/// The graphics manager's vtable pointer field and its current render-state pointer.
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_STATE: u32 = 0xe84;
/// The default render-state record in the game image.
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;

/// Calls virtual slot `slot` (byte offset) of `renderer`'s vtable (`table = *(renderer + 0x10d8)`),
/// with `args` after `this`; the receiver is `renderer + delta`. The table pointer, delta and
/// target are read in that order.
fn renderer_call(c: &mut Cpu, renderer: u64, slot: u32, args: &[u64]) -> R<u64> {
    let table = rd(c, renderer, RENDERER_VTABLE) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = rd(c, table as u64, slot + 4) as u32;
    let receiver = sx((renderer as u32).wrapping_add(delta as u32));
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..1 + args.len()].copy_from_slice(args);
    call(c, target, &full[..1 + args.len()])
}

/// Pushes a render-state record (copy the current record, advance the pointer, copy the default
/// template, apply the old body's bit masks).
fn push_state_render(c: &mut Cpu, renderer: u64) {
    let ptr = rd(c, renderer, RENDERER_STATE);
    let next = sx((ptr as u32).wrapping_add(0x14));
    copy_record(c, ptr as u32, next as u32);
    wr(c, renderer, RENDERER_STATE, next);
    copy_record(c, DEFAULT_RENDER_STATE, next as u32);
    let masks = |c: &mut Cpu, field: u32, mask: u32, or: u32| {
        let p = rd(c, renderer, RENDERER_STATE);
        let w = c.lw(at(p, field)) as u32;
        c.sw(at(p, field), ((w & mask) | or) as u64);
    };
    masks(c, 8, 0xffff_fc1f, 0x100);
    masks(c, 4, 0xfe7f_ffff, 0x0100_0000);
    masks(c, 4, 0xffcf_ffff, 0);
    masks(c, 4, 0xfff0_0fff, 0);
    masks(c, 4, 0xffff_fffc, 0);
    masks(c, 8, 0xe000_03ff, 0);
    masks(c, 4, 0xffbf_ffff, 0x0040_0000);
}

/// Pushes the progress meter's render-state record (the same copy/template with its four masks).
fn push_state_mp(c: &mut Cpu) {
    let renderer = gpw(c, -0x854);
    let ptr = rd(c, renderer, RENDERER_STATE);
    let next = sx((ptr as u32).wrapping_add(0x14));
    copy_record(c, ptr as u32, next as u32);
    wr(c, renderer, RENDERER_STATE, next);
    let renderer = gpw(c, -0x854);
    let next = rd(c, renderer, RENDERER_STATE);
    copy_record(c, DEFAULT_RENDER_STATE, next as u32);
    let renderer = gpw(c, -0x854);
    let masks = |c: &mut Cpu, field: u32, mask: u32, or: u32| {
        let p = rd(c, renderer, RENDERER_STATE);
        let w = c.lw(at(p, field)) as u32;
        c.sw(at(p, field), ((w & mask) | or) as u64);
    };
    masks(c, 4, 0xfe7f_ffff, 0x0100_0000);
    masks(c, 4, 0xffcf_ffff, 0);
    masks(c, 4, 0xfff0_0fff, 0x0001_4000);
    masks(c, 4, 0xffff_ff83, 0x14);
}

// ---------------------------------------------------------------------------------------------
// cSplashManager_Update (0x002f39e0, seg_1F1548).

/// `cSplashManager`'s vtable word (the cObjNode words stay guest).
mod sp {
    pub const VTABLE: u32 = 0x0c;
}

const SPLASH_UPDATE_DROP: u32 = 0x002f_2810;
const SPLASH_UPDATE_CRYSTAL: u32 = 0x002f_3030;
const SPLASH_ADD_DROP: u32 = 0x002f_37a8;
const SPLASH_EMIT_PENDING: u32 = 0x002f_3810;
const SPLASH_RAND_NEXT_MAIN: u32 = 0x0031_77f0;
const SPLASH_RENDER_DROP: u32 = 0x002f_2c30;
const SPLASH_RENDER_CRYSTAL: u32 = 0x002f_3418;
const SPLASH_UPDATE: u32 = 0x002f_39e0;
const SPLASH_RENDER: u32 = 0x002f_3e28;

/// Whether element index `i` is inside the 30-element lists; past them the machine halts (the
/// debug menu's NumDrops and NumIceCrystals could raise the original past the arrays).
fn element_ok(c: &mut Cpu, entry: u32, what: &str, i: u32) -> bool {
    if i < MAX_ELEMENTS {
        return true;
    }
    (c.hooks.fatal)(c, entry, &format!("{what}: element {i} of {MAX_ELEMENTS}"));
    false
}

/// A four-lane vector with the bits of four typed floats.
fn vec4_of(lanes: [f32; 4]) -> Vec4 {
    Vec4::from_bits(lanes.iter().enumerate().fold(0u128, |bits, (i, v)| {
        bits | u128::from(v.to_bits()) << (32 * i)
    }))
}

/// `cSplashManager_Update` (0x2f39e0): the lens splash effect of one view. Measures the camera
/// speed from its displacement since the last tick (a jump of more than 1000 resets the effect
/// through the virtual at `+0x70`), emits the pending snow splats, updates the drops
/// (swap-removing dead ones), rolls the chance that one random crystal drips (adds a drop, at
/// most `gp+0x117c` per crystal), and updates the crystals (swap-removing dead ones).
///
/// Tick rate: the speed is scaled by `rate/60` above 60 Hz and the drip chance is rolled once per
/// 60 Hz frame of this manager; both are unchanged at 60. Returns the `v0` the old body leaves
/// (0 on the early exits and the normal end, the crystal count on the no-crystal exit).
///
/// The manager's head and its elements are typed (`ssx3_game_base::splash`); the swap-removes are
/// record copies. A count past the 30-element lists halts.
pub fn splash_update(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    if gpw(c, 0x115c) == 0 {
        return Ok(0);
    }
    let app = gpw(c, -0x848);
    let (view, have_camera) = read_splash(c, base, |m| (sx(m.view), m.camera_valid));
    let manager = rd(c, app, 0x84);
    let list = game_module_word(c, manager, |g| g.view_man) as u32;
    // The view manager's `m_uiNumView` and `PlayerCamera[view]` (typed; a view past the two
    // cameras reads the neighbouring word, as the old body).
    let count = sx(view_count(c, list));
    if view >= count {
        return Ok(0);
    }
    let camera = view_camera(c, list, view as u32);
    let eye = c.read_object::<GameCamera, _>(camera, |g| g.eye);
    let camera_pos = vec4_of(eye.map(f32::from_bits));
    if have_camera == 0 {
        with_splash(c, base, |m| {
            m.camera_speed = 0.0;
            m.camera_valid = 1;
        });
    } else {
        let last = vec4_of(read_splash(c, base, |m| m.last_camera));
        let difference = Vec4 {
            x: camera_pos.x - last.x,
            y: camera_pos.y - last.y,
            z: camera_pos.z - last.z,
            w: camera_pos.w - last.w,
        };
        let squares = Vec4 {
            x: difference.x * difference.x,
            y: difference.y * difference.y,
            z: difference.z * difference.z,
            w: difference.w * difference.w,
        };
        let partial = squares.x + squares.y;
        let partial = VuF32::madd(partial, VuF32::ONE, squares.z);
        let sum = VuF32::madd(partial, VuF32::ONE, squares.w);
        let length = VuF32::sqrt(sum);
        // The VU0 registers the old body leaves behind (a later spill would show them in RAM).
        vu0_scratch::set_vf(c, 3, 0b1111, difference);
        vu0_scratch::set_vf(c, 4, 0b1111, Vec4 { x: sum, ..squares });
        vu0_scratch::set_vf(c, 5, 0b1111, difference);
        vu0_scratch::set_vf(
            c,
            6,
            0b1000,
            Vec4 {
                x: VuF32::ONE,
                ..Vec4::default()
            },
        );
        vu0_scratch::set_acc(
            c,
            0b1000,
            Vec4 {
                x: partial,
                ..Vec4::default()
            },
        );
        vu0_scratch::set_q(c, length);
        let mut rate = gpf(c, -0x3904);
        let hz = ssx3_game_base::tick::rate(c);
        if hz != 60 {
            rate = rate * FpuF32::from_f32(hz as f32 / 60.0);
        }
        let factor = gpf(c, -0x3900);
        let speed = (FpuF32(length.0) * rate) * factor;
        with_splash(c, base, |m| m.camera_speed = f32::from_bits(speed.0));
    }

    // A jump (teleport, camera cut): reset the effect.
    let speed = read_splash(c, base, |m| FpuF32(m.camera_speed.to_bits()));
    if FpuF32(0x447a_0000).lt(speed) {
        let table = rd(c, this, sp::VTABLE);
        let delta = c.lh(at(table, 0x70));
        let target = rd(c, table, 0x74) as u32;
        let receiver = sx(base.wrapping_add(delta as u32));
        call(c, target, &[receiver])?;
        with_splash(c, base, |m| m.camera_speed = 0.0);
    }
    with_splash(c, base, |m| m.last_camera = eye.map(f32::from_bits));

    call(c, SPLASH_EMIT_PENDING, &[this])?;

    // Update the drops (swap-remove dead ones).
    let drop_count = read_splash(c, base, |m| m.drop_count);
    if drop_count > 0 {
        let mut processed = 0i32;
        loop {
            if !element_ok(
                c,
                SPLASH_UPDATE,
                "SplashManager_Update drop",
                processed as u32,
            ) {
                return Ok(0);
            }
            let drop = SplashManager::drop_at(base, processed as u32);
            c.f[12] = read_splash(c, base, |m| m.camera_speed.to_bits());
            call(c, SPLASH_UPDATE_DROP, &[sx(drop)])?;
            if read_drop(c, drop, |d| d.d.active) == 0 {
                let count_now = read_splash(c, base, |m| m.drop_count);
                let last = count_now.wrapping_sub(1) as u32;
                if !element_ok(c, SPLASH_UPDATE, "SplashManager_Update drop", last) {
                    return Ok(0);
                }
                let record = read_drop(c, SplashManager::drop_at(base, last), |d| d.d);
                with_drop(c, drop, |d| d.d = record);
                with_splash(c, base, |m| m.drop_count = count_now.wrapping_sub(1));
            } else {
                processed += 1;
            }
            if processed >= read_splash(c, base, |m| m.drop_count) {
                break;
            }
        }
    }

    // Does a crystal drip this tick?
    let mut drip_index = u64::MAX;
    let key = base.wrapping_add(SplashManager::CRYSTALS);
    if ssx3_game_base::tick::frame60_due(c, key, 0) {
        let first = call(c, SPLASH_RAND_NEXT_MAIN, &[])?;
        let rand_bits = (first as u32 & 0x007f_ffff) | 0x3f80_0000;
        let crystal_count = read_splash(c, base, |m| m.crystal_count);
        let chance = ((FpuF32(rand_bits) - FpuF32::ONE) * FpuF32::from_i32(crystal_count))
            .div(FpuF32::from_i32(gpw(c, 0x1168) as u32 as i32));
        let threshold = gpf(c, 0x1170);
        if abi::c_lt_s(c, chance, threshold) && crystal_count > 0 {
            let second = call(c, SPLASH_RAND_NEXT_MAIN, &[])? as u32;
            let divisor = read_splash(c, base, |m| m.crystal_count) as u32;
            drip_index = match second.checked_rem(divisor) {
                Some(rest) => u64::from(rest),
                None => {
                    let _ = abi::divu(c, second, divisor);
                    c.hi[0]
                }
            };
        }
    }
    let crystal_count = read_splash(c, base, |m| m.crystal_count);
    if crystal_count <= 0 {
        return Ok(sx(crystal_count as u32));
    }

    // Update the crystals (swap-remove dead ones).
    let scale20 = gpf(c, -0x38fc);
    let mut processed = 0i32;
    loop {
        if !element_ok(
            c,
            SPLASH_UPDATE,
            "SplashManager_Update crystal",
            processed as u32,
        ) {
            return Ok(0);
        }
        let crystal = SplashManager::crystal_at(base, processed as u32);
        c.f[12] = read_splash(c, base, |m| m.camera_speed.to_bits());
        call(c, SPLASH_UPDATE_CRYSTAL, &[sx(crystal)])?;
        if read_crystal(c, crystal, |k| k.c.active) == 0 {
            let count = read_splash(c, base, |m| m.crystal_count);
            if !remove_crystal(c, base, processed as u32, count) {
                return Ok(0);
            }
        } else {
            if drip_index == processed as u64 {
                crystal_drip(c, this, crystal, scale20)?;
            }
            processed += 1;
        }
        if processed >= read_splash(c, base, |m| m.crystal_count) {
            break;
        }
    }
    Ok(0)
}

/// The chosen crystal drips: while under the cap (`gp+0x117c`), count the drip and, when both
/// scaled sizes (`size`, times `gp-0x38fc`) exceed `gp+0x11a4`, add a drop at its position
/// (`crystal + 8`) with the two scaled sizes as the range block.
fn crystal_drip(c: &mut Cpu, this: u64, crystal: u32, scale: FpuF32) -> R<()> {
    let drips = read_crystal(c, crystal, |k| k.c.num_spawned);
    let limit = gpw(c, 0x117c);
    if !(i64::from(drips) < limit as i64) {
        return Ok(());
    }
    with_crystal(c, crystal, |k| k.c.num_spawned = drips.wrapping_add(1));
    let size = read_crystal(c, crystal, |k| k.c.size);
    let width = FpuF32(size[0].to_bits()) * scale;
    let height = FpuF32(size[1].to_bits()) * scale;
    let threshold = gpf(c, 0x11a4);
    if !abi::c_lt_s(c, threshold, width) {
        return Ok(());
    }
    if !abi::c_lt_s(c, threshold, height) {
        return Ok(());
    }
    let position = sx(crystal.wrapping_add(8));
    with_stack(c, 0x10, |c, buffer| {
        c.sw(buffer, width.0 as u64);
        c.sw(buffer.wrapping_add(4), height.0 as u64);
        call(c, SPLASH_ADD_DROP, &[this, position, sx(buffer)])
    })?;
    Ok(())
}

/// Moves the last crystal (`count - 1`) into the dead one's slot `index`, a record copy (the
/// source may be the slot itself), and decrements the crystal count. False when the machine
/// halted on an index past the list.
fn remove_crystal(c: &mut Cpu, base: u32, index: u32, count: i32) -> bool {
    let last = count.wrapping_sub(1) as u32;
    if !element_ok(c, SPLASH_UPDATE, "SplashManager_Update crystal", last) {
        return false;
    }
    let record = read_crystal(c, SplashManager::crystal_at(base, last), |k| k.c);
    with_crystal(c, SplashManager::crystal_at(base, index), |k| k.c = record);
    with_splash(c, base, |m| m.crystal_count = count.wrapping_sub(1));
    true
}

// ---------------------------------------------------------------------------------------------
// cSplashManager_Render (0x002f3e28, seg_1F1548).

/// `cSplashManager_Render` (0x2f3e28): draws the snow splashes when splashes are on
/// (`gp+0x115c`, `gp+0x1160`) and the manager belongs to the current view (`this+0x10` against
/// `app->+0x84->+0x84->+0x14`). With `gp+0xa70` set it hands over to its own virtual
/// (`*(this+0xc)` slot `0x70`). Otherwise, through the graphics manager (`gp+0x2a90`) and its
/// display virtuals: PushView (`0xa8`), GetViewport (`0xe0`) into the drop/crystal camera context,
/// 640x480 ortho (`0xd0`), PushMatrix (`0xf8`), LoadMatrix (`0x110`, identity 0x4ff1a0), push the
/// render-state record and apply its masks, render every drop and crystal, pop the record,
/// PopMatrix (`0x100`) and PopView (`0xb0`). Returns the `v0` the old body leaves.
///
/// Typed state (n43): the viewport origin comes from the owned-result core
/// `ssx3_game_render::particle_3::ps2_graphics_man_get_viewport_value` (virtual slot `0xe0` is
/// always that getter, see the comment at the call). The camera pair lent to
/// `splash_render_drop`/`_crystal` stays a lent buffer (their cores take the pointer). The
/// manager's counts are typed; a count past the 30-element lists halts.
pub fn splash_render(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    if gpw(c, 0x115c) == 0 {
        return Ok(0);
    }
    if gpw(c, 0x1160) == 0 {
        return Ok(0);
    }
    let app = gpw(c, -0x848);
    let view = read_splash(c, base, |m| sx(m.view));
    let manager = rd(c, app, 0x84);
    let list = game_module_word(c, manager, |g| g.view_man) as u32;
    let current = sx(current_view(c, list));
    if view != current {
        return Ok(manager);
    }
    let renderer = gpw(c, 0x2a90);
    if gpw(c, 0xa70) != 0 {
        let table = rd(c, this, sp::VTABLE);
        let delta = c.lh(at(table, 0x70));
        let target = rd(c, table, 0x74) as u32;
        let receiver = sx(base.wrapping_add(delta as u32));
        return call(c, target, &[receiver]);
    }
    with_stack(c, 0x20, |c, buffer| {
        renderer_call(c, renderer, 0xa8, &[])?;
        // Virtual slot 0xe0 of the graphics manager is always `PS2GraphicsMan_GetViewport`:
        // 0x376b90 occurs in exactly one vtable entry of the executable (this-adjust 0), and
        // `gp+0x2a90` is the one PS2 graphics manager. So call its owned-result core directly
        // instead of through a guest out-rect.
        let [origin_x, origin_y, _, _] =
            ssx3_game_render::particle_3::ps2_graphics_man_get_viewport_value(c, renderer as u32);
        c.sw(buffer.wrapping_add(0x10), origin_x.0 as u64);
        c.sw(buffer.wrapping_add(0x14), origin_y.0 as u64);
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = 0x4420_0000;
        c.f[15] = 0x43f0_0000;
        c.f[16] = 0;
        c.f[17] = 0x3f80_0000;
        renderer_call(c, renderer, 0xd0, &[])?;
        renderer_call(c, renderer, 0xf8, &[])?;
        renderer_call(c, renderer, 0x110, &[0x004f_f1a0])?;
        push_state_render(c, renderer);
        let camera = sx(buffer.wrapping_add(0x10));
        let drop_count = read_splash(c, base, |m| m.drop_count);
        if drop_count > 0 {
            let mut index = 0i32;
            loop {
                if !element_ok(c, SPLASH_RENDER, "SplashManager_Render drop", index as u32) {
                    return Ok(0);
                }
                let drop = SplashManager::drop_at(base, index as u32);
                call(c, SPLASH_RENDER_DROP, &[sx(drop), camera])?;
                index += 1;
                if index >= read_splash(c, base, |m| m.drop_count) {
                    break;
                }
            }
        }
        let crystal_count = read_splash(c, base, |m| m.crystal_count);
        if crystal_count > 0 {
            let mut index = 0i32;
            loop {
                if !element_ok(
                    c,
                    SPLASH_RENDER,
                    "SplashManager_Render crystal",
                    index as u32,
                ) {
                    return Ok(0);
                }
                let crystal = SplashManager::crystal_at(base, index as u32);
                call(c, SPLASH_RENDER_CRYSTAL, &[sx(crystal), camera])?;
                index += 1;
                if index >= read_splash(c, base, |m| m.crystal_count) {
                    break;
                }
            }
        }
        let ptr = rd(c, renderer, RENDERER_STATE);
        wr(
            c,
            renderer,
            RENDERER_STATE,
            sx((ptr as u32).wrapping_sub(0x14)),
        );
        renderer_call(c, renderer, 0x100, &[])?;
        renderer_call(c, renderer, 0xb0, &[])
    })
}

// ---------------------------------------------------------------------------------------------
// cOVStateHUD1P_DrawProgressMeterMP (0x0020fb40, ovstatetrophy.cpp).

/// Static tables used by the multiplayer progress meter.
const RACER_TABLE: u32 = 0x004c_8bc8;
const ICON_TABLE: u32 = 0x004c_8c58;
const MARKER_ICON_TABLE: u32 = 0x004c_8ca8;
const RACER_ROW: u32 = 0x18;
const RACER_COUNT_MAX: u32 = 6;
const GP_MP_SHOW_FLAG: u32 = 0x0053_08d0;

/// One vertex of the 0x30-byte strip format: u, v, 1.0, padding, four colour words, position.
fn write_vertex(c: &mut Cpu, base: u32, u: FpuF32, v: FpuF32, alpha: u32, x: FpuF32, y: FpuF32) {
    c.sw(base, u.0 as u64);
    c.sw(base.wrapping_add(4), v.0 as u64);
    c.sw(base.wrapping_add(8), FpuF32::ONE.0 as u64);
    c.sw(base.wrapping_add(0x10), 0x80);
    c.sw(base.wrapping_add(0x14), 0x80);
    c.sw(base.wrapping_add(0x18), 0x80);
    c.sw(base.wrapping_add(0x1c), alpha as u64);
    c.sw(base.wrapping_add(0x20), x.0 as u64);
    c.sw(base.wrapping_add(0x24), y.0 as u64);
    c.sw(base.wrapping_add(0x28), 0);
    c.sw(base.wrapping_add(0x2c), FpuF32::ONE.0 as u64);
}

/// A progress-meter strip draw: writes the four vertices into lent scratch, sets the render-state
/// layer bits and texture id, and calls `PS2GraphicsMan::DrawTriStrip` (vtable slot `0x238`).
fn draw_strip(
    c: &mut Cpu,
    vertices: [(FpuF32, FpuF32, u32, FpuF32, FpuF32); 4],
    layer_bits: u32,
    texture_handle: u64,
) -> R<u64> {
    with_stack(c, 0xc0, |c, buffer| {
        for (i, (u, v, alpha, x, y)) in vertices.into_iter().enumerate() {
            write_vertex(c, buffer.wrapping_add(0x30 * i as u32), u, v, alpha, x, y);
        }
        let renderer = gpw(c, -0x854);
        let state = rd(c, renderer, RENDERER_STATE);
        let word = c.lw(at(state, 8)) as u32;
        c.sw(at(state, 8), ((word & 0xffff_fc1f) | layer_bits) as u64);
        let state = rd(c, renderer, RENDERER_STATE);
        c.sh(at(state, 0x10), texture_handle);
        renderer_call(c, renderer, 0x238, &[4, sx(buffer), 0])
    })
}

/// The alpha ramp shared by racer and marker icons: starts at 1.0, fades linearly in the 60-unit
/// margins at either end, and is clamped at 0.
fn icon_alpha(
    top: FpuF32,
    bottom: FpuF32,
    top_margin: FpuF32,
    bottom_margin: FpuF32,
    factor: FpuF32,
) -> FpuF32 {
    let mut alpha = FpuF32::ONE;
    if top.lt(top_margin) {
        alpha = FpuF32::ONE - (top_margin - top) * factor;
    } else if bottom_margin.lt(bottom) {
        alpha = FpuF32::ONE - (bottom - bottom_margin) * factor;
    }
    if alpha.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else {
        alpha
    }
}

/// The alpha byte stored in the fourth colour word (`cvt.w.s` of `alpha * 128.0`).
fn alpha_byte(alpha: FpuF32) -> u32 {
    (alpha * FpuF32(0x4300_0000)).to_i32() as u32
}

/// `cOVStateHUD1P::DrawProgressMeterMP(this, rider, right)` (0x0020fb40): the multiplayer
/// course-progress strip of the 1P HUD. Early outs: HUD-off flag (`gp-0x990`), radar/meter flag
/// (`gp-0x994`), no rider, no course (`gp-0x9a0`). Slews the six racer entries in the table at
/// `0x4c8bc8` towards the player's course distance (clamped +-2000, smoothed by `gp-0x54c4`), then
/// draws the background bar and one icon per visible racer (own/human/AI: layers 0xc/0xd/0xe,
/// icon entries 8/10/9) and per visible course marker (layer 0x160, icon entry 5+type), fading at
/// both ends of the meter. Remembers the player's racer slot at `this+0x34`. Returns the `v0` the
/// old body leaves (the early-out words or the final PopMatrix answer).
pub fn draw_progress_meter_mp(c: &mut Cpu, this: u64, rider: u64, right: u64) -> R<u64> {
    let hidden = gpw(c, -0x990);
    if hidden != 0 {
        return Ok(hidden);
    }
    let enabled = gpw(c, -0x994);
    if enabled == 0 {
        return Ok(0);
    }
    let markers = gpw(c, -0x998);
    if rider == 0 {
        return Ok(markers);
    }
    let course = gpw(c, -0x9a0);
    if course == 0 {
        return Ok(markers);
    }

    // The player's racer slot through the rider's vtable (+0x38 delta, +0x3c getAIIndex).
    let rider_obj = sx((rider as u32).wrapping_add(0x6c0));
    let table = rd(c, rider_obj, 0);
    let delta = c.lh(at(table, 0x38));
    let target = rd(c, table, 0x3c) as u32;
    let receiver = sx((rider_obj as u32).wrapping_add(delta as u32));
    let me = call(c, target, &[receiver])?;

    let world = gpw(c, -0x848);
    let race = rd(c, world, 0x84);
    let ai = c.read_object::<GameModule, _>(race as u32, |g| g.ai);
    let racer_count = sx(c.read_object::<Ai, _>(ai, |a| a.riders_allocated as u32));
    let row_me = sx(RACER_TABLE.wrapping_add((me as u32).wrapping_mul(RACER_ROW)));
    let my_dist = fl(c, row_me, 8);
    let my_pos = fl(c, row_me, 0x0c);

    // Slews the six racer rows.
    let neg2000 = FpuF32(0xc4fa_0000);
    let pos2000 = FpuF32(0x44fa_0000);
    let neg_step = gpf(c, -0x54c8);
    let step = gpf(c, -0x54c4);
    for i in 0..RACER_COUNT_MAX {
        let row = sx(RACER_TABLE.wrapping_add(i.wrapping_mul(RACER_ROW)));
        if meter_last_rider(c, this) != me {
            wr(c, row, 0x14, 0);
        }
        if (i as i64) < (racer_count as i64) {
            let mut value = fl(c, row, 0x0c) - my_pos;
            if value.lt(neg2000) {
                value = neg2000;
            } else if pos2000.lt(value) {
                value = pos2000;
            }
            let valid = c.lw(at(row, 0x14));
            if valid == 0 {
                fw(c, row, 0x10, value);
            } else {
                let old = fl(c, row, 0x10);
                let difference = value - old;
                if step.lt(difference) {
                    value = old + step;
                } else if difference.lt(neg_step) {
                    value = old - step;
                }
                fw(c, row, 0x10, value);
            }
            wr(c, row, 0x14, 1);
        }
    }

    // Base x depends on which side of the meter this HUD draws.
    let x = meter_f(c, this, meter::RECT_X);
    let base_x = if right != 0 {
        x
    } else {
        x + meter_f(c, this, meter::RECT_WIDTH)
    };

    let renderer = gpw(c, -0x854);
    renderer_call(c, renderer, 0xf8, &[])?;
    push_state_mp(c);
    let renderer = gpw(c, -0x854);
    renderer_call(c, renderer, 0x110, &[0x004f_f1a0])?;

    let top = meter_f(c, this, meter::RECT_Y);
    let height = meter_f(c, this, meter::RECT_HEIGHT);
    let bottom = top + height;
    let bar = rd(c, ICON_TABLE as u64, 0x0c) as u32;
    let bar = tex_rect(c, bar);
    let half_width = gpf(c, -0x54c0);
    let left_x = base_x - half_width;
    let right_x = base_x + half_width;
    let f26 = my_dist - gpf(c, -0x54bc);
    let f29 = f26 + gpf(c, -0x54b8);
    let margin = FpuF32(0x4270_0000); // 60.0
    let top_margin = top + margin;
    let bottom_margin = bottom - margin;
    draw_strip(
        c,
        [
            (bar.u0, bar.v0, 0x80, left_x, bottom),
            (bar.u1, bar.v0, 0x80, right_x, bottom),
            (bar.u0, bar.v1, 0x80, left_x, top),
            (bar.u1, bar.v1, 0x80, right_x, top),
        ],
        0x120,
        bar.handle,
    )?;

    // One icon per visible racer.
    if (racer_count as i64) > 0 {
        let fade_factor = gpf(c, -0x54b4);
        let half = FpuF32(0x3f00_0000);
        let mut i = 0u32;
        while (i as i64) < (racer_count as i64) {
            let row = sx(RACER_TABLE.wrapping_add(i.wrapping_mul(RACER_ROW)));
            let distance = fl(c, row, 8);
            if !distance.lt(f26) && !f29.lt(distance) {
                let scale = meter_f(c, this, meter::SPLIT_SCALE);
                let offset = (distance - f26) * scale;
                let center_y = bottom - offset;
                let (layer, icon) = if me == sx(i) {
                    (0x0cu32, 8u32)
                } else {
                    // `ai + 0x28 + i * 4`: the rider table (`i` is below the allocated count).
                    let Some(rider_ptr) = c
                        .read_object::<Ai, _>(ai, |a| a.riders.get(i as usize).copied())
                        .map(sx)
                    else {
                        (c.hooks.fatal)(
                            c,
                            0x002f_3e28,
                            "splash markers: racer index past the AI rider table",
                        );
                        return Err(Unwound);
                    };
                    let obj = sx((rider_ptr as u32).wrapping_add(0x6c0));
                    let vt = rd(c, obj, 0);
                    let d = c.lh(at(vt, 0x40));
                    let t = rd(c, vt, 0x44) as u32;
                    let recv = sx((obj as u32).wrapping_add(d as u32));
                    let human = call(c, t, &[recv])?;
                    if human == 0 {
                        (0x0eu32, 9u32)
                    } else {
                        (0x0du32, 0x0au32)
                    }
                };
                let entry = sx(ICON_TABLE.wrapping_add(icon << 4));
                let icon_half_h = fl(c, entry, 8) * half;
                let tex = rd(c, entry, 0x0c) as u32;
                let icon_top = center_y - icon_half_h;
                let icon_bottom = center_y + icon_half_h;
                if top.lt(icon_top) && icon_bottom.lt(bottom) {
                    let alpha = icon_alpha(
                        icon_top,
                        icon_bottom,
                        top_margin,
                        bottom_margin,
                        fade_factor,
                    );
                    let a = alpha_byte(alpha);
                    let tex = tex_rect(c, tex);
                    let (ul, ur) = if right == 0 {
                        (tex.u1, tex.u0)
                    } else {
                        (tex.u0, tex.u1)
                    };
                    let width = fl(c, entry, 4);
                    let (left, right_x2) = if right != 0 {
                        (base_x, base_x + width)
                    } else {
                        (base_x - width, base_x)
                    };
                    draw_strip(
                        c,
                        [
                            (ul, tex.v0, a, left, icon_top),
                            (ur, tex.v0, a, right_x2, icon_top),
                            (ul, tex.v1, a, left, icon_bottom),
                            (ur, tex.v1, a, right_x2, icon_bottom),
                        ],
                        layer << 5,
                        tex.handle,
                    )?;
                }
            }
            i = i.wrapping_add(1);
        }
    }

    // Course markers.
    let marker_count = rd(c, course, 8);
    if marker_count != 0 {
        let word = c.lw(GP_MP_SHOW_FLAG);
        let mut show_type1 = true;
        if ((word as u32 as i32) >> 9) & 1 != 0 {
            let world = gpw(c, -0x848);
            // The game-mode manager's `bIsTimedEvent`.
            let holder = rd(c, world, 0xc0) as u32;
            if read_game_mode_man(c, holder, |m| m.is_timed_event) != 0 {
                show_type1 = false;
            }
        }
        if (marker_count as i64) > 0 {
            let fade_factor = gpf(c, -0x54b0);
            let half = FpuF32(0x3f00_0000);
            let mut idx = 0u32;
            loop {
                let marker = sx((markers as u32).wrapping_add(idx << 3));
                let distance = fl(c, marker, 4);
                if !distance.lt(f26) && !f29.lt(distance) {
                    let marker_type = c.lw(marker as u32) as u32;
                    if marker_type != 1 || show_type1 {
                        let scale = meter_f(c, this, meter::SPLIT_SCALE);
                        let offset = (distance - f26) * scale;
                        let center_y = bottom - offset;
                        let entry = sx(MARKER_ICON_TABLE.wrapping_add(marker_type.wrapping_shl(4)));
                        let half_w = fl(c, entry, 4) * half;
                        let half_h = fl(c, entry, 8) * half;
                        let tex = rd(c, entry, 0x0c) as u32;
                        let icon_top = center_y - half_h;
                        let icon_bottom = center_y + half_h;
                        if top.lt(icon_top) && icon_bottom.lt(bottom) {
                            let alpha = icon_alpha(
                                icon_top,
                                icon_bottom,
                                top_margin,
                                bottom_margin,
                                fade_factor,
                            );
                            let a = alpha_byte(alpha);
                            let tex = tex_rect(c, tex);
                            let (mut f3, mut f4) = (tex.u0, tex.u1);
                            if right == 0 {
                                f4 = (f3 + f4) * half;
                            } else {
                                f3 = (f3 + f4) * half;
                            }
                            let (left, right_x) = if right != 0 {
                                (base_x, base_x + half_w)
                            } else {
                                (base_x - half_w, base_x)
                            };
                            draw_strip(
                                c,
                                [
                                    (f3, tex.v0, a, left, icon_top),
                                    (f4, tex.v0, a, right_x, icon_top),
                                    (f3, tex.v1, a, left, icon_bottom),
                                    (f4, tex.v1, a, right_x, icon_bottom),
                                ],
                                0x160,
                                tex.handle,
                            )?;
                        }
                    }
                }
                idx = idx.wrapping_add(1);
                let count = rd(c, course, 8);
                if !((sx(idx) as i64) < (count as i64)) {
                    break;
                }
            }
        }
    }

    let renderer = gpw(c, -0x854);
    let ptr = rd(c, renderer, RENDERER_STATE);
    wr(
        c,
        renderer,
        RENDERER_STATE,
        sx((ptr as u32).wrapping_sub(0x14)),
    );
    let result = renderer_call(c, renderer, 0x100, &[])?;
    set_meter_last_rider(c, this, me);
    Ok(result)
}

// Adapters.

macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

value_adapter!(
    draw_progress_meter_mp_a,
    draw_progress_meter_mp,
    this = 0,
    rider = 1,
    right = 2
);
value_adapter!(splash_update_a, splash_update, this = 0);
value_adapter!(splash_render_a, splash_render, this = 0);

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0020_fb40,
        draw_progress_meter_mp_a,
        "cOVStateHUD1P_DrawProgressMeterMP",
    ),
    (0x002f_39e0, splash_update_a, "cSplashManager_Update"),
];

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0020_fb40,
        draw_progress_meter_mp_a,
        "cOVStateHUD1P_DrawProgressMeterMP",
    ),
    (0x002f_39e0, splash_update_a, "cSplashManager_Update"),
    (0x002f_3e28, splash_render_a, "cSplashManager_Render"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A1, A2};
    use ssx3_game_base::gamemode::GameModeMan;
    use ssx3_game_base::hud::Hud1P;
    use ssx3_game_base::splash::{SplashCrystal, SplashDrop};
    use ssx3_game_base::ui::TextureElement;
    use ssx3_game_base::view_man::GameViewMan;
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x01a0_0000;
    const GATE: u32 = 0x01a0_f000;
    const MAGIC: u32 = 0x4e31_3909;
    const COUNT: u32 = DATA;
    const SEED: u32 = DATA + 4;
    const UNWIND_AT: u32 = DATA + 8;
    const RESULT: u32 = DATA + 0x10;
    const STRIP_COUNT: u32 = DATA + 0x14;
    const CAM_COUNT: u32 = DATA + 0x18;
    const RNG_COUNT: u32 = DATA + 0x1c;
    const ME_WORD: u32 = DATA + 0x20;
    const HUMAN_COUNT: u32 = DATA + 0x24;
    const JOURNAL: u32 = DATA + 0x200;
    const CAM_JOURNAL: u32 = DATA + 0xe00;
    const STRIP_RECORD: u32 = 0xc0;
    const MAX_CALLS: u32 = 128;

    // DrawProgressMeterMP fixture objects.
    const HUD: u32 = DATA + 0x1000;
    const RIDER: u32 = DATA + 0x2000;
    const RIDER_VT: u32 = DATA + 0x2800;
    const WORLD: u32 = DATA + 0x3000;
    const RACE: u32 = DATA + 0x3100;
    const LIST: u32 = DATA + 0x3200;
    const RIDERS: u32 = DATA + 0x4000;
    const RIDER_VTS: u32 = DATA + 0x5000;
    const RENDERER: u32 = DATA + 0x6000;
    const RVT: u32 = DATA + 0x7000;
    const STATE: u32 = DATA + 0x7400;
    const TEX: u32 = DATA + 0x8000;
    const MARKERS: u32 = DATA + 0x9000;
    const COURSE: u32 = DATA + 0x9100;
    const HOLDER: u32 = DATA + 0x9200;
    const TEX_STRIDE: u32 = 0x40;
    const ICON_STRIDE: u32 = 0x10;

    // Splash fixture objects (SPLASH itself is 0x1030 bytes).
    const SPLASH: u32 = DATA + 0x1000;
    const SPLASH_VT: u32 = DATA + 0x2100;
    const CAM: u32 = DATA + 0x2200;
    const APP: u32 = DATA + 0x2300;
    const VIEW_MANAGER: u32 = DATA + 0x2400;
    const VIEW_LIST: u32 = DATA + 0x2500;
    const RENDERER2: u32 = DATA + 0x2600;
    const RVT2: u32 = DATA + 0x2700;
    const STATE2: u32 = DATA + 0x2900;
    const TEMPLATE: u32 = 0x0050_1420;

    const PUSH_VIEW: u32 = 0x0037_65b8;
    const POP_VIEW: u32 = 0x0037_6768;
    const SET_ORTHO: u32 = 0x0037_7458;
    const GET_VIEWPORT: u32 = 0x0037_6b90;
    const PUSH_MATRIX: u32 = 0x0039_56e8;
    const POP_MATRIX: u32 = 0x0039_5730;
    const LOAD_MATRIX: u32 = 0x0039_5c38;
    const DRAW_TRI_STRIP: u32 = 0x0037_9860;
    const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
    const GET_AI_INDEX: u32 = 0x0014_06c0;
    const IS_HUMAN: u32 = 0x0014_06c8;

    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn put_f(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for k in (0..bytes).step_by(4) {
            c.bus.write32(address + k, r.next_u32());
        }
    }

    fn log_call(c: &mut Cpu, target: u32) -> u32 {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
        n
    }

    fn install_fakes() {
        install_once();
    }

    thread_local! {
        static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn install_once() {
        INSTALLED.with(|i| {
            if i.get() {
                return;
            }
            i.set(true);
            fakes::hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_get_ai,
                fakes::prev_cell(fake_get_ai),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C8),
                fake_is_human,
                fakes::prev_cell(fake_is_human),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F2810),
                fake_update_drop,
                fakes::prev_cell(fake_update_drop),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F2C30),
                fake_render_drop,
                fakes::prev_cell(fake_render_drop),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F3030),
                fake_update_crystal,
                fakes::prev_cell(fake_update_crystal),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F3418),
                fake_render_crystal,
                fakes::prev_cell(fake_render_crystal),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F37A8),
                fake_add_drop,
                fakes::prev_cell(fake_add_drop),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F3810),
                fake_emit_pending,
                fakes::prev_cell(fake_emit_pending),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_rand_next_main,
                fakes::prev_cell(fake_rand_next_main),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003765B8),
                fake_push_view,
                fakes::prev_cell(fake_push_view),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376768),
                fake_pop_view,
                fakes::prev_cell(fake_pop_view),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376B90),
                fake_get_viewport,
                fakes::prev_cell(fake_get_viewport),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00377458),
                fake_set_ortho,
                fakes::prev_cell(fake_set_ortho),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00379860),
                fake_draw_tri_strip,
                fakes::prev_cell(fake_draw_tri_strip),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003956E8),
                fake_push_matrix,
                fakes::prev_cell(fake_push_matrix),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395730),
                fake_pop_matrix,
                fakes::prev_cell(fake_pop_matrix),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395C38),
                fake_load_matrix,
                fakes::prev_cell(fake_load_matrix),
            );
        });
    }

    macro_rules! simple_fakes {
        ($(($name:ident, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $old);
                    }
                    log_call(c, $address);
                }
            )*
        };
    }

    simple_fakes!(
        (
            fake_update_drop,
            ssx3_ee::s09::f_002f2810__generated,
            0x002f_2810
        ),
        (
            fake_update_crystal,
            ssx3_ee::s09::f_002f3030__generated,
            0x002f_3030
        ),
        (
            fake_add_drop,
            ssx3_ee::s09::f_002f37a8__generated,
            0x002f_37a8
        ),
        (
            fake_emit_pending,
            ssx3_ee::s09::f_002f3810__generated,
            0x002f_3810
        ),
        (
            fake_push_view,
            ssx3_ee::s12::f_003765b8__generated,
            PUSH_VIEW
        ),
        (fake_pop_view, ssx3_ee::s12::f_00376768__generated, POP_VIEW),
        (
            fake_set_ortho,
            ssx3_ee::s12::f_00377458__generated,
            SET_ORTHO
        ),
        (
            fake_push_matrix,
            ssx3_ee::s13::f_003956e8__generated,
            PUSH_MATRIX
        ),
        (
            fake_pop_matrix,
            ssx3_ee::s13::f_00395730__generated,
            POP_MATRIX
        ),
        (
            fake_load_matrix,
            ssx3_ee::s13::f_00395c38__generated,
            LOAD_MATRIX
        ),
    );

    fn fake_get_ai(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_get_ai),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        log_call(c, GET_AI_INDEX);
        let me = c.bus.read32(ME_WORD);
        c.g[V0][0] = sx(me);
    }

    fn fake_is_human(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_is_human),
                ssx3_ee::s01::f_001406c8__generated,
            );
        }
        let n = c.bus.read32(HUMAN_COUNT);
        c.bus.write32(HUMAN_COUNT, n.wrapping_add(1));
        log_call(c, IS_HUMAN);
        let seed = c.bus.read32(SEED);
        let human = (fakes::mix((seed as u64) << 8 | n as u64) & 1) as u64;
        c.g[V0][0] = human;
    }

    fn fake_rand_next_main(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_rand_next_main),
                ssx3_ee::s10::f_003177f0__generated,
            );
        }
        let n = c.bus.read32(RNG_COUNT);
        c.bus.write32(RNG_COUNT, n.wrapping_add(1));
        log_call(c, RAND_NEXT_MAIN);
        let seed = c.bus.read32(SEED);
        c.g[V0][0] = fakes::mix((seed as u64) << 24 | n as u64) as u64;
    }

    fn fake_get_viewport(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_get_viewport),
                ssx3_ee::s12::f_00376b90__generated,
            );
        }
        // The typed body calls the owned-result core directly: run the real getter folded, so
        // both sides do the same work and the RAM diff checks its effects.
        fakes::fold(c, ssx3_ee::s12::f_00376b90__generated);
    }

    fn fake_draw_tri_strip(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_draw_tri_strip),
                ssx3_ee::s12::f_00379860__generated,
            );
        }
        log_call(c, DRAW_TRI_STRIP);
        let n = c.bus.read32(STRIP_COUNT);
        c.bus.write32(STRIP_COUNT, n.wrapping_add(1));
        assert!(n < 13, "strip journal full");
        let ptr = c.g[A2][0] as u32;
        let record = JOURNAL + n * STRIP_RECORD;
        let fields = [0u32, 4, 8, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c];
        for v in 0..4u32 {
            let base = ptr.wrapping_add(0x30 * v);
            for (k, off) in fields.iter().enumerate() {
                let word = c.bus.read32(base.wrapping_add(*off));
                c.bus.write32(record + 4 * (11 * v as u32 + k as u32), word);
            }
        }
    }

    fn journal_camera(c: &mut Cpu) {
        let n = c.bus.read32(CAM_COUNT);
        c.bus.write32(CAM_COUNT, n.wrapping_add(1));
        let ptr = c.g[A1][0] as u32;
        let record = CAM_JOURNAL + (n % 16) * 8;
        let x = c.bus.read32(ptr);
        let y = c.bus.read32(ptr.wrapping_add(4));
        c.bus.write32(record, x);
        c.bus.write32(record.wrapping_add(4), y);
    }

    fn fake_render_drop(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_render_drop),
                ssx3_ee::s09::f_002f2c30__generated,
            );
        }
        log_call(c, 0x002f_2c30);
        journal_camera(c);
    }

    fn fake_render_crystal(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_render_crystal),
                ssx3_ee::s09::f_002f3418__generated,
            );
        }
        log_call(c, 0x002f_3418);
        journal_camera(c);
    }

    fn machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let rng = fakes::machine(c, seed, 0x4e31_3909_0000_0000 ^ salt, 0);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(STRIP_COUNT, 0);
        c.bus.write32(CAM_COUNT, 0);
        c.bus.write32(RNG_COUNT, 0);
        c.bus.write32(ME_WORD, 0);
        c.bus.write32(HUMAN_COUNT, 0);
        rng
    }

    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    macro_rules! boundary_test {
        ($name:ident, $old:path, $adapter:path, $seeds:expr, $setup:path) => {
            #[test]
            fn $name() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(old, typed, $seeds, &|c, seed| $setup(c, seed), keep, &[]);
            }
        };
    }

    // ----- DrawProgressMeterMP fixture ------------------------------------------------------

    fn setup_draw_mp(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x20fb40);
        difftest::elf_image(c);
        let gp = c.g[GP][0] as u32;
        // How much of the course the meter shows.
        put_f(c, gp.wrapping_sub(0x54b8), 10000.0);
        // Early-out flags: mostly continue, some seeds hit each early exit.
        c.bus.write32(
            gp.wrapping_add((-0x990i32) as u32),
            if seed % 29 == 0 { 1 } else { 0 },
        );
        c.bus.write32(
            gp.wrapping_add((-0x994i32) as u32),
            if seed % 23 == 0 { 0 } else { 1 },
        );
        c.bus.write32(gp.wrapping_add((-0x998i32) as u32), MARKERS);
        c.bus.write32(
            gp.wrapping_add((-0x9a0i32) as u32),
            if seed % 19 == 0 { 0 } else { COURSE },
        );
        c.bus.write32(gp.wrapping_add((-0x848i32) as u32), WORLD);
        c.bus.write32(gp.wrapping_add((-0x854i32) as u32), RENDERER);
        c.bus.write32(gp.wrapping_add((0x2a90) as u32), RENDERER);

        // HUD state geometry and last rider index.
        let top = 50.0 + (seed % 7) as f32 * 10.0;
        let height = 160.0 + (seed % 5) as f32 * 15.0;
        put_f(c, HUD + 0x20, 30.0 + (seed % 5) as f32 * 4.0);
        put_f(c, HUD + 0x24, top);
        put_f(c, HUD + 0x28, 40.0 + (seed % 4) as f32 * 5.0);
        put_f(c, HUD + 0x2c, height);
        put_f(c, HUD + 0x30, height / 10000.0 * 0.8);
        c.bus.write32(HUD + 0x34, if seed % 5 == 0 { 9 } else { 0 });

        // Rider chain and player slot.
        c.bus.write32(RIDER + 0x6c0, RIDER_VT);
        c.bus.write16(RIDER_VT + 0x38, ((seed % 4) * 4) as u16);
        c.bus.write32(RIDER_VT + 0x3c, GET_AI_INDEX);
        let me = (seed / 2) % 6;
        c.bus.write32(ME_WORD, me);

        let racer_count = (seed % 7) as u32;
        c.bus.write32(WORLD + 0x84, RACE);
        c.bus.write32(RACE + 0x0c, LIST);
        c.bus.write32(LIST + 0x78, racer_count);
        c.bus.write32(WORLD + 0xc0, HOLDER);
        c.bus
            .write32(HOLDER + 0x88, if seed % 3 == 0 { 1 } else { 0 });
        c.bus
            .write32(GP_MP_SHOW_FLAG, if seed % 2 == 0 { 1 << 9 } else { 0 });

        for i in 0..6u32 {
            let rider_ptr = RIDERS + 0x100 * i;
            let vt = RIDER_VTS + 0x80 * i;
            c.bus.write32(LIST + 0x28 + 4 * i, rider_ptr);
            c.bus.write32(rider_ptr + 0x6c0, vt);
            c.bus.write16(vt + 0x40, (((seed + i) % 4) * 4) as u16);
            c.bus.write32(vt + 0x44, IS_HUMAN);
        }

        // Static racer table.
        let my_dist = 3000.0 + (seed % 40) as f32 * 100.0;
        let my_pos = 1000.0 + (seed % 30) as f32 * 100.0;
        for i in 0..6u32 {
            let row = RACER_TABLE + RACER_ROW * i;
            let (dist, pos) = if i == me {
                (my_dist, my_pos)
            } else {
                let offset = match (seed + i) % 5 {
                    0 => 6000.0,
                    1 => -6000.0,
                    2 => -1000.0,
                    3 => 2000.0,
                    _ => 4500.0,
                };
                let pos_offset = (((seed * 7 + i) % 9) as f32 - 4.0) * 600.0;
                (my_dist + offset, my_pos + pos_offset)
            };
            put_f(c, row + 8, dist);
            put_f(c, row + 0xc, pos);
            let displayed = if (seed + i) % 2 == 0 {
                my_pos + 400.0
            } else {
                my_pos - 400.0
            };
            put_f(c, row + 0x10, displayed);
            c.bus.write32(row + 0x14, ((seed + i) % 2) as u32);
        }

        // Icon table (11 entries) and texture records.
        for k in 0..11u32 {
            let entry = ICON_TABLE + ICON_STRIDE * k;
            let tex = TEX + TEX_STRIDE * k;
            put_f(c, entry + 4, 6.0 + ((seed + k) % 8) as f32 * 1.5);
            put_f(c, entry + 8, 8.0 + ((seed * 3 + k) % 9) as f32 * 1.5);
            c.bus.write32(entry + 0xc, tex);
            c.bus.write32(tex, ((seed + k) % 64) as u32);
            for j in 0..7u32 {
                put_f(c, tex + 4 + 4 * j, (seed + k + j) as f32 * 0.125);
            }
        }

        // Course markers and count.
        let marker_count = (seed % 7) as u32;
        c.bus.write32(COURSE + 8, marker_count);
        for i in 0..6u32 {
            let marker = MARKERS + 8 * i;
            let mtype = (seed + i) % 4;
            let dist = match (seed + i * 3) % 6 {
                0 => my_dist + 6000.0,
                1 => my_dist - 6000.0,
                _ => my_dist + ((seed + i) % 7) as f32 * 700.0 - 2500.0,
            };
            c.bus.write32(marker, mtype);
            put_f(c, marker + 4, dist);
        }

        // Renderer state stack and vtable slots.
        c.bus.write32(RENDERER + 0xe84, STATE + 4);
        fill_random(c, &mut r, STATE, 0x80);
        c.bus.write32(RENDERER + 0x10d8, RVT);
        for (slot, target) in [
            (0xf8u32, PUSH_MATRIX),
            (0x110, LOAD_MATRIX),
            (0x238, DRAW_TRI_STRIP),
            (0x100, POP_MATRIX),
        ] {
            c.bus.write16(RVT + slot, ((seed % 4) * 4) as u16);
            c.bus.write32(RVT + slot + 4, target);
        }
        for k in 0..5u32 {
            c.bus.write32(TEMPLATE + 4 * k, r.next_u32());
        }

        if seed % 5 == 0 {
            put_f(c, gp.wrapping_add((-0x54b4i32) as u32), 0.1);
        }
        if seed % 7 == 0 {
            put_f(c, gp.wrapping_add((-0x54b0i32) as u32), 0.1);
        }
        c.g[A0][0] = wide(HUD, seed, 1);
        c.g[A1][0] = if seed % 31 == 0 {
            0
        } else {
            wide(RIDER, seed, 2)
        };
        c.g[A2][0] = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => 0xffff_ffff_0000_0000,
        };
        c.pc = 0x0020_fb40;
    }

    boundary_test!(
        draw_progress_meter_mp_boundary,
        ssx3_ee::s05::f_0020fb40__generated,
        draw_progress_meter_mp_a,
        96,
        setup_draw_mp
    );

    /// The same meter as a race has it: a panel's radar (either rider's) of a typed HUD, and typed
    /// icon elements. Their guest bytes are wrong on purpose.
    fn setup_draw_mp_typed(c: &mut Cpu, seed: u32) {
        setup_draw_mp(c, seed);
        // Half the bar's width, and how far behind the rider the shown part starts.
        let gp = c.g[GP][0] as u32;
        put_f(c, gp.wrapping_sub(0x54c0), 2.0);
        put_f(c, gp.wrapping_sub(0x54bc), 5000.0);
        for k in 0..11 {
            difftest::adopt_stale::<TextureElement>(c, TEX + TEX_STRIDE * k);
        }
        let panel = HUD - meter::IN_PANEL - meter::PANEL_STRIDE * (seed / 2 % 2);
        difftest::adopt_stale::<Hud1P>(c, panel);
        // The game-mode manager (its `bIsTimedEvent` is read) as the game holds it.
        difftest::adopt_stale::<GameModeMan>(c, HOLDER);
    }

    boundary_test!(
        draw_progress_meter_mp_in_a_typed_hud,
        ssx3_ee::s05::f_0020fb40__generated,
        draw_progress_meter_mp_a,
        96,
        setup_draw_mp_typed
    );

    // ----- cSplashManager_Update fixture ----------------------------------------------------

    /// Half the seeds hold the manager head and its live elements typed (their blocks stale), so
    /// a raw access of the typed words in the update or render shows.
    fn stale_splash(c: &mut Cpu, r: &mut Rng, drops: u32, crystals: u32) {
        maybe_stale::<SplashManager>(c, r, SPLASH);
        for i in 0..drops {
            maybe_stale::<SplashDrop>(c, r, SplashManager::drop_at(SPLASH, i));
        }
        for j in 0..crystals {
            maybe_stale::<SplashCrystal>(c, r, SplashManager::crystal_at(SPLASH, j));
        }
    }

    fn splash_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let gp = c.g[GP][0] as u32;
        let view = if seed % 17 == 16 {
            0xffff_ffff
        } else {
            (seed % 5) as u32
        };
        c.bus.write32(SPLASH + 0x10, view);
        c.bus.write32(SPLASH + 0x100c, (seed % 5 != 4) as u32);
        c.bus.write32(SPLASH + 0x1020, 0);
        let step = match seed % 6 {
            0 => 2000.0,
            1 => 300.0,
            _ => 0.5 * (seed % 5) as f32,
        };
        for base_cam in [CAM, CAM + 0x40] {
            for i in 0..4u32 {
                let base = 10.0 + (seed % 11) as f32 * 3.0;
                let cur = base + if i == 0 { step } else { 0.0 };
                put_f(c, SPLASH + 0x1010 + 4 * i, base);
                put_f(c, base_cam + 0x20 + 4 * i, cur);
            }
        }
        c.bus.write32(APP + 0x84, VIEW_MANAGER);
        c.bus.write32(VIEW_MANAGER + 0x84, VIEW_LIST);
        c.bus.write32(VIEW_LIST + 0x10, 2);
        c.bus.write32(VIEW_LIST + 4, CAM);
        c.bus.write32(VIEW_LIST + 8, CAM + 0x40);
        c.bus.write32(SPLASH + 0x0c, SPLASH_VT);
        c.bus.write16(SPLASH_VT + 0x70, ((seed % 3) * 4) as u16);
        c.bus.write32(SPLASH_VT + 0x74, GET_AI_INDEX);
        c.bus.write32(ME_WORD, 0);

        let drops = (seed % 4) as u32;
        let crystals = ((seed / 4) % 3) as u32;
        c.bus.write32(SPLASH + 0x14, drops);
        for i in 0..drops {
            let drop = SPLASH + 0x1c + 0x3c * i;
            for k in 1..15u32 {
                put_f(c, drop + 4 * k, ((seed + i + k) % 9) as f32 * 0.25);
            }
            c.bus.write32(drop, ((seed + i) % 3 != 0) as u32);
        }
        c.bus.write32(SPLASH + 0x18, crystals);
        for j in 0..crystals {
            let crystal = SPLASH + 0x724 + 0x4c * j;
            for k in 0..19u32 {
                if k == 1 {
                    continue;
                }
                put_f(c, crystal + 4 * k, ((seed + j + k) % 11) as f32 * 0.5);
            }
            let hit = seed % 3 == 0;
            let drips = if hit && seed % 9 == 6 {
                5
            } else {
                (seed + j) % 3
            };
            c.bus.write32(crystal, drips as u32);
            c.bus
                .write32(crystal + 4, if hit || (seed + j) % 4 != 0 { 1 } else { 0 });
            let (sx_size, sy_size) = match seed % 9 {
                0 => (1.0, 12.0),
                3 => (12.0, 1.0),
                _ if hit => (12.0, 12.0),
                _ => (1.0, 1.0),
            };
            put_f(c, crystal + 0x10, sx_size);
            put_f(c, crystal + 0x14, sy_size);
        }
        c.bus
            .write32(gp.wrapping_add((0x115c) as u32), (seed % 17 != 0) as u32);
        c.bus.write32(gp.wrapping_add((0x1168) as u32), 24);
        put_f(
            c,
            gp.wrapping_add((0x1170) as u32),
            if seed % 3 == 0 { 1.0 } else { -1.0 },
        );
        c.bus.write32(gp.wrapping_add((0x117c) as u32), 5);
        put_f(c, gp.wrapping_add((0x11a4) as u32), 4.0);
        stale_splash(c, r, drops, crystals);
    }

    fn setup_splash_update(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x2f39e0);
        difftest::elf_image(c);
        let gp = c.g[GP][0] as u32;
        // The camera's speed from its step (ticks a second, the scale), and the drops' size.
        put_f(c, gp.wrapping_sub(0x3904), 60.0);
        put_f(c, gp.wrapping_sub(0x3900), 0.036);
        put_f(c, gp.wrapping_sub(0x38fc), 0.6);
        c.bus.write32(gp.wrapping_add((-0x848i32) as u32), APP);
        splash_fixture(c, &mut r, seed);
        c.g[A0][0] = wide(SPLASH, seed, 3);
        c.g[A1][0] = if seed % 13 == 0 {
            0
        } else {
            wide(CAM, seed, 4)
        };
        // Half of the seeds read a live typed view manager (stale guest bytes).
        if (seed / 2) % 2 == 1 {
            difftest::adopt_stale::<GameViewMan>(c, VIEW_LIST);
        }
        c.pc = 0x002f_39e0;
    }

    boundary_test!(
        splash_update_boundary,
        ssx3_ee::s09::f_002f39e0__generated,
        splash_update_a,
        120,
        setup_splash_update
    );

    // ----- cSplashManager_Render fixture ----------------------------------------------------

    fn setup_splash_render(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x2f3e28);
        difftest::elf_image(c);
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_add((-0x848i32) as u32), APP);
        c.bus.write32(gp.wrapping_add((0x2a90) as u32), RENDERER2);
        c.bus
            .write32(gp.wrapping_add((0x115c) as u32), (seed % 11 != 0) as u32);
        c.bus
            .write32(gp.wrapping_add((0x1160) as u32), (seed % 13 != 0) as u32);
        c.bus
            .write32(gp.wrapping_add((0xa70) as u32), (seed % 7 == 0) as u32);
        c.bus.write32(APP + 0x84, VIEW_MANAGER);
        c.bus.write32(VIEW_MANAGER + 0x84, VIEW_LIST);
        c.bus.write32(VIEW_LIST + 0x14, 1);
        c.bus
            .write32(SPLASH + 0x10, if seed % 5 == 0 { 2 } else { 1 });
        c.bus.write32(SPLASH + 0x0c, SPLASH_VT);
        c.bus.write16(SPLASH_VT + 0x70, ((seed % 4) * 4) as u16);
        c.bus.write32(SPLASH_VT + 0x74, GET_AI_INDEX);
        c.bus.write32(ME_WORD, 0);

        let drops = (seed % 4) as u32;
        let crystals = ((seed / 4) % 3) as u32;
        c.bus.write32(SPLASH + 0x14, drops);
        c.bus.write32(SPLASH + 0x18, crystals);
        for i in 0..3u32 {
            fill_random(c, &mut r, SPLASH + 0x1c + 0x3c * i, 0x3c);
            fill_random(c, &mut r, SPLASH + 0x724 + 0x4c * i, 0x4c);
        }
        stale_splash(c, &mut r, drops, crystals);
        c.bus.write32(RENDERER2 + 0xe84, STATE2 + 4);
        fill_random(c, &mut r, STATE2, 0x80);
        c.bus.write32(RENDERER2 + 0x10d8, RVT2);
        // Display mode and the four view records' viewport floats (view records at +0x6d20,
        // 0x230 apart), read by the getter's core.
        c.bus.write32(RENDERER2 + 0x10dc, seed % 4);
        for mode in 0..4u32 {
            for lane in 0..4u32 {
                let bits = match (seed + lane) % 3 {
                    0 => ((r.next_u32() % 2000) as f32).to_bits(),
                    1 => ((r.next_u32() % 2000) as f32 * 0.37).to_bits(),
                    _ => r.next_u32(),
                };
                c.bus
                    .write32(RENDERER2 + 0x6d20 + 0x230 * mode + 4 * lane, bits);
            }
        }
        for (slot, target) in [
            (0xa8u32, PUSH_VIEW),
            (0xb0, POP_VIEW),
            (0xd0, SET_ORTHO),
            (0xe0, GET_VIEWPORT),
            (0xf8, PUSH_MATRIX),
            (0x100, POP_MATRIX),
            (0x110, LOAD_MATRIX),
        ] {
            // The getter's slot has this-adjust 0 in the real vtable.
            let delta = if slot == 0xe0 { 0 } else { (seed % 4) * 4 };
            c.bus.write16(RVT2 + slot, delta as u16);
            c.bus.write32(RVT2 + slot + 4, target);
        }
        for k in 0..5u32 {
            c.bus.write32(TEMPLATE + 4 * k, r.next_u32());
        }
        c.g[A0][0] = wide(SPLASH, seed, 5);
        c.g[A1][0] = wide(VIEW_LIST, seed, 6);
        // Half of the seeds read a live typed view manager (stale guest bytes).
        if (seed / 2) % 2 == 1 {
            difftest::adopt_stale::<GameViewMan>(c, VIEW_LIST);
        }
        c.pc = 0x002f_3e28;
    }

    boundary_test!(
        splash_render_boundary,
        ssx3_ee::s09::f_002f3e28__generated,
        splash_render_a,
        96,
        setup_splash_render
    );
}
