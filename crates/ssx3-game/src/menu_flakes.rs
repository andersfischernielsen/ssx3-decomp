//! Responsive menus: the front end's snowflakes past the 4:3 layout.
//!
//! The flakes ([`FLAKES`], icons on a screen of their own) each play an
//! authored path once per cycle of that screen's script: from just left of
//! the 4:3 layout to just right of it, where the path ends and the flake
//! holds until the script starts the cycle again and hides it. At 4:3 both
//! ends are outside the picture. On a laid-out menu (`menu_layout`) they
//! show: a column of flakes parked past the layout's right edge, flakes
//! popping in at its left.
//!
//! So while a laid-out menu is drawn, each flake's quad is drawn on past its
//! path (`direct::Sprite`): until the script starts its path it comes in
//! from the window's left edge along the path's first segment, and once the
//! path has ended it goes on along the last, both at the authored speed. It
//! fades out over the last [`RAMP`] units before either window edge, and
//! over the [`FADE`] frames before the cycle starts again as far as it is
//! past the layout's right edge (in over the first ones as far as it is
//! past its left edge). The start frames, the cycle and the paths are read
//! from the screen's script and animations; nothing is written, so a run is
//! the same whatever the window's shape.

use crate::game::ui::uiscreen::timeline_thread;
use ssx3_core::view::MenuAspect;
use ssx3_ee_rt::Cpu;
use ssx3_render::direct::{self, Sprite};

/// The flakes' object ids (`+0x38`).
const FLAKES: [u32; 20] = [
    0x0204_2071,
    0x0204_2072,
    0x0204_2073,
    0x0204_2074,
    0x0204_2075,
    0x0204_2076,
    0x0204_2077,
    0x0204_2078,
    0x0204_2079,
    0x077e_e852,
    0x077e_e853,
    0x077e_e854,
    0x077e_e855,
    0x077e_e856,
    0x077e_e857,
    0x077e_e858,
    0x077e_e859,
    0x0e77_ee96,
    0x07ee_85a0,
    0x0042_0700,
];

/// UI object fields: its animation, flags (alignment in bits 13-18), id
/// and screen.
const ANIM: u32 = 0xc;
const FLAGS: u32 = 0x14;
const ID: u32 = 0x38;
const SCREEN: u32 = 0x5c;

/// How far before a window edge a flake starts to fade out (view units).
const RAMP: f32 = 120.0;

/// Over how many frames a flake past the layout's edge fades out before the
/// cycle starts again (right) or in after it did (left).
const FADE: f32 = 30.0;

/// Script commands, by opcode (`UIScreen_RunThreadFrame`'s table at
/// 0x493e20): `UIScreen_CmdPlayAnim` (animation id `+4`, object id `+8`)
/// and `UIScreen_CmdGotoLabel` (label `+4`).
const PLAY_ANIM: u8 = 0x20;
const GOTO_LABEL: u8 = 0x11;

/// `UIIcon_Render`'s base matrix (3 × 3, rows).
const BASE_MATRIX: u32 = crate::game::ui::uiengine::UI_ICON_RENDER_BASE_MATRIX;

fn word(c: &Cpu, a: u32) -> u32 {
    c.bus.ram_u32(a)
}

fn half(c: &Cpu, a: u32) -> u16 {
    (c.bus.ram_u32(a & !3) >> (8 * (a & 2))) as u16
}

fn byte(c: &Cpu, a: u32) -> u8 {
    (c.bus.ram_u32(a & !3) >> (8 * (a & 3))) as u8
}

fn float(c: &Cpu, a: u32) -> f32 {
    f32::from_bits(c.bus.ram_u32(a))
}

/// Puts the draws back as the game draws them when the flake's render
/// returns or unwinds.
pub(crate) struct SpriteGuard(bool);

impl Drop for SpriteGuard {
    fn drop(&mut self) {
        if self.0 {
            direct::set_sprite(None);
        }
    }
}

/// `cUIGroup_Render` is about to render the child `obj` at `at` (the
/// group's offset): when it is a flake and a laid-out menu is drawn, draw
/// it on past its path while the guard lives.
pub(crate) fn icon(c: &mut Cpu, obj: u32, at: (f32, f32)) -> SpriteGuard {
    if !FLAKES.contains(&word(c, obj.wrapping_add(ID)))
        || ssx3_core::view::menu_aspect() != MenuAspect::Dynamic
        || !direct::active()
        || !direct::menu_drawn()
    {
        return SpriteGuard(false);
    }
    match sprite(c, obj, at) {
        Some(s) => {
            direct::set_sprite(Some(s));
            SpriteGuard(true)
        }
        None => SpriteGuard(false),
    }
}

