//! n19 writer 5: the CharEquip preview camera, the CharSelect attribute bars and rider preview,
//! the Options cheat-code matcher, the TrophyRoom widget binder and the pre-race load state's
//! multi- and quick-play widget setup: the functions the n17 and n18 writers left legacy for
//! budget.
//!
//! Persistent guest layouts (the state objects, the widgets, the riders) keep their addresses
//! and field offsets and are reached through named offsets; every temporary is a Rust local.
//! Calls into code that is not typed here stay address bridges that prepare the argument lanes
//! the old body had defined (a forwarded `a0`, a widget a vtable call was made on, a hash loaded
//! from a state field); trailing lanes the old body only left stale are not reproduced (the
//! boundary oracle accepts that and the argument audit lists them). Nothing here charges
//! cycles, opens guest stack frames or services kernel objects.
//!
//! Entries that stay legacy, with the exact reason, are listed in
//! `target/gate/native/n19/festatesskip_5/report.txt`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored
//! adapters are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::festatecharsetup::Quaternion;
use crate::preview_support::{self, PreviewTransform};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_util::math_sincos::{quarter_turns, sin_cos};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register (an interior pointer).
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// A float word (`lwc1`) at `address`.
fn fl(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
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

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// `StrHash` of a constant string at `address`.
fn hash_of(c: &mut Cpu, address: u32) -> R<u64> {
    call(c, STR_HASH, &[address as u64])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A typed body that calls guest code and returns `v0`.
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

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;

const STR_HASH: u32 = 0x0031_7670;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const GET_RIDER_PREVIEW: u32 = 0x001a_0548;
const RIDER_PREVIEW_SET_VISIBLE: u32 = 0x0019_e538;
const ANIM_RESET: u32 = 0x0031_1a50;
const ANIM_PLAY: u32 = 0x0031_28e8;

// ---------------------------------------------------------------------------------------------
// cFEStateTrophyRoom_OnWidgetCreated (0x001d43f0, festatetrophyroom.cpp:74).

/// The trophy room state (`+0x48` the image widget, `+0x4c` the info widget, `+0x54` the peak,
/// `+0x58` the kind, `+0x9c` the selection), its widgets (`+0x18` the box index, `+0x38` the
/// name hash) and the tables of the six event labels and their boxes.
mod tr {
    pub const IMAGE: u32 = 0x48;
    pub const INFO: u32 = 0x4c;
    pub const PEAK: u32 = 0x54;
    pub const KIND: u32 = 0x58;
    pub const SELECTION: u32 = 0x9c;
    pub const W_DATA: u32 = 0x18;
    pub const W_NAME: u32 = 0x38;
    /// Virtual slots of the widget: `SetVisible(this, flag)` and `SetDisabled(this, flag)`.
    pub const SLOT_VISIBLE: u32 = 0x48;
    pub const SLOT_DISABLED: u32 = 0x40;
    pub const STR_IMAGE: u32 = 0x004a_1fe8;
    pub const STR_INFO: u32 = 0x004a_1ff0;
    pub const STR_TITLE: u32 = 0x0046_6e60;
    /// The title text ids of the kinds 0, 1, 2 and 3.
    pub const TITLES: [u32; 4] = [0x0046_7708, 0x0046_7720, 0x0046_76f0, 0x0046_76d8];
    pub const EVENT_NAMES: u32 = 0x0044_1600;
    pub const EVENT_BOXES: u32 = 0x0044_1618;
    pub const SHOW_IMAGE: u32 = 0x001d_47a0;
    pub const COUNT_EVENTS: u32 = 0x001c_e6f0;
    pub const SET_EVENT_NAME: u32 = 0x001c_e758;
    pub const SECTION0_ENTRY: u32 = 0x0015_6a90;
}

/// A widget the peak has no event for: hidden (`SetVisible(0)`) and disabled (`SetDisabled(1)`).
fn trophy_hide_widget(c: &mut Cpu, widget: u64) -> R<()> {
    wcall(c, widget, tr::SLOT_VISIBLE, &[0])?;
    wcall(c, widget, tr::SLOT_DISABLED, &[1])?;
    Ok(())
}

/// Binds the trophy room's widgets by name hash: the trophy image, the (hidden) info panel, the
/// title text from the kind's string id, and the six event labels and their boxes, which are
/// hidden past the number of event entries of the peak (the first label shows the peak's name
/// instead, the others the event's name). Returns the `v0` the old body leaves: the last
/// callee's answer on the three single-widget paths, 0 after the loop.
pub fn trophy_room_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, tr::W_NAME);
    let hash = hash_of(c, tr::STR_IMAGE)?;
    if name == hash {
        wr(c, this, tr::IMAGE, widget);
        let selection = rd(c, this, tr::SELECTION);
        return call(c, tr::SHOW_IMAGE, &[this, selection]);
    }
    let hash = hash_of(c, tr::STR_INFO)?;
    if name == hash {
        wr(c, this, tr::INFO, widget);
        return wcall(c, widget, tr::SLOT_VISIBLE, &[0]);
    }
    let hash = hash_of(c, tr::STR_TITLE)?;
    if name == hash {
        let id = match rd(c, this, tr::KIND) {
            kind @ 0..=3 => hash_of(c, tr::TITLES[kind as usize])?,
            _ => 0,
        };
        return call(c, UI_TEXT_SET_TEXT_ID, &[widget, id]);
    }
    for i in 0..6u32 {
        let label = c.lw(tr::EVENT_NAMES + 4 * i);
        let hash = call(c, STR_HASH, &[label])?;
        if name == hash {
            let peak = rd(c, this, tr::PEAK);
            let kind = rd(c, this, tr::KIND);
            let count = call(c, tr::COUNT_EVENTS, &[peak, kind])?;
            wr(c, widget, tr::W_DATA, i as u64);
            if (count as i64) < i as i64 {
                trophy_hide_widget(c, widget)?;
            } else if i == 0 {
                let library = call(c, BE_GET_INSTANCE, &[])?;
                let interface = call(c, BE_GET_INTERFACE, &[library, 0xd])?;
                let peak = rd(c, this, tr::PEAK);
                let kind = rd(c, this, tr::KIND);
                let entry = call(c, tr::SECTION0_ENTRY, &[interface, peak, kind])?;
                let text = c.lw(entry as u32);
                call(c, UI_TEXT_SET_STRING, &[widget, text])?;
            } else {
                let peak = rd(c, this, tr::PEAK);
                let kind = rd(c, this, tr::KIND);
                call(
                    c,
                    tr::SET_EVENT_NAME,
                    &[widget, peak, kind, sx((i as u32).wrapping_sub(1))],
                )?;
            }
        } else {
            let box_label = c.lw(tr::EVENT_BOXES + 4 * i);
            let hash = call(c, STR_HASH, &[box_label])?;
            if name == hash {
                let peak = rd(c, this, tr::PEAK);
                let kind = rd(c, this, tr::KIND);
                let count = call(c, tr::COUNT_EVENTS, &[peak, kind])?;
                if (count as i64) < i as i64 {
                    trophy_hide_widget(c, widget)?;
                }
            }
        }
    }
    Ok(0)
}

value_adapter!(
    trophy_room_on_widget_created_a,
    trophy_room_on_widget_created,
    this = 0,
    widget = 1
);

// ---------------------------------------------------------------------------------------------
// cFEStateCharSelect_UpdateRiderPreview (0x00181ef0, festatecharselect.cpp).

/// The character-select state (`+0x44` the player, `+0x54` the animation-changed flag, `+0x60`
/// the yaw, `+0x80` the first-frame flag), the front-end module's rider table and the rider
/// (`+0` the kind, `+0xc` the animation controller, `+0xcb4`/`+0xcb8` the model and texture
/// handles, `+0xccc` the pending-animation word).
mod cs {
    pub const PLAYER: u32 = 0x44;
    pub const ANIMATION_CHANGED: u32 = 0x54;
    pub const YAW: u32 = 0x60;
    pub const FIRST_FRAME: u32 = 0x80;
    pub const APP_GLOBAL: i32 = -0x848;
    pub const APP_FRONT_END: u32 = 0x7c;
    pub const FRONT_END_RIDERS: i32 = 0xb0;
    pub const RIDER_KIND: u32 = 0;
    pub const RIDER_ANIMATION: u32 = 0x0c;
    pub const RIDER_MODELS: u32 = 0xcb4;
    pub const RIDER_TEXTURES: u32 = 0xcb8;
    pub const RIDER_ANIMATION_PENDING: u32 = 0xccc;
    /// The three axis vectors the rotation is built from (`t4vect_XAxis`, `YAxis`, `ZAxis`).
    pub const AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
    /// `gp - 0x5a14`: degrees to radians; `gp - 0x5a10`: the board's height.
    pub const DEGREES_SCALE: i32 = -0x5a14;
    pub const BOARD_HEIGHT: i32 = -0x5a10;
    /// The animation the preview restarts when the character changed.
    pub const ANIMATION_ID: u64 = 0x1b2;
}

/// Places the rider's preview model: the character at a fixed position turned by the yaw, the
/// board at the height from the globals, restarting the animation once after a character change
/// and showing the rider. Does nothing (returns 0) for a rider that is not loaded or before the
/// first frame. Returns the `v0` the old body leaves: 0 on the early exits, else the answer of
/// the final `SetVisible`.
pub fn char_select_update_rider_preview(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, cs::APP_GLOBAL);
    let front_end = rd(c, app, cs::APP_FRONT_END);
    let player = c.lb(at(this, cs::PLAYER));
    let rider = call(
        c,
        GET_RIDER_PREVIEW,
        &[addi(front_end, cs::FRONT_END_RIDERS), player],
    )?;
    // `sltu`: a kind above 9 (or a negative word) is not a rider.
    if rd(c, rider, cs::RIDER_KIND) >= 10
        || rd(c, rider, cs::RIDER_TEXTURES) == 0
        || rd(c, rider, cs::RIDER_MODELS) == 0
        || rd(c, this, cs::FIRST_FRAME) == 0
    {
        return Ok(0);
    }

    // `Math_SinCos` is a pure function of its angle here; the oracle drops its call records.
    let yaw = fl(c, at(this, cs::YAW));
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation = Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, cs::AXES[0], sin, cos));
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, cs::AXES[1], sin, cos));
    let degrees_address = gp_at(c, cs::DEGREES_SCALE);
    let scale = fl(c, degrees_address);
    let angle = (yaw + FpuF32::from_f32(100.0)) * scale * FpuF32::from_f32(0.5);
    let (sin, cos) = sin_cos(angle);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, cs::AXES[2], sin, cos));
    let rotation = rotation.0.map(|value| f32::from_bits(value.0));
    // The register-level callees below see the range-reduced angle `Math_SinCos` leaves in f12.
    let (_, reduced) = quarter_turns(angle);
    c.f[12] = reduced.0;
    preview_support::set_transform(
        c,
        rider,
        PreviewTransform {
            position: [136.0, -250.0, -82.0, 1.0],
            rotation,
        },
    )?;
    if rd(c, this, cs::ANIMATION_CHANGED) != 0 {
        let animation = rd(c, rider, cs::RIDER_ANIMATION);
        if animation != 0 {
            call(c, ANIM_RESET, &[animation])?;
            c.f[12] = 0xbf80_0000;
            call(c, ANIM_PLAY, &[animation, cs::ANIMATION_ID, 0])?;
        }
        wr(c, rider, cs::RIDER_ANIMATION_PENDING, 0);
        wr(c, this, cs::ANIMATION_CHANGED, 0);
    }
    let height_address = gp_at(c, cs::BOARD_HEIGHT);
    let height = c.lw(height_address) as u32;
    preview_support::set_transform2(
        c,
        rider,
        PreviewTransform {
            position: [0.0, f32::from_bits(height), 0.0, 1.0],
            rotation,
        },
    )?;
    call(c, RIDER_PREVIEW_SET_VISIBLE, &[rider, 1])
}

value_adapter!(
    char_select_update_rider_preview_a,
    char_select_update_rider_preview,
    this = 0
);

// ---------------------------------------------------------------------------------------------
// cFEStateCharEquip_UpdatePreviewCamera (0x0019bfe8, festatecharequipdetail.cpp).