/// What a flake's screen script does with it: the frame its path starts
/// at (`start`, the animation `anim`), and the cycle: the frame `end` goes
/// back to the label at frame `label`.
#[derive(Debug, PartialEq)]
struct Cue {
    start: u32,
    anim: u32,
    label: u32,
    end: u32,
}

/// The script's cue for object `id`: the keyframe list at `screen + 0x34`
/// (`UIScreen_FindKeyframe`: a count, then entries {label `+0`, stride
/// `+4`, frame `+8` (u16), command count `+0xa` (u16), the commands from
/// `+0xc`: opcode `+0`, size `+2` (u16)}).
fn cue(c: &Cpu, screen: u32, id: u32) -> Option<Cue> {
    let list = word(c, screen.wrapping_add(0x34));
    let count = word(c, list);
    if list == 0 || count > 256 {
        return None;
    }
    let (mut start, mut goto, mut labels) = (None, None, Vec::new());
    let mut entry = list.wrapping_add(4);
    for _ in 0..count {
        let frame = half(c, entry.wrapping_add(8)) as u32;
        labels.push((word(c, entry), frame));
        let mut cmd = entry.wrapping_add(0xc);
        for _ in 0..half(c, entry.wrapping_add(0xa)).min(64) {
            match byte(c, cmd) {
                PLAY_ANIM if word(c, cmd.wrapping_add(8)) == id => {
                    start = Some((frame, word(c, cmd.wrapping_add(4))));
                }
                GOTO_LABEL => goto = Some((frame, word(c, cmd.wrapping_add(4)))),
                _ => {}
            }
            match half(c, cmd.wrapping_add(2)) {
                0 => break,
                size => cmd = cmd.wrapping_add(size as u32),
            }
        }
        match word(c, entry.wrapping_add(4)) {
            0 => return None,
            stride => entry = entry.wrapping_add(stride),
        }
    }
    let ((start, anim), (end, key)) = (start?, goto?);
    let label = labels.iter().find(|l| l.0 == key)?.1;
    (label <= start && start <= end).then_some(Cue {
        start,
        anim,
        label,
        end,
    })
}

/// The description of animation `id` in the screen's set
/// (`UIScreen_CmdPlayAnim`'s set, searched as `UIAnimSet_CreateAnim` does
/// without making one: a count, then entries {id `+8`, stride `+0xc`}).
fn anim_desc(c: &Cpu, screen: u32, id: u32) -> Option<u32> {
    let owner = word(c, screen.wrapping_add(0xd0));
    if owner == 0 {
        return None;
    }
    let set = word(c, word(c, owner.wrapping_add(0x10)).wrapping_add(0x50));
    if set == 0 {
        return None;
    }
    let mut entry = set.wrapping_add(4);
    for _ in 0..word(c, set).min(1024) {
        if word(c, entry.wrapping_add(8)) == id {
            return Some(entry);
        }
        match word(c, entry.wrapping_add(0xc)) {
            0 => return None,
            stride => entry = entry.wrapping_add(stride),
        }
    }
    None
}

/// One channel of an animation description: its value at frame 0 and its
/// first and last segments' slopes (per frame).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Channel {
    first: f32,
    slope_in: f32,
    slope_out: f32,
}

/// The description's channels by parameter (`UIObject_SetAnimParam`'s:
/// 0/1 position, 3-5 angles in degrees, 6/7 size, 9/10 scale in %, 12
/// alignment, 13-16 colour A, R, G, B out of 255): a count at `+4`, the
/// channels from
/// `+0x10` {parameter `+2`, size `+4`, key count `+6` (u16s), value at
/// frame 0 `+0xa` (i16), then the keys from `+0xc`: frames since the last
/// (u16) and value (i16)}, linear between keys (`UIAnim_EvalChannel`).
fn channels(c: &Cpu, desc: u32) -> [Option<Channel>; 17] {
    let mut out = [None; 17];
    let mut ch = desc.wrapping_add(0x10);
    for _ in 0..word(c, desc.wrapping_add(4)).min(32) {
        let param = half(c, ch.wrapping_add(2)) as usize;
        let keys = (1..half(c, ch.wrapping_add(6)).min(256) as u32).map(|k| {
            let at = ch.wrapping_add(0xc + 4 * (k - 1));
            (
                half(c, at) as f32,
                half(c, at.wrapping_add(2)) as i16 as f32,
            )
        });
        let first = half(c, ch.wrapping_add(0xa)) as i16 as f32;
        let (mut last, mut slope_in, mut slope_out) = (first, None, 0.0);
        for (dt, v) in keys {
            slope_out = (v - last) / dt.max(1.0);
            slope_in.get_or_insert(slope_out);
            last = v;
        }
        if param < out.len() {
            out[param] = Some(Channel {
                first,
                slope_in: slope_in.unwrap_or(0.0),
                slope_out,
            });
        }
        match half(c, ch.wrapping_add(4)) {
            0 => break,
            size => ch = ch.wrapping_add(size as u32),
        }
    }
    out
}