mod ce {
    pub const PLAYER: u32 = 0x44;
    pub const ZOOM: u32 = 0xaa4;
    pub const PITCH: u32 = 0xaa8;
    pub const YAW: u32 = 0xaac;
    pub const SPIN: u32 = 0xab0;
    pub const CAM_A: u32 = 0xac0;
    pub const CAM_B: u32 = 0xad0;
    pub const CAM_STATE: u32 = 0xae0;
    pub const APP_GLOBAL: i32 = -0x848;
    pub const APP_FRONT_END: u32 = 0x7c;
    pub const FRONT_END_CAMERA: u32 = 0x10;
    pub const FRONT_END_RIDERS: i32 = 0xb0;
    pub const RIDER_KIND: u32 = 0;
    pub const RIDER_MODELS: u32 = 0xcb4;
    pub const RIDER_TEXTURES: u32 = 0xcb8;
    pub const AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
    pub const GET_RIDER_PREVIEW: u32 = 0x001a_0548;
    pub const DEGREES: i32 = -0x5980;
    pub const BOARD_Z: i32 = -0x597c;
    pub const BOARD_Y: i32 = -0x5978;
    pub const GLIDE_OVERVIEW: i32 = -0x5990;
    pub const GLIDE_ZOOM: i32 = -0x5984;
    pub const OVERVIEW_Y3: i32 = -0x5994;
    pub const OVERVIEW_Y2: i32 = -0x5998;
    pub const OVERVIEW_TARGET_Z: i32 = -0x599c;
    pub const OVERVIEW_TARGET_X: i32 = -0x59a0;
    pub const ZOOM_TARGET_Z: i32 = -0x5988;
    pub const ZOOM_TARGET_X: i32 = -0x598c;
    pub const FOV: i32 = -0x5974;
}

fn read_quad(c: &mut Cpu, address: u32) -> [VuF32; 4] {
    let q = c.bus.read128(address);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn write_quad(c: &mut Cpu, address: u32, value: [VuF32; 4]) {
    let q = (value[0].0 as u128)
        | ((value[1].0 as u128) << 32)
        | ((value[2].0 as u128) << 64)
        | ((value[3].0 as u128) << 96);
    c.bus.write128(address, q);
}

fn vsub(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vscale(a: [VuF32; 4], scalar: FpuF32) -> [VuF32; 4] {
    let s = VuF32(scalar.0);
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

fn vdot(a: [VuF32; 4], b: [VuF32; 4]) -> FpuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    FpuF32(VuF32::madd(acc, VuF32::ONE, p[3]).0)
}

fn rate_step(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

fn rate_smoothing(c: &mut Cpu, a: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        a
    } else {
        let x = a.to_f32();
        FpuF32::from_f32(1.0 - (1.0 - x).powf(60.0f32 / hz as f32))
    }
}

fn ce_glide(
    c: &mut Cpu,
    this: u64,
    view: [VuF32; 4],
    target: [VuF32; 4],
    factor_offset: i32,
    settle_on_target: bool,
) -> bool {
    let factor_address = gp_at(c, factor_offset);
    let threshold = fl(c, factor_address);
    let factor = rate_smoothing(c, threshold);
    let cam_a = read_quad(c, at(this, ce::CAM_A));
    let cam_b = read_quad(c, at(this, ce::CAM_B));
    let dpos = vsub(view, cam_a);
    let dat = vsub(target, cam_b);
    let moved_a = vadd(cam_a, vscale(dpos, factor));
    write_quad(c, at(this, ce::CAM_A), moved_a);
    let moved_b = vadd(cam_b, vscale(dat, factor));
    write_quad(c, at(this, ce::CAM_B), moved_b);
    let delta = if settle_on_target { dat } else { dpos };
    vdot(delta, delta).lt(threshold)
}

fn ce_camera_move(c: &mut Cpu, this: u64) -> FpuF32 {
    let zoom = fl(c, at(this, ce::ZOOM));
    let pitch = fl(c, at(this, ce::PITCH));
    let y_off = zoom * FpuF32::from_f32(320.0);
    let z_off = (pitch * zoom) * FpuF32::from_f32(65.0);
    let state = rd(c, this, ce::CAM_STATE) as i64;
    let yaw = fl(c, at(this, ce::YAW));
    let one = FpuF32::ONE;
    let neg = |x: f32| FpuF32::from_f32(x);
    let overview_target_x_address = gp_at(c, ce::OVERVIEW_TARGET_X);
    let overview_target_x = fl(c, overview_target_x_address);
    let overview_target_z_address = gp_at(c, ce::OVERVIEW_TARGET_Z);
    let overview_target_z = fl(c, overview_target_z_address);
    let overview_y2_address = gp_at(c, ce::OVERVIEW_Y2);
    let overview_y2 = fl(c, overview_y2_address);
    let overview_y3_address = gp_at(c, ce::OVERVIEW_Y3);
    let overview_y3 = fl(c, overview_y3_address);
    let zoom_target_x_address = gp_at(c, ce::ZOOM_TARGET_X);
    let zoom_target_x = fl(c, zoom_target_x_address);
    let zoom_target_z_address = gp_at(c, ce::ZOOM_TARGET_Z);
    let zoom_target_z = fl(c, zoom_target_z_address);
    match state {
        1 => {
            let view = [
                VuF32(neg(-105.0).0),
                VuF32((y_off + neg(-100.0)).0),
                VuF32((z_off + neg(-80.0)).0),
                VuF32(one.0),
            ];
            let target = [
                VuF32(overview_target_x.0),
                VuF32(overview_target_z.0),
                VuF32(neg(-232.0).0),
                VuF32(one.0),
            ];
            write_quad(c, at(this, ce::CAM_A), view);
            write_quad(c, at(this, ce::CAM_B), target);
        }
        2 => {
            let view = [
                VuF32(neg(-250.0).0),
                VuF32(overview_y2.0),
                VuF32(neg(-215.0).0),
                VuF32(one.0),
            ];
            let target = [
                VuF32(neg(-100.0).0),
                VuF32(neg(45.0).0),
                VuF32(neg(15.0).0),
                VuF32(one.0),
            ];
            write_quad(c, at(this, ce::CAM_A), view);
            write_quad(c, at(this, ce::CAM_B), target);
        }
        3 => {
            let view = [
                VuF32(neg(-250.0).0),
                VuF32(overview_y3.0),
                VuF32(neg(-215.0).0),
                VuF32(one.0),
            ];
            let target = [
                VuF32(neg(-100.0).0),
                VuF32(neg(45.0).0),
                VuF32(neg(15.0).0),
                VuF32(one.0),
            ];
            if ce_glide(c, this, view, target, ce::GLIDE_OVERVIEW, true) {
                c.sw(at(this, ce::CAM_STATE), 2);
            }
        }
        4 => {
            let view = [
                VuF32(neg(-105.0).0),
                VuF32((y_off + neg(-100.0)).0),
                VuF32((z_off + neg(-80.0)).0),
                VuF32(one.0),
            ];
            let target = [
                VuF32(zoom_target_x.0),
                VuF32(zoom_target_z.0),
                VuF32(neg(-232.0).0),
                VuF32(one.0),
            ];
            if ce_glide(c, this, view, target, ce::GLIDE_ZOOM, false) {
                c.sw(at(this, ce::CAM_STATE), 1);
            }
        }
        _ => {}
    }
    yaw
}

fn ce_transforms(c: &mut Cpu, this: u64, rider: u64, yaw: FpuF32) -> Flow {
    let cam_a = read_quad(c, at(this, ce::CAM_A));
    let degrees_address = gp_at(c, ce::DEGREES);
    let degrees = FpuF32(c.lwu(degrees_address) as u32);
    let half = FpuF32::from_f32(0.5);
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation = Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, ce::AXES[0], sin, cos));
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, ce::AXES[1], sin, cos));
    let rider_angle = (yaw + FpuF32::from_f32(80.0)) * degrees * half;
    let (sin, cos) = sin_cos(rider_angle);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, ce::AXES[2], sin, cos));
    let rider_rotation = rotation.0.map(|value| f32::from_bits(value.0));
    let (_, reduced) = quarter_turns(rider_angle);
    c.f[12] = reduced.0;
    preview_support::set_transform(
        c,
        rider,
        PreviewTransform {
            position: cam_a.map(|value| f32::from_bits(value.0)),
            rotation: rider_rotation,
        },
    )?;

    let spin = fl(c, at(this, ce::SPIN));
    let spin_next = spin + rate_step(c, FpuF32::ONE);
    let cam_b = read_quad(c, at(this, ce::CAM_B));
    c.sw(at(this, ce::SPIN), spin_next.0 as u64);
    let wrapped = if FpuF32::from_f32(360.0).le(spin_next) {
        let next = spin_next - FpuF32::from_f32(360.0);
        c.sw(at(this, ce::SPIN), next.0 as u64);
        true
    } else {
        false
    };
    let _ = wrapped;

    let board_z_address = gp_at(c, ce::BOARD_Z);
    let board_z = FpuF32(c.lwu(board_z_address) as u32);
    let (sin, cos) = sin_cos(board_z);
    let rotation = Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, ce::AXES[2], sin, cos));
    let board_y_address = gp_at(c, ce::BOARD_Y);
    let board_y = FpuF32(c.lwu(board_y_address) as u32);
    let (sin, cos) = sin_cos(board_y);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, ce::AXES[1], sin, cos));
    let spin_now = FpuF32(c.lwu(at(this, ce::SPIN)) as u32);
    let board_angle = (spin_now + FpuF32::from_f32(90.0)) * degrees * half;
    let (sin, cos) = sin_cos(board_angle);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, ce::AXES[0], sin, cos));
    let board_rotation = rotation.0.map(|value| f32::from_bits(value.0));
    let (_, reduced) = quarter_turns(board_angle);
    c.f[12] = reduced.0;
    preview_support::set_transform2(
        c,
        rider,
        PreviewTransform {
            position: cam_b.map(|value| f32::from_bits(value.0)),
            rotation: board_rotation,
        },
    )?;
    Ok(())
}

/// `void cFEStateCharEquip_update3DPositions(self)` (0x0019bfe8): poses the preview rider and board
/// by the camera state (snap/glide), updates the turntable spin and snaps the front-end camera.
pub fn char_equip_update_preview_camera(c: &mut Cpu, this: u64) -> Flow {
    let app = gpw(c, ce::APP_GLOBAL);
    let front_end = rd(c, app, ce::APP_FRONT_END);
    let player = c.lb(at(this, ce::PLAYER));
    let rider = call(
        c,
        ce::GET_RIDER_PREVIEW,
        &[addi(front_end, ce::FRONT_END_RIDERS), player],
    )?;
    let ready = rd(c, rider, ce::RIDER_KIND) < 10
        && rd(c, rider, ce::RIDER_TEXTURES) != 0
        && rd(c, rider, ce::RIDER_MODELS) != 0;
    if ready {
        let yaw = ce_camera_move(c, this);
        ce_transforms(c, this, rider, yaw)?;
    }
    let app = gpw(c, ce::APP_GLOBAL);
    let manager = rd(c, app, ce::APP_FRONT_END);
    let camera = at(manager, ce::FRONT_END_CAMERA);
    ssx3_game_camera::camera::preview::snap_to_default_chase_view(
        c,
        camera,
        [
            VuF32::from_f32(-110.0),
            VuF32::from_f32(394.0),
            VuF32::ZERO,
            VuF32::ONE,
        ],
        [VuF32::from_f32(-35.0), VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    )?;
    let fov_address = gp_at(c, ce::FOV);
    let fov = fl(c, fov_address);
    ssx3_game_base::race::camera_base(c, camera, |cam| cam.fov = fov.0);
    Ok(())
}

pub fn char_equip_update_preview_camera_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if char_equip_update_preview_camera(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// cGameLoadState_SetupMPWidget / SetupQPWidget (0x00246278 / 0x002464e8, festateloadhint.cpp).

const HASH: u32 = 0x0031_7670;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_TRACK_PEAK: u32 = 0x0014_4c98;
const GET_TRACK_NAME: u32 = 0x0014_4bf0;
const GET_LOCATION_ID: u32 = 0x0014_4be0;
const GET_LOCATION_DIFFICULTY: u32 = 0x0014_4d18;
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const GET_STAT_LEVEL: u32 = 0x0014_8950;
const GET_SHORT_NAME: u32 = 0x0014_ee58;
const SET_STRING: u32 = 0x003a_0c50;
const WIDGET_ID: u32 = 0x38;
const WIDGET_VISIBLE_SLOT: u32 = 0x48;
const WIDGET_TEXTURE: u32 = 0x78;
const WIDGET_TEXTURE_FLAGS: u32 = 0x7c;
const MODE_BASE: u32 = 0x0053_5bc8;
const MODE_TABLE_1: u32 = 0x0047_db70;
const MODE_TABLE_2: u32 = 0x0047_db90;
const TABLE_A: u32 = 0x0047_bae0;
const TABLE_B: u32 = 0x0047_bb28;
const QP_START: u32 = 0x0024_64e8;
const QP_END: u32 = 0x0024_6cf4;

fn wide_string(c: &mut Cpu, pointer: u64) -> Vec<u16> {
    let mut address = pointer as u32;
    let mut result = Vec::new();
    loop {
        let code = c.lhu(address) as u16;
        if code == 0 {
            return result;
        }
        result.push(code);
        address = address.wrapping_add(2);
    }
}

fn ascii_string(c: &mut Cpu, pointer: u64) -> Vec<u8> {
    let mut address = pointer as u32;
    let mut result = Vec::new();
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            return result;
        }
        result.push(byte);
        address = address.wrapping_add(1);
    }
}