/// The flake `obj`'s edit this frame, `None` while it plays something else
/// than its path (the sweep at a screen change).
fn sprite(c: &mut Cpu, obj: u32, at: (f32, f32)) -> Option<Sprite> {
    let squeeze = ssx3_core::view::layout_squeeze();
    let edge = f32::from_bits(crate::ui::HUD_ORTHO_W) / 2.0 * (1.0 / squeeze - 1.0);
    if edge.is_nan() || edge <= 0.0 {
        return None;
    }
    let screen = word(c, obj.wrapping_add(SCREEN));
    let id = word(c, obj.wrapping_add(ID));
    let cue = cue(c, screen, id)?;
    let desc = anim_desc(c, screen, cue.anim)?;
    let thread = timeline_thread(c, screen);
    if thread == 0 {
        return None;
    }
    // The frame the script ran last: the one before its next (`+0xc`), or
    // the goto's when that sent it back to the label.
    let next = half(c, thread.wrapping_add(0xc)) as u32;
    let ran = if next == cue.label {
        cue.end
    } else {
        next.checked_sub(1)?
    };
    let phase = crate::tick::frame60_phase(c, thread, next) as f32 / crate::tick::rate(c) as f32;
    let now = ran as f32 + phase;
    let ch = channels(c, desc);
    let path = |p: usize| ch[p].unwrap_or_default();
    let t = now - cue.start as f32;
    let anim = word(c, obj.wrapping_add(ANIM));
    let (quad, rgba, shift) = if anim != 0 && word(c, anim) == desc {
        // On its path; past the end (held at the last frame) it goes on.
        // Above 60 Hz the path keeps a clock of its own (`UIAnim_Advance`),
        // which takes its first step on the tick it starts: it is a tick,
        // `1 - 60 / rate` of a frame, ahead of the script's.
        let last = half(c, desc.wrapping_add(2)).saturating_sub(1);
        let ahead = 1.0 - 60.0 / crate::tick::rate(c).max(60) as f32;
        let on = if half(c, anim.wrapping_add(8)) >= last {
            (t + ahead - last as f32).max(0.0)
        } else {
            0.0
        };
        (None, None, [path(0).slope_out * on, path(1).slope_out * on])
    } else if anim == 0 && t < 0.0 {
        // Waiting: its path's first pose, coming in along its first segment.
        let (quad, rgba) = start_pose(c, obj, &ch, at)?;
        (
            Some(quad),
            Some(rgba),
            [path(0).slope_in * t, path(1).slope_in * t],
        )
    } else {
        return None;
    };
    Some(Sprite {
        quad,
        shift,
        rgba,
        past: [
            (now - cue.label as f32) / FADE,
            (cue.end as f32 - now) / FADE,
        ],
        edges: [-edge, f32::from_bits(crate::ui::HUD_ORTHO_W) + edge],
        ramp: RAMP.min(edge),
    })
}

/// The quad (`Sprite::quad`) and colour (0 to 128) of the flake at its
/// path's frame 0, while it waits for the path: the first keys' position,
/// size, scale and angles through `UIIcon_Render`'s corners and the
/// object's alignment (`UIObject_ApplyAlignment`).
fn start_pose(
    c: &Cpu,
    obj: u32,
    ch: &[Option<Channel>; 17],
    at: (f32, f32),
) -> Option<([[f32; 2]; 3], [u32; 4])> {
    let field = |off: u32| float(c, obj.wrapping_add(off));
    // An angle the path does not key stays the object's, which may still be
    // its last cycle's: only one the path sets is known.
    if [(3, 0x2c), (4, 0x30), (5, 0x34)]
        .into_iter()
        .any(|(p, o)| ch[p].is_none() && field(o) != 0.0)
    {
        return None;
    }
    let first = |p: usize, k: f32, or: f32| ch[p].map_or(or, |ch| ch.first * k);
    let pos = [first(0, 1.0, field(0x44)), first(1, 1.0, field(0x48))];
    let size = [
        first(6, 1.0, field(0x60)) * first(9, 0.01, field(0x50)),
        first(7, 1.0, field(0x64)) * first(10, 0.01, field(0x54)),
    ];
    let deg = std::f32::consts::PI / 180.0;
    let angles = [first(3, deg, 0.0), first(4, deg, 0.0), first(5, deg, 0.0)];
    let mut base = [0.0; 9];
    for (i, m) in base.iter_mut().enumerate() {
        *m = float(c, BASE_MATRIX + 4 * i as u32);
    }
    // (The alignment: the path's channel 12, else the object's, bits 13-18
    // of its flags word.)
    let align = ch[12].map_or(word(c, obj.wrapping_add(FLAGS)) >> 13, |ch| ch.first as u32) & 0x3f;
    let quad = corners(align, pos, size, angles, base, at);
    let colour = |p: usize, off: u32| (first(p, 1.0 / 255.0, field(off)) * 128.0) as u32;
    Some((
        quad,
        [
            colour(14, 0x20),
            colour(15, 0x24),
            colour(16, 0x28),
            colour(13, 0x1c),
        ],
    ))
}