fn widget_is_id(c: &mut Cpu, widget: u64, key: u32) -> R<bool> {
    let id = rd(c, widget, WIDGET_ID);
    let hash = call(c, HASH, &[key as u64])?;
    Ok(id == hash)
}

fn locale_get(c: &mut Cpu, world: u64, key: u32) -> R<u64> {
    let locale = rd(c, world, 0x8c);
    let table = rd(c, locale, 4);
    let delta = c.lh((table as u32).wrapping_add(0x20));
    let receiver = sx((locale as u32).wrapping_add(delta as u32));
    let hash = call(c, HASH, &[key as u64])?;
    let target = rd(c, table, 0x24) as u32;
    call(c, target, &[receiver, hash])
}

fn format_integer(c: &mut Cpu, format: &[u16], value: u32) -> R<Vec<u16>> {
    let mut result = Vec::new();
    let mut index = 0usize;
    while index < format.len() {
        let code = format[index];
        index += 1;
        if code != b'%' as u16 {
            result.push(code);
            continue;
        }
        let spec = if index < format.len() {
            let spec = format[index];
            index += 1;
            spec
        } else {
            0
        };
        match spec {
            s if s == b'%' as u16 => result.push(b'%' as u16),
            s if s == b'd' as u16 || s == b'i' as u16 => {
                let text = (value as i32).to_string();
                result.extend(text.encode_utf16());
            }
            s if s == b'u' as u16 => {
                let text = value.to_string();
                result.extend(text.encode_utf16());
            }
            _ => {
                (c.hooks.fatal)(c, QP_START, "unsupported localized wide format conversion");
                return Err(Unwound);
            }
        }
    }
    result.push(0);
    Ok(result)
}

fn load_peak_line(c: &mut Cpu, widget: u64, interface: u64) -> Flow {
    let peak = call(c, GET_TRACK_PEAK, &[interface])?;
    let key = match peak {
        0 => Some(0x0047_ba58u32),
        1 => Some(0x0047_ba68),
        2 => Some(0x0047_ba78),
        _ => None,
    };
    let mut text = if let Some(key) = key {
        let world = gpw(c, -0x848);
        let prefix = locale_get(c, world, key)?;
        let track = call(c, GET_TRACK_NAME, &[interface])?;
        let mut text: Vec<u16> = if prefix as u32 == 0 {
            "(null)".encode_utf16().collect()
        } else {
            wide_string(c, prefix)
        };
        text.push(b'-' as u16);
        let suffix = if track as u32 == 0 {
            b"(null)".to_vec()
        } else {
            ascii_string(c, track)
        };
        text.extend(crate::ui_runtime_support::ui_ascii_to_wide_bytes(&suffix));
        text
    } else {
        Vec::new()
    };
    text.push(0);
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)
}

fn track_table_line(
    c: &mut Cpu,
    widget: u64,
    interface: u64,
    table: &[u32; 17],
    table_base: u32,
) -> Flow {
    let world = gpw(c, -0x848);
    let format_pointer = locale_get(c, world, 0x0047_bc30)?;
    let format = wide_string(c, format_pointer);
    let index = call(c, GET_LOCATION_ID, &[interface])? as u32;
    let value = if (index as usize) < table.len() {
        table[index as usize]
    } else {
        c.lwu(table_base.wrapping_add(index.wrapping_mul(4))) as u32
    };
    let text = format_integer(c, &format, value)?;
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)
}

/// `void cGameLoadState_widgetCreateMultiP(self, widget)` (0x00246278).
pub fn setup_mp_widget(c: &mut Cpu, widget: u64) -> Flow {
    let library = call(c, GET_BE, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 0])?;
    if widget_is_id(c, widget, 0x0047_ba48)? {
        return load_peak_line(c, widget, interface);
    }
    let mode = c.lb(MODE_BASE.wrapping_add(0x48));
    let name = if mode < 7 {
        match mode {
            0 | 4 => Some(0x0047_ba88u32),
            1 => Some(0x0047_baa0),
            2 => Some(0x0047_bab0),
            3 => Some(0x0047_bac0),
            5 | 6 => Some(0x0047_bad0),
            _ => None,
        }
    } else {
        None
    };
    if let Some(name) = name {
        if widget_is_id(c, widget, name)? {
            wcall(c, widget, WIDGET_VISIBLE_SLOT, &[1])?;
        }
    }
    Ok(())
}

pub fn setup_mp_widget_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let widget = abi::arg64(c, 1);
    if setup_mp_widget(c, widget).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// `void cGameLoadState_widgetCreateQP(self, widget)` (0x002464e8).
pub fn setup_qp_widget(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let table_a: [u32; 17] =
        std::array::from_fn(|i| c.lwu(TABLE_A.wrapping_add(4 * i as u32)) as u32);
    let table_b: [u32; 17] =
        std::array::from_fn(|i| c.lwu(TABLE_B.wrapping_add(4 * i as u32)) as u32);
    let library = call(c, GET_BE, &[])?;
    let interface0 = call(c, GET_INTERFACE, &[library, 0])?;
    if widget_is_id(c, widget, 0x0047_bb70)? {
        return load_peak_line(c, widget, interface0);
    }
    let mode = c.lb(MODE_BASE.wrapping_add(0x48));
    if mode < 7 {
        let target = c.lwu(MODE_TABLE_1.wrapping_add((mode as u32).wrapping_mul(4))) as u32;
        let key = match target {
            0x0024_67e8 => Some(0x0047_bb80u32),
            0x0024_6808 => Some(0x0047_bb98),
            0x0024_6828 => Some(0x0047_bba8),
            0x0024_6848 => Some(0x0047_bbb8),
            0x0024_6868 => Some(0x0047_bb80),
            0x0024_6888 => Some(0x0047_bbc8),
            0x0024_68a8 => Some(0x0047_bbc8),
            _ => None,
        };
        match key {
            Some(key) => {
                if widget_is_id(c, widget, key)? {
                    return activate_widget(c, widget);
                }
            }
            None => {
                c.jump_out(target, QP_START, QP_END);
                return Err(Unwound);
            }
        }
    }
    let mode = c.lb(MODE_BASE.wrapping_add(0x48));
    if mode < 8 {
        let target = c.lwu(MODE_TABLE_2.wrapping_add((mode as u32).wrapping_mul(4))) as u32;
        enum Case {
            Empty,
            Key(u32),
            Unknown,
        }
        let case = match target {
            0x0024_68ec => Case::Key(0x004a_2be0),
            0x0024_690c => Case::Key(0x004a_2be8),
            0x0024_692c => Case::Key(0x004a_2bf0),
            0x0024_694c => Case::Key(0x004a_2bf8),
            0x0024_696c => Case::Key(0x0047_bbd8),
            0x0024_698c => Case::Key(0x0047_bbe8),
            0x0024_69a4 => Case::Empty,
            _ => Case::Unknown,
        };
        match case {
            Case::Key(key) => {
                if widget_is_id(c, widget, key)? {
                    return activate_widget(c, widget);
                }
            }
            Case::Empty => {}
            Case::Unknown => {
                c.jump_out(target, QP_START, QP_END);
                return Err(Unwound);
            }
        }
    }
    let location = call(c, GET_LOCATION_ID, &[interface0])?;
    let kind = call(c, GET_LOCATION_DIFFICULTY, &[interface0, location])?;
    let probe = match kind as i64 {
        1 => Some(0x0047_bbf8u32),
        0 => Some(0x004a_2c00),
        2 => Some(0x0047_bc08),
        _ => None,
    };
    let s0 = if let Some(key) = probe {
        let id = c.lw(at(widget, WIDGET_ID));
        let hash = call(c, HASH, &[key as u64])?;
        if id == hash {
            return activate_widget(c, widget);
        }
        c.lw(at(widget, WIDGET_ID))
    } else {
        c.lw(at(widget, WIDGET_ID))
    };
    let hash = call(c, HASH, &[0x0047_bc18u64])?;
    if s0 == hash {
        return track_table_line(c, widget, interface0, &table_b, TABLE_B);
    }
    if widget_is_id(c, widget, 0x0047_bc48)? {
        return track_table_line(c, widget, interface0, &table_a, TABLE_A);
    }
    if widget_is_id(c, widget, 0x0047_bc60)? {
        let library = call(c, GET_BE, &[])?;
        let iface1 = call(c, GET_INTERFACE, &[library, 1])?;
        let library = call(c, GET_BE, &[])?;
        let iface2 = call(c, GET_INTERFACE, &[library, 2])?;
        let human = call(c, GET_HUMAN_RIDER, &[iface1, 0])?;
        let name = call(c, GET_SHORT_NAME, &[iface2, human])?;
        call(c, SET_STRING, &[widget, name])?;
        return Ok(());
    }
    if widget_is_id(c, widget, 0x0047_bc70)? {
        let library = call(c, GET_BE, &[])?;
        let iface1 = call(c, GET_INTERFACE, &[library, 1])?;
        let library = call(c, GET_BE, &[])?;
        let iface3 = call(c, GET_INTERFACE, &[library, 3])?;
        let world = gpw(c, -0x848);
        let format_pointer = locale_get(c, world, 0x0047_bc80)?;
        let format = wide_string(c, format_pointer);
        let human = call(c, GET_HUMAN_RIDER, &[iface1, 0])?;
        let rating = call(c, GET_STAT_LEVEL, &[iface3, human])?;
        let human = call(c, GET_HUMAN_RIDER, &[iface1, 0])?;
        let offset = (human as u32).wrapping_mul(12).wrapping_add(0x0053_08b8);
        let flags = c.lwu(offset);
        let value = if (flags >> 1) & 1 != 0 {
            1u32
        } else {
            rating as u32
        };
        let text = format_integer(c, &format, value)?;
        return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
    }
    if widget_is_id(c, widget, 0x004a_2c08)? {
        let hint = c.lw(at(this, 0x48));
        if hint == 0 {
            return Ok(());
        }
        let texture = c.lw(at(hint, 0x10));
        if texture == 0 {
            return Ok(());
        }
        c.sw(at(widget, WIDGET_TEXTURE), texture);
        c.sw(at(widget, WIDGET_TEXTURE_FLAGS), 0);
    }
    Ok(())
}

fn activate_widget(c: &mut Cpu, widget: u64) -> Flow {
    wcall(c, widget, WIDGET_VISIBLE_SLOT, &[1])?;
    Ok(())
}

pub fn setup_qp_widget_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let widget = abi::arg64(c, 1);
    if setup_qp_widget(c, this, widget).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// cFEStateOptions_ApplyCheatCode (0x00187d38, festatelegal.cpp).

const OC831_CHEAT_CHARS: [(u32, u32); 16] = [
    (0x0007_e68d, 0xb),
    (0x0699_649f, 0xd),
    (0x080c_4f45, 0xf),
    (0x0fa2_6044, 0x11),
    (0x0539_ab42, 0xa),
    (0x061c_8197, 0x12),
    (0x0646_94e5, 0x13),
    (0x03f2_2e2b, 0x14),
    (0x0cd2_8689, 0x15),
    (0x0b58_2d1c, 0x16),
    (0x01cb_90e5, 0x17),
    (0x0715_e0e4, 0x18),
    (0x00f3_223e, 0x19),
    (0x0eaf_c69e, 0x1b),
    (0x0dd3_6d88, 0x1c),
    (0x00de_3475, 0x1a),
];

const OC831_BUY_ALL: [(u32, u32, u32); 5] = [
    (0x05b6_5653, 0x0015_72b0, 0x0015_7fd0),
    (0x0a0c_f7c4, 0x0015_72d0, 0x0015_80f8),
    (0x0b5d_8914, 0x0015_72f0, 0x0015_8220),
    (0x0717_257d, 0x0015_7330, 0x0015_8470),
    (0x074f_6cf4, 0x0015_7310, 0x0015_8348),
];

fn hash_lowercase(c: &mut Cpu, bytes: &[u8]) -> R<u64> {
    let size = ((bytes.len() as u32).wrapping_add(1).wrapping_add(15)) & !15;
    let size = size.max(16);
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(buffer);
    for (i, &byte) in bytes.iter().enumerate() {
        c.sb(buffer.wrapping_add(i as u32), byte as u64);
    }
    c.sb(buffer.wrapping_add(bytes.len() as u32), 0);
    let result = call(c, STR_HASH, &[sx(buffer)]);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// `bool applyCheatCode(const char* code)` (0x00187d38).
pub fn char_options_apply_cheat_code(c: &mut Cpu, code: u64) -> R<u64> {
    let gear = {
        let library = call(c, GET_BE, &[])?;
        call(c, GET_INTERFACE, &[library, 0xb])?
    };
    let unlocks = {
        let library = call(c, GET_BE, &[])?;
        call(c, GET_INTERFACE, &[library, 0xd])?
    };
    let profiles = {
        let library = call(c, GET_BE, &[])?;
        call(c, GET_INTERFACE, &[library, 0x9])?
    };
    // The old body stored the profiles interface with `sw` into its frame and
    // reloaded it with `lw`, so only its sign-extended low word reaches callers.
    let profiles = sx(profiles as u32);
    let mut lowered = Vec::new();
    let mut address = code as u32;
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            break;
        }
        lowered.push(if (b'A'..=b'Z').contains(&byte) {
            byte + 0x20
        } else {
            byte
        });
        address = address.wrapping_add(1);
    }

    for &(hash, kind) in OC831_CHEAT_CHARS.iter() {
        let value = hash_lowercase(c, &lowered)?;
        if value == hash as u64 {
            for i in 0..10u32 {
                call(c, 0x0015_8618, &[unlocks, 0, i as u64, kind as u64, 0])?;
            }
            return Ok(1);
        }
    }
    let value = hash_lowercase(c, &lowered)?;
    if value == 0x082d_e683u64 {
        for i in 0..10u32 {
            call(c, 0x0015_0b88, &[gear, 0, i as u64, 1, 1])?;
        }
        return Ok(1);
    }
    let value = hash_lowercase(c, &lowered)?;
    if value == 0x04b1_ff67u64 {
        for i in 0..10u32 {
            call(c, 0x0015_0b88, &[gear, 0, i as u64, 1, 1])?;
            call(c, 0x0015_0b88, &[gear, 0, i as u64, 2, 1])?;
        }
        return Ok(1);
    }
    let value = hash_lowercase(c, &lowered)?;
    if value == 0x061f_9f02u64 {
        let count = call(c, 0x0015_7350, &[unlocks])?;
        for slot in 0..10u32 {
            let mut mask = 0u64;
            if (count as i64) > 0 {
                let mut j = 0u64;
                loop {
                    call(c, 0x0015_8558, &[unlocks, 0, slot as u64, j, 0])?;
                    mask |= 1u64 << (j & 63);
                    j = sx((j as u32).wrapping_add(1)) as u64;
                    if (j as i64) < (count as i64) {
                        continue;
                    }
                    break;
                }
            }
            call(c, 0x0015_8848, &[unlocks, 0, slot as u64, mask])?;
        }
        return Ok(1);
    }
    for &(hash, count_fn, buy_fn) in OC831_BUY_ALL.iter() {
        let value = hash_lowercase(c, &lowered)?;
        if value != hash as u64 {
            continue;
        }
        let count = call(c, count_fn, &[unlocks])?;
        if (count as i64) <= 0 {
            return Ok(1);
        }
        let mut j = 0i64;
        loop {
            for i in 0..10u32 {
                call(c, buy_fn, &[unlocks, 0, i as u64, j as u64, 0])?;
            }
            j = sx((j as u32).wrapping_add(1)) as i64;
            if j < count as i64 {
                continue;
            }
            break;
        }
        return Ok(1);
    }
    let value = hash_lowercase(c, &lowered)?;
    if value == 0x0bcf_3974u64 {
        for tier in 0..3u64 {
            for type_ in 0..10u64 {
                let db = call(c, 0x0014_bdb8, &[])?;
                let items = call(c, 0x0014_d998, &[db, type_])?;
                let count = call(c, 0x0014_d988, &[db, type_])?;
                let profile = call(c, 0x0014_ad28, &[profiles, tier, type_])?;
                let mut remaining = count as i64;
                if remaining > 0 {
                    let mut item = items;
                    loop {
                        let kind = c.lb(at(item, 2));
                        if kind == 1 || kind == 2 || kind == 3 {
                            let board_group = gpw(c, -0x1f10);
                            if call(c, 0x0014_d908, &[db, item, board_group])? != 0 {
                                let id = c.lh(at(item, 4));
                                call(c, 0x0015_1c48, &[profile, id, 1])?;
                            }
                        }
                        remaining = sx((remaining as u32).wrapping_sub(1)) as i64;
                        if remaining == 0 {
                            break;
                        }
                        item = sx((item as u32).wrapping_add(0x38)) as u64;
                    }
                }
            }
        }
        return Ok(1);
    }
    let value = hash_lowercase(c, &lowered)?;
    if value != 0x0706_94d5u64 {
        return Ok(0);
    }
    for tier in 0..3u64 {
        for type_ in 0..10u64 {
            let db = call(c, 0x0014_bdb8, &[])?;
            let items = call(c, 0x0014_d998, &[db, type_])?;
            let db2 = call(c, 0x0014_bdb8, &[])?;
            let count = call(c, 0x0014_d988, &[db2, type_])?;
            let profile = call(c, 0x0014_ad28, &[profiles, tier, type_])?;
            let mut remaining = count as i64;
            if remaining > 0 {
                let mut item = items;
                loop {
                    if c.lb(at(item, 2)) == 1 {
                        let id = c.lh(at(item, 4));
                        call(c, 0x0015_1c48, &[profile, id, 1])?;
                    }
                    remaining = sx((remaining as u32).wrapping_sub(1)) as i64;
                    if remaining == 0 {
                        break;
                    }
                    item = sx((item as u32).wrapping_add(0x38)) as u64;
                }
            }
        }
    }
    Ok(1)
}