/// `UIIcon_Render`'s quad as `o + s * u + t * v` (`s`, `t` 0 or 1): the
/// position aligned by `align` (`UIObject_ApplyAlignment`), offset by `at`, and the
/// corners turned about the position by `m` = Rz Ry Rx `base` (x, y and z
/// angles in radians, each about its unit axis).
fn corners(
    align: u32,
    pos: [f32; 2],
    size: [f32; 2],
    angles: [f32; 3],
    base: [f32; 9],
    at: (f32, f32),
) -> [[f32; 2]; 3] {
    let mut o = pos;
    if align & 8 == 0 {
        o[0] -= if align & 0x20 == 0 {
            size[0] * 0.5
        } else {
            size[0]
        };
    }
    if align & 1 == 0 {
        o[1] -= if align & 4 == 0 {
            size[1] * 0.5
        } else {
            size[1]
        };
    }
    o = [o[0] + at.0, o[1] + at.1];
    let mut m = base;
    for (axis, &angle) in angles.iter().enumerate() {
        if angle == 0.0 {
            continue;
        }
        let (s, k) = angle.sin_cos();
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[3 * i + j] = if i == j { k } else { 0.0 };
            }
        }
        // About the unit axis: the other two coordinates turn.
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        r[3 * axis + axis] = 1.0;
        r[3 * b + a] = s;
        r[3 * a + b] = -s;
        let mut n = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                n[3 * i + j] = (0..3).map(|k| r[3 * i + k] * m[3 * k + j]).sum();
            }
        }
        m = n;
    }
    // A corner's place relative to the position, through m's upper two
    // rows.
    let turn = |d: [f32; 2]| [m[0] * d[0] + m[3] * d[1], m[1] * d[0] + m[4] * d[1]];
    let d = turn([o[0] - pos[0], o[1] - pos[1]]);
    [
        [pos[0] + d[0], pos[1] + d[1]],
        turn([size[0], 0.0]),
        turn([0.0, size[1]]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    const ID: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    fn near(a: [[f32; 2]; 3], b: [[f32; 2]; 3]) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(a, b)| (a - b).abs() < 1e-4)
    }

    #[test]
    fn corners_are_the_icon_s() {
        // Top-left (alignment 9): the position is the first corner.
        let q = corners(9, [10.0, 20.0], [30.0, 40.0], [0.0; 3], ID, (0.0, 0.0));
        assert_eq!(q, [[10.0, 20.0], [30.0, 0.0], [0.0, 40.0]]);
        // Centred (18), then offset by the group's position.
        let q = corners(18, [10.0, 20.0], [30.0, 40.0], [0.0; 3], ID, (1.0, 2.0));
        assert_eq!(q, [[-4.0, 2.0], [30.0, 0.0], [0.0, 40.0]]);
        // A quarter turn about z turns the sides; about x the quad is seen
        // edge-on (no height); both about the position.
        let q = corners(
            9,
            [5.0, 5.0],
            [10.0, 10.0],
            [0.0, 0.0, FRAC_PI_2],
            ID,
            (0.0, 0.0),
        );
        assert!(near(q, [[5.0, 5.0], [0.0, -10.0], [10.0, 0.0]]), "{q:?}");
        let q = corners(
            18,
            [5.0, 5.0],
            [10.0, 10.0],
            [FRAC_PI_2, 0.0, 0.0],
            ID,
            (0.0, 0.0),
        );
        assert!(near(q, [[0.0, 5.0], [10.0, 0.0], [0.0, 0.0]]), "{q:?}");
    }

    /// Writes `bytes` at `a` (word-aligned) into the test RAM.
    fn put(c: &mut Cpu, a: u32, bytes: &[u8]) {
        for (i, w) in bytes.chunks(4).enumerate() {
            let mut b = [0; 4];
            b[..w.len()].copy_from_slice(w);
            c.bus.set_ram_u32(a + 4 * i as u32, u32::from_le_bytes(b));
        }
    }

    fn le(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn a_flake_s_cue_and_path_come_from_its_screen() {
        let mut c = crate::difftest::fresh();
        let (screen, list) = (0x0010_0000u32, 0x0010_1000u32);
        put(&mut c, screen + 0x34, &list.to_le_bytes());
        // Frame 0: the label, another flake's path; frame 40: this
        // flake's; frame 600: back to the label.
        let play = |anim: u32, obj: u32| {
            le(&[
                &[PLAY_ANIM, 0],
                &16u16.to_le_bytes(),
                &anim.to_le_bytes(),
                &obj.to_le_bytes(),
                &[1, 0, 0, 0],
            ])
        };
        let entry = |label: u32, frame: u16, cmd: &[u8]| {
            let stride = 0xc + cmd.len() as u32;
            le(&[
                &label.to_le_bytes(),
                &stride.to_le_bytes(),
                &frame.to_le_bytes(),
                &1u16.to_le_bytes(),
                cmd,
            ])
        };
        let goto = le(&[
            &[GOTO_LABEL, 0],
            &8u16.to_le_bytes(),
            &0x77u32.to_le_bytes(),
        ]);
        let script = le(&[
            &3u32.to_le_bytes(),
            &entry(0x77, 0, &play(0xa0, 5)),
            &entry(0, 40, &play(0xa1, 0x42)),
            &entry(0, 600, &goto),
        ]);
        put(&mut c, list, &script);
        let cue = cue(&c, screen, 0x42).unwrap();
        assert_eq!(
            cue,
            Cue {
                start: 40,
                anim: 0xa1,
                label: 0,
                end: 600
            }
        );
        assert_eq!(super::cue(&c, screen, 0x43), None);
        // The screen's animation set: two descriptions, the second this
        // flake's (x in three keys, alpha in two).
        let (owner, holder, set) = (0x0010_2000u32, 0x0010_2100u32, 0x0010_3000u32);
        put(&mut c, screen + 0xd0, &owner.to_le_bytes());
        put(&mut c, owner + 0x10, &holder.to_le_bytes());
        put(&mut c, holder + 0x50, &set.to_le_bytes());
        let channel = |param: u16, first: i16, keys: &[(u16, i16)]| {
            let mut ch = le(&[
                &0u16.to_le_bytes(),
                &param.to_le_bytes(),
                &(0xc + 4 * keys.len() as u16).to_le_bytes(),
                &(1 + keys.len() as u16).to_le_bytes(),
                &0u16.to_le_bytes(),
                &first.to_le_bytes(),
            ]);
            for (dt, v) in keys {
                ch.extend(dt.to_le_bytes());
                ch.extend(v.to_le_bytes());
            }
            ch
        };
        let desc = |id: u32, count: u16, chans: &[Vec<u8>]| {
            let body = chans.concat();
            le(&[
                &0u16.to_le_bytes(),
                &count.to_le_bytes(),
                &(chans.len() as u32).to_le_bytes(),
                &id.to_le_bytes(),
                &(0x10 + body.len() as u32).to_le_bytes(),
                &body,
            ])
        };
        let first = desc(0xa0, 10, &[]);
        let ours = desc(
            0xa1,
            221,
            &[
                channel(0, -19, &[(110, 456), (110, 659)]),
                channel(13, 50, &[(220, 65)]),
            ],
        );
        put(&mut c, set, &le(&[&2u32.to_le_bytes(), &first, &ours]));
        let d = anim_desc(&c, screen, 0xa1).unwrap();
        assert_eq!(d, set + 4 + first.len() as u32);
        assert_eq!(half(&c, d + 2), 221);
        let ch = channels(&c, d);
        assert_eq!(
            ch[0],
            Some(Channel {
                first: -19.0,
                slope_in: 475.0 / 110.0,
                slope_out: 203.0 / 110.0
            })
        );
        assert_eq!(
            ch[13].map(|c| (c.first, c.slope_in, c.slope_out)),
            Some((50.0, 15.0 / 220.0, 15.0 / 220.0))
        );
        assert_eq!(ch[1], None);
    }
}