pub fn char_options_apply_cheat_code_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let code = abi::arg64(c, 0);
    if let Ok(value) = char_options_apply_cheat_code(c, code) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_bfe8,
        char_equip_update_preview_camera_a,
        "cFEStateCharEquip_UpdatePreviewCamera",
    ),
    (
        0x0018_1ef0,
        char_select_update_rider_preview_a,
        "cFEStateCharSelect_UpdateRiderPreview",
    ),
    (
        0x0018_7d38,
        char_options_apply_cheat_code_a,
        "cFEStateOptions_ApplyCheatCode",
    ),
    (
        0x001d_43f0,
        trophy_room_on_widget_created_a,
        "cFEStateTrophyRoom_OnWidgetCreated",
    ),
    (
        0x0024_6278,
        setup_mp_widget_a,
        "cGameLoadState_SetupMPWidget",
    ),
    (
        0x0024_64e8,
        setup_qp_widget_a,
        "cGameLoadState_SetupQPWidget",
    ),
];

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0019_bfe8,
        char_equip_update_preview_camera_a,
        "cFEStateCharEquip_UpdatePreviewCamera",
    ),
    (
        0x0018_1ef0,
        char_select_update_rider_preview_a,
        "cFEStateCharSelect_UpdateRiderPreview",
    ),
    (
        0x0018_7d38,
        char_options_apply_cheat_code_a,
        "cFEStateOptions_ApplyCheatCode",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin, with the callees faked at their
// override slots (one shared gated fake per address). Fixture range 0x01900000..0x0190f000,
// gate word 0x0190f000, magic 0x4e313905.
#[cfg(test)]
#[cfg(feature = "ee-reference")]
#[allow(
    dead_code,
    unused_imports,
    unused_variables,
    unused_mut,
    unused_assignments
)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, GP, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x0190_0000;
    const GATE: u32 = 0x0190_f000;
    const MAGIC: u32 = 0x4e31_3905;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    const COUNT: u32 = DATA;
    const SEED: u32 = DATA + 4;
    const UNWIND_AT: u32 = DATA + 8;
    const RESULT: u32 = DATA + 0x10;
    const MODE: u32 = DATA + 0x14;
    const MUTATE: u32 = DATA + 0x18;
    const APPLY_CALLS: u32 = DATA + 0x1c;
    const HASH_ANSWER: u32 = DATA + 0x20;
    const PEAK_ANSWER: u32 = DATA + 0x28;
    const TRACK_ANSWER: u32 = DATA + 0x30;
    const LOCATION_ANSWER: u32 = DATA + 0x38;
    const DIFFICULTY_ANSWER: u32 = DATA + 0x40;
    const HUMAN_ANSWER: u32 = DATA + 0x48;
    const RATING_ANSWER: u32 = DATA + 0x50;
    const SHORT_NAME_ANSWER: u32 = DATA + 0x58;
    const COUNT_ANSWER: u32 = DATA + 0x60;
    const ENTRIES_COUNT: u32 = DATA + 0x68;
    const ANCESTOR_ANSWER: u32 = DATA + 0x70;
    const FEET_HASH: u32 = DATA + 0x78;
    const LEVEL_HASH: u32 = DATA + 0x7c;
    const PEAK0_HASH: u32 = DATA + 0x80;
    const PEAK1_HASH: u32 = DATA + 0x84;
    const PEAK2_HASH: u32 = DATA + 0x88;
    const FEET_PTR: u32 = DATA + 0x90;
    const LEVEL_PTR: u32 = DATA + 0x98;
    const PEAK_PTR: u32 = DATA + 0xa0;
    const ENTRY_TEXT: u32 = DATA + 0xa8;
    const HASH_CALLS: u32 = DATA + 0xac;
    const TEXT_ALLOC_CALLS: u32 = DATA + 0xb0;
    const FIND_MASK: u32 = DATA + 0xb4;

    const JOURNAL: u32 = DATA + 0x400;
    const AREA: u32 = DATA + 0x5000;
    const THIS: u32 = DATA + 0x5000;
    const RIDER: u32 = DATA + 0x6000;
    const APP: u32 = DATA + 0x7000;
    const MANAGER: u32 = DATA + 0x7100;
    const WIDGET: u32 = DATA + 0x7200;
    const WIDGET_B: u32 = DATA + 0x7600;
    const ENGINE: u32 = DATA + 0x7a00;
    const ENGINE2: u32 = DATA + 0x7b00;
    const SCREEN: u32 = DATA + 0x7c00;
    const LOCALE: u32 = DATA + 0x7d00;
    const LOCALE_TABLE: u32 = DATA + 0x7e00;
    const LOCALE_TABLE_B: u32 = DATA + 0x7f00;
    const LOCALIZED_PEAK: u32 = DATA + 0x8000;
    const LOCALIZED_FEET: u32 = DATA + 0x8100;
    const LOCALIZED_LEVEL: u32 = DATA + 0x8200;
    const TRACK_NAME: u32 = DATA + 0x8300;
    const SHORT_NAME: u32 = DATA + 0x8400;
    const TEXT: u32 = DATA + 0x8500;
    const OLD_TEXT: u32 = TEXT + 0x400;
    const OLD_TEXT_B: u32 = TEXT + 0x600;
    const OLD_LINES: u32 = TEXT + 0x800;
    const TABLE: u32 = DATA + 0x9500;
    const VTABLE_B: u32 = DATA + 0x9600;
    const GRAPHICS: u32 = DATA + 0x9700;
    const GRAPHICS_TABLE: u32 = DATA + 0x9800;
    const ALLOCATION: u32 = DATA + 0x9900;
    const ENTRIES: u32 = DATA + 0x9a00;
    const INTERFACES: u32 = DATA + 0x9c00;
    const DB_PTR: u32 = DATA + 0xa000;
    const PROFILE_PTR: u32 = DATA + 0xa100;
    const HINT: u32 = DATA + 0xa200;
    const ENTRY_POINTER: u32 = DATA + 0xa300;
    const DESCRIPTION: u32 = DATA + 0xa400;
    const ANIMATION: u32 = DATA + 0xa500;
    const ANIMATION2: u32 = DATA + 0xa600;
    const CODE: u32 = DATA + 0x1000;

    const MODE_TROPHY: u32 = 1;
    const MODE_PREVIEW: u32 = 2;
    const MODE_CAMERA: u32 = 3;
    const MODE_CHEAT: u32 = 4;
    const MODE_SETUP_MP: u32 = 5;
    const MODE_SETUP_QP: u32 = 6;

    const HASH: u32 = 0x0031_7670;
    const GET_BE: u32 = 0x0014_dc80;
    const GET_INTERFACE: u32 = 0x0014_dd58;
    const GET_RIDER_PREVIEW: u32 = 0x001a_0548;
    const SET_VISIBLE: u32 = 0x0019_e538;
    const RESET_ANIMATION: u32 = 0x0031_1a50;
    const PLAY_ANIMATION: u32 = 0x0031_28e8;
    const APPLY_TRANSFORM: u32 = 0x0019_f2d0;
    const SHOW_IMAGE: u32 = 0x001d_47a0;
    const SET_TEXT_ID: u32 = 0x003a_1000;
    const SET_STRING: u32 = 0x003a_0c50;
    const COUNT_EVENTS: u32 = 0x001c_e6f0;
    const SET_EVENT_NAME: u32 = 0x001c_e758;
    const SECTION0_ENTRY: u32 = 0x0015_6a90;
    const WIDGET_VISIBLE: u32 = 0x003a_4a88;
    const WIDGET_DISABLED: u32 = 0x003a_4a68;
    const DIRTY: u32 = 0x003a_4a08;
    const STYLE: u32 = 0x003a_5e88;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const TEXT_ALLOCATE: u32 = 0x0031_7e30;
    const EA_MEM_FREE: u32 = 0x0031_7e98;
    const LOCALE_GET: u32 = 0x0019_5eb8;
    const GET_TRACK_PEAK: u32 = 0x0014_4c98;
    const GET_TRACK_NAME: u32 = 0x0014_4bf0;
    const GET_LOCATION_ID: u32 = 0x0014_4be0;
    const GET_LOCATION_DIFFICULTY: u32 = 0x0014_4d18;
    const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
    const GET_STAT_LEVEL: u32 = 0x0014_8950;
    const GET_SHORT_NAME: u32 = 0x0014_ee58;
    const GET_BOLT_DB: u32 = 0x0014_bdb8;
    const GET_CHAR_BOLTS: u32 = 0x0014_d998;
    const GET_NUM_BOLTS: u32 = 0x0014_d988;
    const GET_CHAR_PROFILE: u32 = 0x0014_ad28;
    const IS_ANCESTOR: u32 = 0x0014_d908;
    const SET_BOLT_BOUGHT: u32 = 0x0015_1c48;
    const BUY_CHEAT_CHAR: u32 = 0x0015_8618;
    const PEAK_PASS: u32 = 0x0015_0b88;
    const SONG_COUNT: u32 = 0x0015_7350;
    const BUY_SONG: u32 = 0x0015_8558;
    const SET_PLAYLIST: u32 = 0x0015_8848;
    const COUNT_1572B0: u32 = 0x0015_72b0;
    const COUNT_1572D0: u32 = 0x0015_72d0;
    const COUNT_1572F0: u32 = 0x0015_72f0;
    const COUNT_157330: u32 = 0x0015_7330;
    const COUNT_157310: u32 = 0x0015_7310;
    const BUY_157FD0: u32 = 0x0015_7fd0;
    const BUY_1580F8: u32 = 0x0015_80f8;
    const BUY_158220: u32 = 0x0015_8220;
    const BUY_158470: u32 = 0x0015_8470;
    const BUY_158348: u32 = 0x0015_8348;
    const CAMERA_CTOR: u32 = 0x0017_6d68;
    const CAMERA_ANGLES: u32 = 0x0016_6640;
    const CAMERA_BUILD: u32 = 0x0016_6f90;
    const CAMERA_GET_VIEW: u32 = 0x0016_73a0;
    const CAMERA_DTOR: u32 = 0x0017_6da8;

    const SET_TRANSFORM: u32 = 0x0019_f3e8;
    const SET_TRANSFORM2: u32 = 0x0019_f548;
    const SIN_COS: u32 = 0x0031_be50;
    const SNAP_CHASE_VIEW: u32 = 0x0015_e050;
    const MEMSET: u32 = 0x0041_6210;
    const STRCPY1: u32 = 0x002c_2508;
    const SPRINTF1: u32 = 0x002c_26d0;
    const SPRINTF2: u32 = 0x002c_27c0;
    const SET_WIDE: u32 = 0x003a_0e90;
    const SET_WIDE_INTERNAL: u32 = 0x003a_0eb0;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WIDE_COPY: u32 = 0x003d_be20;
    const WIDE_NCOPY: u32 = 0x003d_be40;
    const VFORMAT: u32 = 0x003d_c450;
    const NUMBER: u32 = 0x003d_c148;
    const INT_FMT: u32 = 0x003d_c038;
    const UINT_FMT: u32 = 0x003d_bfd8;
    const FROM_ASCII: u32 = 0x003d_be90;
    const ASCII_LENGTH: u32 = 0x0041_6810;
    const SPRINTF: u32 = 0x0041_7828;
    const HASH_ELF: u32 = 0x0031_7618;

    fn wide(low: u32, seed: u32) -> u64 {
        let high = [0u32, 0x1234_5678, 0xffff_ffff][seed as usize % 3];
        (high as u64) << 32 | low as u64
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[(fakes::mix((seed as u64) << 8 | k as u64) % list.len() as u64) as usize]
    }

    fn clear(c: &mut Cpu) {
        for address in (DATA..GATE).step_by(4) {
            c.bus.write32(address, 0);
        }
    }

    fn put_f(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    fn put_cstr(c: &mut Cpu, address: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + bytes.len() as u32, 0);
    }

    fn put_wstr(c: &mut Cpu, address: u32, units: &[u16]) {
        for (i, &unit) in units.iter().enumerate() {
            c.bus.write16(address + 2 * i as u32, unit);
        }
        c.bus.write16(address + 2 * units.len() as u32, 0);
    }

    fn guest_cstr(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut result = Vec::new();
        let mut a = address;
        loop {
            let byte = c.bus.read8(a);
            if byte == 0 {
                return result;
            }
            result.push(byte);
            a = a.wrapping_add(1);
        }
    }

    fn hash_guest(c: &mut Cpu, address: u32) -> u32 {
        crate::ui_boundaries::str_hash_bytes(&guest_cstr(c, address))
    }

    fn table_slot(c: &mut Cpu, table: u32, slot: u32, delta: i16, target: u32) {
        c.bus.write16(table + slot, delta as u16);
        c.bus.write32(table + slot + 4, target);
    }

    fn fake_body(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < 512, "unbounded n19-5 fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let mode = c.bus.read32(MODE);
        let mutate = c.bus.read32(MUTATE);
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        fakes::fake_call(c, target);
        let mut answer = 0u64;
        match target {
            HASH => {
                if mode == MODE_CHEAT {
                    let h = c.bus.read32(HASH_CALLS);
                    c.bus.write32(HASH_CALLS, h + 1);
                    let p = args[0] as u32;
                    let slot = (h & 31) as u32;
                    for i in 0..32u32 {
                        let byte = c.bus.read8(p.wrapping_add(i));
                        c.bus.write8(JOURNAL + slot * 0x40 + i, byte);
                        if byte == 0 {
                            break;
                        }
                    }
                    answer = c.bus.read64(HASH_ANSWER);
                } else {
                    let hash = crate::ui_boundaries::str_hash(c, args[0] as u32);
                    answer = sx(hash) as u64;
                    if mutate & 1 != 0 {
                        c.bus.write32(THIS + 0x10, ENGINE2);
                        c.bus.write32(WIDGET + 0x38, 0xbad0_0000 | n);
                        c.bus.write32(LOCALE + 4, LOCALE_TABLE_B);
                    }
                }
            }
            GET_BE => {
                answer = wide(ENGINE, seed);
            }
            GET_INTERFACE => {
                let kind = args[1] as u32;
                answer = wide(INTERFACES.wrapping_add(kind.wrapping_mul(0x100)), seed);
                if mutate & 1 != 0 && mode != MODE_CHEAT {
                    c.bus.write32(THIS + 0x10, ENGINE2);
                }
            }
            GET_RIDER_PREVIEW => {
                answer = wide(RIDER, seed);
            }
            SET_VISIBLE => {
                answer = 0;
                if mutate & 2 != 0 && mode == MODE_PREVIEW {
                    c.bus.write32(THIS + 0x80, 0xfeed);
                }
            }
            RESET_ANIMATION => {
                answer = 0;
                if mutate & 2 != 0 {
                    c.bus.write32(RIDER + 0x0c, ANIMATION2);
                    let height = (c.g[GP][0] as u32).wrapping_sub(0x5a10);
                    c.bus.write32(height, (-90.5f32).to_bits());
                }
            }
            PLAY_ANIMATION => {
                answer = 0;
                if mutate & 2 != 0 {
                    c.bus.write32(RIDER + 0xccc, 0x3456);
                    c.bus.write32(THIS + 0x54, 0x4567);
                    let height = (c.g[GP][0] as u32).wrapping_sub(0x5a10);
                    c.bus.write32(height, 456.25f32.to_bits());
                }
            }
            APPLY_TRANSFORM => {
                let index = c.bus.read32(APPLY_CALLS);
                c.bus.write32(APPLY_CALLS, index + 1);
                if mode == MODE_CAMERA {
                    if index == 0 && mutate & 4 != 0 {
                        for i in 0..4u32 {
                            c.bus.write32(
                                THIS + 0xad0 + 4 * i,
                                0x4300_0000u32
                                    .wrapping_add(0x0010_0000u32.wrapping_mul(i))
                                    .wrapping_add(seed & 0xffff),
                            );
                        }
                    }
                } else if mode == MODE_PREVIEW {
                    if index == 0 && mutate & 4 != 0 {
                        c.bus.write32(THIS + 0x60, 37.5f32.to_bits());
                        c.bus.write32(THIS + 0x54, 1);
                        c.bus.write32(RIDER + 0x0c, ANIMATION2);
                        let height = (c.g[GP][0] as u32).wrapping_sub(0x5a10);
                        c.bus.write32(height, 4100.5f32.to_bits());
                    }
                }
            }
            SHOW_IMAGE | SET_TEXT_ID | SET_STRING | SET_EVENT_NAME => {
                answer = fakes::mix((target as u64) << 32 ^ n as u64) | 1;
            }
            COUNT_EVENTS => {
                answer = c.bus.read64(COUNT_ANSWER);
                if mutate & 8 != 0 {
                    c.bus.write32(THIS + 0x54, 1);
                    c.bus.write32(THIS + 0x58, 3);
                }
            }
            SECTION0_ENTRY => {
                answer = wide(ENTRY_POINTER, seed);
            }
            WIDGET_VISIBLE | WIDGET_DISABLED => {
                answer = 0;
                if mutate & 16 != 0 && target == WIDGET_VISIBLE {
                    c.bus.write32(WIDGET + 8, VTABLE_B);
                }
            }
            BUY_CHEAT_CHAR | PEAK_PASS | BUY_SONG | SET_PLAYLIST | BUY_157FD0 | BUY_1580F8
            | BUY_158220 | BUY_158470 | BUY_158348 | SET_BOLT_BOUGHT => {
                answer = 0;
            }
            SONG_COUNT | COUNT_1572B0 | COUNT_1572D0 | COUNT_1572F0 | COUNT_157330
            | COUNT_157310 => {
                answer = c.bus.read64(COUNT_ANSWER);
            }
            GET_BOLT_DB => {
                answer = wide(DB_PTR, seed);
            }
            GET_CHAR_BOLTS => {
                answer = wide(ENTRIES, seed);
            }
            GET_NUM_BOLTS => {
                answer = c.bus.read64(ENTRIES_COUNT);
            }
            GET_CHAR_PROFILE => {
                answer = wide(PROFILE_PTR, seed);
            }
            IS_ANCESTOR => {
                answer = c.bus.read64(ANCESTOR_ANSWER);
            }
            GET_TRACK_PEAK => {
                answer = c.bus.read64(PEAK_ANSWER);
            }
            GET_TRACK_NAME => {
                answer = c.bus.read64(TRACK_ANSWER);
                if mutate & 32 != 0 {
                    c.bus.write16(LOCALIZED_PEAK, 0x1234);
                    c.bus.write8(TRACK_NAME, 0x80);
                }
            }
            GET_LOCATION_ID => {
                answer = c.bus.read64(LOCATION_ANSWER);
            }
            GET_LOCATION_DIFFICULTY => {
                answer = c.bus.read64(DIFFICULTY_ANSWER);
            }
            GET_HUMAN_RIDER => {
                answer = c.bus.read64(HUMAN_ANSWER);
            }
            GET_STAT_LEVEL => {
                answer = c.bus.read64(RATING_ANSWER);
            }
            GET_SHORT_NAME => {
                answer = c.bus.read64(SHORT_NAME_ANSWER);
            }
            DIRTY => {
                answer = 0;
                if mutate & 128 != 0 {
                    c.bus.write32(WIDGET + 8, VTABLE_B);
                }
            }
            STYLE | EA_MEM_FREE => {
                answer = 0;
            }
            COUNT_LINES => {
                answer = 1;
            }
            TEXT_ALLOCATE => {
                let index = c.bus.read32(TEXT_ALLOC_CALLS);
                c.bus.write32(TEXT_ALLOC_CALLS, index + 1);
                answer = wide(TEXT + 0x100 * index, seed);
            }
            LOCALE_GET => {
                let hash = args[1] as u32;
                if hash == c.bus.read32(FEET_HASH) {
                    answer = c.bus.read64(FEET_PTR);
                } else if hash == c.bus.read32(LEVEL_HASH) {
                    answer = c.bus.read64(LEVEL_PTR);
                } else {
                    answer = c.bus.read64(PEAK_PTR);
                }
                if mutate & 64 != 0 {
                    c.bus.write16(LOCALIZED_FEET, 0x1234);
                }
            }
            CAMERA_CTOR => {
                let base = args[0] as u32;
                for offset in (0..0x390).step_by(4) {
                    c.bus.write32(base + offset, 0);
                }
                answer = 0;
            }
            CAMERA_ANGLES | CAMERA_BUILD | CAMERA_DTOR => {
                answer = 0;
            }
            CAMERA_GET_VIEW => {
                let output = args[0] as u32;
                let algorithm = args[1] as u32;
                for i in 0..4u32 {
                    let position = c.bus.read32(algorithm + 0x40 + 4 * i);
                    c.bus.write32(output + 4 * i, position);
                    c.bus
                        .write32(output + 0x10 + 4 * i, [0u32, 0, 0, 0x3f80_0000][i as usize]);
                }
                answer = 0;
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! gated_fakes {
        ($(($name:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $old);
                    }
                    fake_body(c, $address);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_0014dc80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_001a0548,
            ee::s03::OVERRIDE_001A0548,
            ee::s03::f_001a0548__generated,
            0x001a_0548
        ),
        (
            fake_0019e538,
            ee::s03::OVERRIDE_0019E538,
            ee::s03::f_0019e538__generated,
            0x0019_e538
        ),
        (
            fake_00311a50,
            ee::s10::OVERRIDE_00311A50,
            ee::s10::f_00311a50__generated,
            0x0031_1a50
        ),
        (
            fake_003128e8,
            ee::s10::OVERRIDE_003128E8,
            ee::s10::f_003128e8__generated,
            0x0031_28e8
        ),
        (
            fake_0019f2d0,
            ee::s03::OVERRIDE_0019F2D0,
            ee::s03::f_0019f2d0__generated,
            0x0019_f2d0
        ),
        (
            fake_001d47a0,
            ee::s04::OVERRIDE_001D47A0,
            ee::s04::f_001d47a0__generated,
            0x001d_47a0
        ),
        (
            fake_003a1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003a0c50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_001ce6f0,
            ee::s04::OVERRIDE_001CE6F0,
            ee::s04::f_001ce6f0__generated,
            0x001c_e6f0
        ),
        (
            fake_001ce758,
            ee::s04::OVERRIDE_001CE758,
            ee::s04::f_001ce758__generated,
            0x001c_e758
        ),
        (
            fake_00156a90,
            ee::s01::OVERRIDE_00156A90,
            ee::s01::f_00156a90__generated,
            0x0015_6a90
        ),
        (
            fake_003a4a88,
            ee::s13::OVERRIDE_003A4A88,
            ee::s13::f_003a4a88__generated,
            0x003a_4a88
        ),
        (
            fake_003a4a68,
            ee::s13::OVERRIDE_003A4A68,
            ee::s13::f_003a4a68__generated,
            0x003a_4a68
        ),
        (
            fake_00158618,
            ee::s01::OVERRIDE_00158618,
            ee::s01::f_00158618__generated,
            0x0015_8618
        ),
        (
            fake_00150b88,
            ee::s01::OVERRIDE_00150B88,
            ee::s01::f_00150b88__generated,
            0x0015_0b88
        ),
        (
            fake_00157350,
            ee::s01::OVERRIDE_00157350,
            ee::s01::f_00157350__generated,
            0x0015_7350
        ),
        (
            fake_00158558,
            ee::s01::OVERRIDE_00158558,
            ee::s01::f_00158558__generated,
            0x0015_8558
        ),
        (
            fake_00158848,
            ee::s01::OVERRIDE_00158848,
            ee::s01::f_00158848__generated,
            0x0015_8848
        ),
        (
            fake_001572b0,
            ee::s01::OVERRIDE_001572B0,
            ee::s01::f_001572b0__generated,
            0x0015_72b0
        ),
        (
            fake_001572d0,
            ee::s01::OVERRIDE_001572D0,
            ee::s01::f_001572d0__generated,
            0x0015_72d0
        ),
        (
            fake_001572f0,
            ee::s01::OVERRIDE_001572F0,
            ee::s01::f_001572f0__generated,
            0x0015_72f0
        ),
        (
            fake_00157330,
            ee::s01::OVERRIDE_00157330,
            ee::s01::f_00157330__generated,
            0x0015_7330
        ),
        (
            fake_00157310,
            ee::s01::OVERRIDE_00157310,
            ee::s01::f_00157310__generated,
            0x0015_7310
        ),
        (
            fake_00157fd0,
            ee::s01::OVERRIDE_00157FD0,
            ee::s01::f_00157fd0__generated,
            0x0015_7fd0
        ),
        (
            fake_001580f8,
            ee::s01::OVERRIDE_001580F8,
            ee::s01::f_001580f8__generated,
            0x0015_80f8
        ),
        (
            fake_00158220,
            ee::s01::OVERRIDE_00158220,
            ee::s01::f_00158220__generated,
            0x0015_8220
        ),
        (
            fake_00158470,
            ee::s01::OVERRIDE_00158470,
            ee::s01::f_00158470__generated,
            0x0015_8470
        ),
        (
            fake_00158348,
            ee::s01::OVERRIDE_00158348,
            ee::s01::f_00158348__generated,
            0x0015_8348
        ),
        (
            fake_0014bdb8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            fake_0014d998,
            ee::s01::OVERRIDE_0014D998,
            ee::s01::f_0014d998__generated,
            0x0014_d998
        ),
        (
            fake_0014d988,
            ee::s01::OVERRIDE_0014D988,
            ee::s01::f_0014d988__generated,
            0x0014_d988
        ),
        (
            fake_0014ad28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            fake_0014d908,
            ee::s01::OVERRIDE_0014D908,
            ee::s01::f_0014d908__generated,
            0x0014_d908
        ),
        (
            fake_00151c48,
            ee::s01::OVERRIDE_00151C48,
            ee::s01::f_00151c48__generated,
            0x0015_1c48
        ),
        (
            fake_00144c98,
            ee::s01::OVERRIDE_00144C98,
            ee::s01::f_00144c98__generated,
            0x0014_4c98
        ),
        (
            fake_00144bf0,
            ee::s01::OVERRIDE_00144BF0,
            ee::s01::f_00144bf0__generated,
            0x0014_4bf0
        ),
        (
            fake_00144be0,
            ee::s01::OVERRIDE_00144BE0,
            ee::s01::f_00144be0__generated,
            0x0014_4be0
        ),
        (
            fake_00144d18,
            ee::s01::OVERRIDE_00144D18,
            ee::s01::f_00144d18__generated,
            0x0014_4d18
        ),
        (
            fake_00146e98,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00148950,
            ee::s01::OVERRIDE_00148950,
            ee::s01::f_00148950__generated,
            0x0014_8950
        ),
        (
            fake_0014ee58,
            ee::s01::OVERRIDE_0014EE58,
            ee::s01::f_0014ee58__generated,
            0x0014_ee58
        ),
        (
            fake_003a4a08,
            ee::s13::OVERRIDE_003A4A08,
            ee::s13::f_003a4a08__generated,
            0x003a_4a08
        ),
        (
            fake_003a5e88,
            ee::s13::OVERRIDE_003A5E88,
            ee::s13::f_003a5e88__generated,
            0x003a_5e88
        ),
        (
            fake_003a0b90,
            ee::s13::OVERRIDE_003A0B90,
            ee::s13::f_003a0b90__generated,
            0x003a_0b90
        ),
        (
            fake_00317e30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_00195eb8,
            ee::s02::OVERRIDE_00195EB8,
            ee::s02::f_00195eb8__generated,
            0x0019_5eb8
        ),
        (
            fake_00176d68,
            ee::s02::OVERRIDE_00176D68,
            ee::s02::f_00176d68__generated,
            0x0017_6d68
        ),
        (
            fake_00166640,
            ee::s02::OVERRIDE_00166640,
            ee::s02::f_00166640__generated,
            0x0016_6640
        ),
        (
            fake_00166f90,
            ee::s02::OVERRIDE_00166F90,
            ee::s02::f_00166f90__generated,
            0x0016_6f90
        ),
        (
            fake_001673a0,
            ee::s02::OVERRIDE_001673A0,
            ee::s02::f_001673a0__generated,
            0x0016_73a0
        ),
        (
            fake_00176da8,
            ee::s02::OVERRIDE_00176DA8,
            ee::s02::f_00176da8__generated,
            0x0017_6da8
        ),
    );

    macro_rules! real_fns {
        ($(($name:ident, $slot:path, $old:path)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $old);
                    }
                    $old(c);
                }
            )*
            fn install_real() {
                $(fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name));)*
            }
        };
    }

    real_fns!(
        (
            real_0019f3e8,
            ee::s03::OVERRIDE_0019F3E8,
            ee::s03::f_0019f3e8__generated
        ),
        (
            real_0019f548,
            ee::s03::OVERRIDE_0019F548,
            ee::s03::f_0019f548__generated
        ),
        (
            real_0031be50,
            ee::s10::OVERRIDE_0031BE50,
            ee::s10::f_0031be50__generated
        ),
        (
            real_0015e050,
            ee::s01::OVERRIDE_0015E050,
            ee::s01::f_0015e050__generated
        ),
        (
            real_002c27c0,
            ee::s08::OVERRIDE_002C27C0,
            ee::s08::f_002c27c0__generated
        ),
        (
            real_002c26d0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated
        ),
        (
            real_002c2508,
            ee::s08::OVERRIDE_002C2508,
            ee::s08::f_002c2508__generated
        ),
        (
            real_00416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated
        ),
        (
            real_003a0e90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated
        ),
        (
            real_003a0eb0,
            ee::s13::OVERRIDE_003A0EB0,
            ee::s13::f_003a0eb0__generated
        ),
        (
            real_003a0b38,
            ee::s13::OVERRIDE_003A0B38,
            ee::s13::f_003a0b38__generated
        ),
        (
            real_003dbe20,
            ee::s14::OVERRIDE_003DBE20,
            ee::s14::f_003dbe20__generated
        ),
        (
            real_003dbe40,
            ee::s14::OVERRIDE_003DBE40,
            ee::s14::f_003dbe40__generated
        ),
        (
            real_003dbca0,
            ee::s14::OVERRIDE_003DBCA0,
            ee::s14::f_003dbca0__generated
        ),
        (
            real_003dc450,
            ee::s14::OVERRIDE_003DC450,
            ee::s14::f_003dc450__generated
        ),
        (
            real_003dc148,
            ee::s14::OVERRIDE_003DC148,
            ee::s14::f_003dc148__generated
        ),
        (
            real_003dc038,
            ee::s14::OVERRIDE_003DC038,
            ee::s14::f_003dc038__generated
        ),
        (
            real_003dbfd8,
            ee::s14::OVERRIDE_003DBFD8,
            ee::s14::f_003dbfd8__generated
        ),
        (
            real_003dbe90,
            ee::s14::OVERRIDE_003DBE90,
            ee::s14::f_003dbe90__generated
        ),
        (
            real_00416810,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated
        ),
        (
            real_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated
        ),
        (
            real_00317618,
            ee::s10::OVERRIDE_00317618,
            ee::s10::f_00317618__generated
        ),
    );

    fn install() {
        install_fakes();
        install_real();
    }

    fn machine(c: &mut Cpu, seed: u32, salt: u64) {
        fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        difftest::elf_image(c);
        install();
        clear(c);
        for offset in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
    }

    fn keep(_c: &mut Cpu, _record: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    // ----- cFEStateTrophyRoom_OnWidgetCreated (0x001d43f0) --------------------------------

    fn trophy_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x001d_43f0);
        c.bus.write32(MODE, MODE_TROPHY);
        c.bus
            .write32(MUTATE, if seed % 8 == 0 { 8 | 16 } else { 0 });
        c.bus
            .write32(UNWIND_AT, if seed < 160 { u32::MAX } else { seed % 12 });
        let labels: Vec<u32> = {
            let mut v = vec![0x004a_1fe8, 0x004a_1ff0, 0x0046_6e60, 0];
            for i in 0..6u32 {
                v.push(c.bus.read32(0x0044_1600 + 4 * i));
            }
            for i in 0..6u32 {
                v.push(c.bus.read32(0x0044_1618 + 4 * i));
            }
            v
        };
        let label = sel(seed, 1, &labels);
        let name_hash = if label == 0 { 0 } else { hash_guest(c, label) };
        c.bus.write32(WIDGET + 0x38, name_hash);
        c.bus.write32(WIDGET + 8, TABLE);
        c.bus.write32(WIDGET_B + 8, TABLE);
        for (table, delta) in [(TABLE, 16i16), (VTABLE_B, -16i16)] {
            table_slot(c, table, 0x48, delta, WIDGET_VISIBLE);
            table_slot(c, table, 0x40, -delta, WIDGET_DISABLED);
        }
        c.bus.write32(THIS + 0x54, sel(seed, 2, &[0u32, 1, 2, 3]));
        c.bus
            .write32(THIS + 0x58, sel(seed, 3, &[0u32, 1, 2, 3, 4, 0xffff_ffff]));
        c.bus.write32(THIS + 0x9c, seed);
        c.bus.write32(THIS + 0x48, WIDGET);
        c.bus.write32(THIS + 0x4c, WIDGET);
        c.bus.write64(
            COUNT_ANSWER,
            sel(
                seed,
                4,
                &[0u64, 1, 2, 3, 5, 6, u64::MAX, 0x1_0000_0001, 0x8000_0000],
            ),
        );
        c.bus.write32(ENTRY_POINTER, DESCRIPTION);
        c.bus.write32(DESCRIPTION, DATA + 0x800);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        c.g[A2][0] = wide(0x1234, seed + 2);
        c.g[A3][0] = wide(0x5678, seed + 3);
        c.pc = 0x001d_43f0;
    }

    #[test]
    fn trophy_room_on_widget_created_boundary() {
        fn old(c: &mut Cpu) {
            ee::s04::f_001d43f0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn typed(c: &mut Cpu) {
            trophy_room_on_widget_created_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(old, typed, 192, &|c, seed| trophy_setup(c, seed), keep, &[]);
    }

    // ----- cFEStateCharSelect_UpdateRiderPreview (0x00181ef0) -----------------------------

    fn preview_setup(c: &mut Cpu, seed: u32, unwind: bool) {
        machine(c, seed, 0x0018_1ef0);
        c.bus.write32(MODE, MODE_PREVIEW);
        c.bus.write32(MUTATE, if seed % 4 == 0 { 2 | 4 } else { 2 });
        c.bus.write32(APPLY_CALLS, 0);
        if unwind {
            c.bus.write32(UNWIND_AT, seed % 8);
        }
        let app_slot = GAME_GP.wrapping_sub(0x848);
        c.bus.write32(app_slot, APP);
        c.bus.write32(APP + 0x7c, MANAGER);
        let degrees = GAME_GP.wrapping_sub(0x5a14);
        c.bus.write32(degrees, 0.017_453_292f32.to_bits());
        let height = GAME_GP.wrapping_sub(0x5a10);
        c.bus.write32(height, 123.5f32.to_bits());
        c.bus
            .write32(THIS + 0x44, sel(seed, 1, &[0u32, 1, 0x80, 0xff]));
        c.bus
            .write32(THIS + 0x54, sel(seed, 2, &[0u32, 1, 0x8000_0000]));
        c.bus.write32(
            THIS + 0x60,
            sel(
                seed,
                3,
                &[0.0f32, 80.0, -100.0, 260.0, -460.0, 620.0, -820.0, 1700.0],
            )
            .to_bits(),
        );
        c.bus
            .write32(THIS + 0x80, sel(seed, 4, &[0u32, 1, 0x8000_0000]));
        c.bus
            .write32(RIDER, sel(seed, 5, &[0u32, 9, 10, 0xffff_ffff]));
        c.bus
            .write32(RIDER + 0xcb8, sel(seed, 6, &[0u32, 1, 0x8000_0000]));
        c.bus
            .write32(RIDER + 0xcb4, sel(seed, 7, &[0u32, 1, 0xffff_ffff]));
        c.bus
            .write32(RIDER + 0x0c, sel(seed, 8, &[0u32, ANIMATION, ANIMATION2]));
        c.bus.write32(RIDER + 0xccc, 0x1357);
        for (i, axis) in [0x004f_f140u32, 0x004f_f150, 0x004f_f160]
            .into_iter()
            .enumerate()
        {
            for lane in 0..3u32 {
                let value = if seed / 8 % 2 == 0 {
                    if i == lane as usize {
                        1.0f32
                    } else {
                        0.0
                    }
                } else {
                    ((seed % 7) as f32 - 3.0) * 0.125 + (i + lane as usize + 1) as f32 * -0.25
                };
                put_f(c, axis + 4 * lane, value);
            }
        }
        c.g[A0][0] = wide(THIS, seed);
        c.pc = 0x0018_1ef0;
    }

    fn preview_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            SET_TRANSFORM | SET_TRANSFORM2 | SIN_COS | SNAP_CHASE_VIEW => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn char_select_update_rider_preview_boundary() {
        fn old(c: &mut Cpu) {
            ee::s02::f_00181ef0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn typed(c: &mut Cpu) {
            char_select_update_rider_preview_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old,
            typed,
            192,
            &|c, seed| preview_setup(c, seed, false),
            preview_map,
            &[],
        );
        fakes::boundary_mapped(
            old,
            typed,
            48,
            &|c, seed| preview_setup(c, seed, true),
            preview_map,
            &[],
        );
    }

    // ----- cFEStateCharEquip_UpdatePreviewCamera (0x0019bfe8) -----------------------------

    fn camera_setup(c: &mut Cpu, seed: u32, unwind: bool) {
        machine(c, seed, 0x0019_bfe8);
        c.bus.write32(MODE, MODE_CAMERA);
        c.bus.write32(MUTATE, if seed % 4 == 0 { 4 } else { 0 });
        c.bus.write32(APPLY_CALLS, 0);
        if unwind {
            c.bus.write32(UNWIND_AT, seed % 10);
        }
        let gp = |offset: u32| GAME_GP.wrapping_sub(offset);
        c.bus.write32(gp(0x5980), 0x3c8e_fa36);
        c.bus.write32(gp(0x597c), 0x4008_d576);
        c.bus.write32(gp(0x5978), 0x4032_b8c4);
        c.bus.write32(gp(0x5990), 0x3e4c_cccd);
        c.bus.write32(gp(0x5984), 0x3e4c_cccd);
        c.bus.write32(gp(0x5994), 0xc422_8000);
        c.bus.write32(gp(0x5998), 0xc422_8000);
        c.bus.write32(gp(0x599c), 0xc486_3000);
        c.bus.write32(gp(0x59a0), 0x4384_e000);
        c.bus.write32(gp(0x5988), 0xc486_3000);
        c.bus.write32(gp(0x598c), 0x4384_e000);
        c.bus.write32(gp(0x5974), 0x3edf_66f4);
        c.bus.write32(gp(0x848), APP);
        c.bus.write32(APP + 0x7c, MANAGER);
        c.bus
            .write32(THIS + 0x44, sel(seed, 1, &[0u32, 1, 0x80, 0xff]));
        put_f(
            c,
            THIS + 0xaa4,
            sel(seed, 2, &[0.0f32, 0.5, 1.0, -0.5, 0.25]),
        );
        put_f(
            c,
            THIS + 0xaa8,
            sel(seed, 3, &[-1.0f32, 0.0, 0.5, 1.5, -0.25]),
        );
        put_f(
            c,
            THIS + 0xaac,
            sel(
                seed,
                4,
                &[0.0f32, 80.0, -100.0, 260.0, -460.0, 620.0, -820.0, 1700.0],
            ),
        );
        put_f(
            c,
            THIS + 0xab0,
            sel(
                seed,
                5,
                &[0.0f32, 359.0, 359.5, 360.0, 100.0, -1.0, 1.0e6, 721.0],
            ),
        );
        c.bus.write32(
            THIS + 0xae0,
            sel(seed, 6, &[0u32, 1, 2, 3, 4, 5, 0xffff_ffff]),
        );
        let state = sel(seed, 6, &[0u32, 1, 2, 3, 4, 5, 0xffff_ffff]);
        let near = seed % 3 == 0;
        let (cam_a, cam_b) = if near && state == 3 {
            (
                [-250.0f32, -650.0, -215.0, 1.0],
                [-100.0f32, 45.0, 15.0, 1.0],
            )
        } else if near && state == 4 {
            let zoom = FpuF32(c.bus.read32(THIS + 0xaa4));
            let pitch = FpuF32(c.bus.read32(THIS + 0xaa8));
            let y_off = zoom * FpuF32::from_f32(320.0);
            let z_off = (pitch * zoom) * FpuF32::from_f32(65.0);
            (
                [
                    -105.0f32,
                    (y_off + FpuF32::from_f32(-100.0)).to_f32(),
                    (z_off + FpuF32::from_f32(-80.0)).to_f32(),
                    1.0,
                ],
                [265.75f32, -1073.5, -232.0, 1.0],
            )
        } else {
            (
                [
                    (seed as f32 % 17.0) - 8.0,
                    (seed as f32 % 13.0) - 6.0,
                    (seed as f32 % 11.0) - 5.0,
                    (seed as f32 % 7.0) - 3.0,
                ],
                [
                    (seed as f32 % 19.0) - 9.0,
                    (seed as f32 % 23.0) - 11.0,
                    (seed as f32 % 29.0) - 14.0,
                    (seed as f32 % 5.0) - 2.0,
                ],
            )
        };
        for i in 0..4u32 {
            put_f(c, THIS + 0xac0 + 4 * i, cam_a[i as usize]);
            put_f(c, THIS + 0xad0 + 4 * i, cam_b[i as usize]);
        }
        c.bus
            .write32(RIDER, sel(seed, 7, &[0u32, 9, 10, 0xffff_ffff]));
        c.bus
            .write32(RIDER + 0xcb8, sel(seed, 8, &[0u32, 1, 0x8000_0000]));
        c.bus
            .write32(RIDER + 0xcb4, sel(seed, 9, &[0u32, 1, 0xffff_ffff]));
        for (i, axis) in [0x004f_f140u32, 0x004f_f150, 0x004f_f160]
            .into_iter()
            .enumerate()
        {
            for lane in 0..3u32 {
                let value = if seed / 8 % 2 == 0 {
                    if i == lane as usize {
                        1.0f32
                    } else {
                        0.0
                    }
                } else {
                    ((seed % 7) as f32 - 3.0) * 0.125 + (i + lane as usize + 1) as f32 * -0.25
                };
                put_f(c, axis + 4 * lane, value);
            }
        }
        c.g[A0][0] = wide(THIS, seed);
        c.pc = 0x0019_bfe8;
    }

    #[test]
    fn char_equip_update_preview_camera_boundary() {
        fn old(c: &mut Cpu) {
            ee::s03::f_0019bfe8__generated(c);
        }
        fn typed(c: &mut Cpu) {
            char_equip_update_preview_camera_a(c);
        }
        fakes::boundary_mapped(
            old,
            typed,
            192,
            &|c, seed| camera_setup(c, seed, false),
            preview_map,
            &[],
        );
        fakes::boundary_mapped(
            old,
            typed,
            64,
            &|c, seed| camera_setup(c, seed, true),
            preview_map,
            &[],
        );
    }

    // ----- cFEStateOptions_ApplyCheatCode (0x00187d38) ------------------------------------

    fn cheat_hashes() -> Vec<u32> {
        let mut v: Vec<u32> = OC831_CHEAT_CHARS.iter().map(|e| e.0).collect();
        v.extend([0x082d_e683, 0x04b1_ff67, 0x061f_9f02]);
        v.extend(OC831_BUY_ALL.iter().map(|e| e.0));
        v.extend([0x0bcf_3974, 0x0706_94d5, 0x1234_5678]);
        v
    }

    fn cheat_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x0018_7d38);
        c.bus.write32(MODE, MODE_CHEAT);
        c.bus.write32(HASH_CALLS, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 216 { u32::MAX } else { seed % 12 });
        let hashes = cheat_hashes();
        let n = hashes.len() as u32;
        let v = seed / n;
        c.bus
            .write64(HASH_ANSWER, hashes[(seed % n) as usize] as u64);
        let count = (v % 4) as u64;
        c.bus.write64(COUNT_ANSWER, count);
        let entries = [0u64, 1, 3, 4][(v % 4) as usize];
        c.bus.write64(ENTRIES_COUNT, entries);
        c.bus.write64(ANCESTOR_ANSWER, ((v / 4) % 2) as u64);
        for k in 0..4u32 {
            let entry = ENTRIES + 0x38 * k;
            c.bus.write8(entry + 2, ((seed + 3 * v + k) % 5) as u8);
            c.bus.write16(entry + 4, (0x100 + seed + k) as u16);
        }
        let board_group = GAME_GP.wrapping_sub(0x1f10);
        c.bus.write32(board_group, 0x1234_5678);
        let code = format!("ChEaT_CoDe_AbC{}", (seed % 10));
        put_cstr(c, CODE, code.as_bytes());
        c.g[A0][0] = wide(CODE, seed);
        c.pc = 0x0018_7d38;
    }

    fn cheat_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            STRCPY | LOWERCASE => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn char_options_apply_cheat_code_boundary() {
        fn old(c: &mut Cpu) {
            ee::s02::f_00187d38__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn typed(c: &mut Cpu) {
            char_options_apply_cheat_code_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old,
            typed,
            260,
            &|c, seed| cheat_setup(c, seed),
            cheat_map,
            &[],
        );
    }

    // ----- cGameLoadState_SetupMPWidget (0x00246278) / SetupQPWidget (0x002464e8) -----------

    const STRCPY: u32 = 0x0041_66f4;
    const LOWERCASE: u32 = 0x002c_2868;

    fn text_storage_setup(c: &mut Cpu, seed: u32) {
        let mask = (seed / 2) % 4;
        c.bus.write32(WIDGET + 0xa8, 3);
        c.bus.write32(
            WIDGET + 0xac,
            if mask & 1 == 0 {
                0
            } else if seed / 8 % 2 == 0 {
                OLD_LINES
            } else {
                OLD_TEXT
            },
        );
        c.bus
            .write32(WIDGET + 0xb4, if mask & 2 == 0 { 0 } else { OLD_TEXT });
        c.bus.write16(WIDGET + 0xb8, 17);
        c.bus.write16(WIDGET + 0xba, 9);
        c.bus.write32(OLD_LINES, OLD_TEXT);
        for pointer in [OLD_TEXT, OLD_TEXT_B] {
            c.bus.write16(pointer, b'O' as u16);
            c.bus.write16(pointer + 2, 0);
        }
    }

    fn setup_text_widgets(c: &mut Cpu, seed: u32) {
        for (table, base_delta) in [(TABLE, 16i16), (VTABLE_B, -16i16)] {
            let delta = sel(seed, 30, &[base_delta, 4, -4, 0]);
            table_slot(c, table, 0x48, delta, WIDGET_VISIBLE);
            table_slot(c, table, 0x40, -delta, WIDGET_DISABLED);
            table_slot(c, table, 0x28, delta, DIRTY);
            table_slot(c, table, 0xc0, -delta, STYLE);
        }
        c.bus.write32(WIDGET + 8, TABLE);
        c.bus.write32(WIDGET_B + 8, VTABLE_B);
        text_storage_setup(c, seed);
    }

    fn setup_localization(c: &mut Cpu, seed: u32) {
        let app_slot = GAME_GP.wrapping_sub(0x848);
        c.bus.write32(app_slot, APP);
        c.bus.write32(APP + 0x8c, LOCALE);
        c.bus.write32(LOCALE + 4, LOCALE_TABLE);
        for (table, delta) in [(LOCALE_TABLE, 0x10i16), (LOCALE_TABLE_B, -12i16)] {
            c.bus.write16(table + 0x20, delta as u16);
            c.bus.write32(table + 0x24, LOCALE_GET);
        }
        let hashes = [
            (
                FEET_HASH,
                crate::ui_boundaries::str_hash_bytes(b"kT_OVRCMNNumberOfFeet"),
            ),
            (
                LEVEL_HASH,
                crate::ui_boundaries::str_hash_bytes(b"kT_OVRCMNLevelNum"),
            ),
            (
                PEAK0_HASH,
                crate::ui_boundaries::str_hash_bytes(b"kT_Peak1name"),
            ),
            (
                PEAK1_HASH,
                crate::ui_boundaries::str_hash_bytes(b"kT_Peak2name"),
            ),
            (
                PEAK2_HASH,
                crate::ui_boundaries::str_hash_bytes(b"kT_Peak3name"),
            ),
        ];
        for (address, hash) in hashes {
            c.bus.write32(address, hash);
        }
        let peak_units: Vec<u16> = if seed % 2 == 0 {
            vec![b'P' as u16, 0x3042, b'k' as u16]
        } else {
            vec![b'Q' as u16, b'1' as u16]
        };
        put_wstr(c, LOCALIZED_PEAK, &peak_units);
        put_wstr(
            c,
            LOCALIZED_FEET,
            &"%d feet".encode_utf16().collect::<Vec<_>>(),
        );
        put_wstr(
            c,
            LOCALIZED_LEVEL,
            &" %d".encode_utf16().collect::<Vec<_>>(),
        );
        let peak_pointer = [
            wide(LOCALIZED_PEAK, seed),
            0,
            0x1_0000_0000,
            wide(LOCALIZED_PEAK, seed + 1),
        ][(seed / 2) as usize % 4];
        c.bus.write64(PEAK_PTR, peak_pointer);
        c.bus.write64(FEET_PTR, wide(LOCALIZED_FEET, seed));
        c.bus.write64(LEVEL_PTR, wide(LOCALIZED_LEVEL, seed));
        let track = if seed % 2 == 0 {
            vec![b'T' as u8, 0x80, 0xff, 0]
        } else {
            b"Alpine".to_vec()
        };
        put_cstr(c, TRACK_NAME, &track);
        let track_pointer = [
            wide(TRACK_NAME, seed),
            0,
            0x1_0000_0000,
            wide(TRACK_NAME, seed + 1),
        ][(seed / 2 + 1) as usize % 4];
        c.bus.write64(TRACK_ANSWER, track_pointer);
        put_cstr(c, SHORT_NAME, b"Rider");
        c.bus.write64(SHORT_NAME_ANSWER, wide(SHORT_NAME, seed));
    }

    fn setup_mp_setup(c: &mut Cpu, seed: u32, unwind: bool) {
        machine(c, seed, 0x0024_6278);
        c.bus.write32(MODE, MODE_SETUP_MP);
        c.bus
            .write32(MUTATE, if seed % 6 == 0 { 1 | 32 | 128 } else { 0 });
        c.bus.write32(TEXT_ALLOC_CALLS, 0);
        if unwind {
            c.bus.write32(UNWIND_AT, seed % 16);
        }
        setup_text_widgets(c, seed);
        setup_localization(c, seed);
        c.bus
            .write64(PEAK_ANSWER, sel(seed, 10, &[0u64, 1, 2, 3, 4, u64::MAX]));
        let mode_byte = sel(seed, 11, &[0u8, 1, 2, 3, 4, 5, 6, 7, 0xff]);
        c.bus.write8(0x0053_5c10, mode_byte);
        let names = [
            0x0047_ba48u32,
            0x0047_ba88,
            0x0047_baa0,
            0x0047_bab0,
            0x0047_bac0,
            0x0047_bad0,
            0x0047_bc18,
        ];
        let key = names[sel(seed, 12, &[0usize, 1, 2, 3, 4, 5, 6])];
        let id = hash_guest(c, key);
        c.bus.write32(WIDGET + 0x38, id);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        c.g[A2][0] = wide(0x1234, seed + 2);
        c.g[A3][0] = wide(0x5678, seed + 3);
        c.pc = 0x0024_6278;
    }

    fn setup_qp_setup(c: &mut Cpu, seed: u32, unwind: bool) {
        machine(c, seed, 0x0024_64e8);
        c.bus.write32(MODE, MODE_SETUP_QP);
        c.bus
            .write32(MUTATE, if seed % 6 == 0 { 1 | 32 | 128 } else { 0 });
        c.bus.write32(TEXT_ALLOC_CALLS, 0);
        if unwind {
            c.bus.write32(UNWIND_AT, seed % 24);
        }
        setup_text_widgets(c, seed);
        setup_localization(c, seed);
        c.bus.write32(0x0047_bb28 + 4 * 3, 0xffff_fffe);
        c.bus.write32(0x0047_bae0 + 4 * 1, 0x8000_0000);
        c.bus
            .write64(PEAK_ANSWER, sel(seed, 10, &[0u64, 1, 2, 3, 4, u64::MAX]));
        c.bus
            .write64(LOCATION_ANSWER, sel(seed, 11, &[0u64, 1, 2, 3, 8, 15, 16]));
        c.bus.write64(
            DIFFICULTY_ANSWER,
            sel(seed, 12, &[0u64, 1, 2, 3, 4, u64::MAX]),
        );
        c.bus.write64(HUMAN_ANSWER, sel(seed, 13, &[0u64, 1, 2, 3]));
        c.bus.write64(
            RATING_ANSWER,
            sel(seed, 14, &[0u64, 1, 5, 100, 0xffff_ffff, 0x8000_0000]),
        );
        let human = c.bus.read64(HUMAN_ANSWER) as u32;
        let flags_address = 0x0053_08b8u32.wrapping_add(human.wrapping_mul(12));
        let flags = if seed % 2 == 0 { 0x2 } else { 0x0 };
        c.bus.write32(flags_address, flags);
        c.bus
            .write32(THIS + 0x48, if seed % 3 == 0 { 0 } else { HINT });
        c.bus
            .write32(HINT + 0x10, if seed % 5 == 0 { 0 } else { 0x8123_4567 });
        let mode_byte = sel(seed, 15, &[0u8, 1, 2, 3, 4, 5, 6, 7, 8, 0xff]);
        c.bus.write8(0x0053_5c10, mode_byte);
        let key = match seed % 8 {
            0 => 0x0047_bb70u32,
            1 => sel(
                seed,
                16,
                &[
                    0x0047_bb80u32,
                    0x0047_bb98,
                    0x0047_bba8,
                    0x0047_bbb8,
                    0x0047_bbc8,
                ],
            ),
            2 => sel(
                seed,
                17,
                &[
                    0x004a_2be0u32,
                    0x004a_2be8,
                    0x004a_2bf0,
                    0x004a_2bf8,
                    0x0047_bbd8,
                    0x0047_bbe8,
                ],
            ),
            3 => sel(
                seed,
                18,
                &[0x0047_bbf8u32, 0x004a_2c00, 0x0047_bc08, 0x0047_bc60],
            ),
            4 => 0x0047_bc18,
            5 => 0x0047_bc48,
            6 => sel(seed, 19, &[0x0047_bc60u32, 0x0047_bc70, 0x004a_2c08]),
            _ => 0x0045_d600,
        };
        let id = hash_guest(c, key);
        c.bus.write32(WIDGET + 0x38, id);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        c.g[A2][0] = wide(0x1234, seed + 2);
        c.g[A3][0] = wide(0x5678, seed + 3);
        c.pc = 0x0024_64e8;
    }

    fn setup_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let stack = |word: u64| (difftest::SP - 0x4000..difftest::SP).contains(&(word as u32));
        match record[0] as u32 {
            WIDE_COPY | WIDE_NCOPY
                if stack(record[1]) || record[1] as u32 == TEXT && stack(record[2]) =>
            {
                fakes::Map::Drop(0)
            }
            0x0041_1b08 if stack(record[1]) => fakes::Map::Drop(0),
            0x0041_1c38 | 0x0041_23e8 if stack(record[1]) && stack(record[2]) => {
                fakes::Map::Drop(0)
            }
            SPRINTF2 | SPRINTF1 | STRCPY1 | MEMSET | VFORMAT | NUMBER | INT_FMT | UINT_FMT
            | FROM_ASCII | ASCII_LENGTH | WIDE_LENGTH | SET_WIDE | SET_WIDE_INTERNAL
            | 0x0041_2608 | 0x0041_2550 | 0x0041_2500 | 0x0041_26a0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn setup_mp_widget_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00246278__generated,
            setup_mp_widget_a,
            160,
            &|c, seed| setup_mp_setup(c, seed, false),
            setup_map,
            &[],
        );
        fakes::boundary_mapped(
            ee::s06::f_00246278__generated,
            setup_mp_widget_a,
            48,
            &|c, seed| setup_mp_setup(c, seed, true),
            setup_map,
            &[],
        );
    }

    #[test]
    fn setup_qp_widget_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_002464e8__generated,
            setup_qp_widget_a,
            240,
            &|c, seed| setup_qp_setup(c, seed, false),
            setup_map,
            &[],
        );
        fakes::boundary_mapped(
            ee::s06::f_002464e8__generated,
            setup_qp_widget_a,
            48,
            &|c, seed| setup_qp_setup(c, seed, true),
            setup_map,
            &[],
        );
    }
}
