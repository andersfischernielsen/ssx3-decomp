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

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Script commands, by opcode (`UIScreen_RunThreadFrame`'s table at
/// 0x493e20): `UIScreen_CmdPlayAnim` (animation id `+4`, object id `+8`)
/// and `UIScreen_CmdGotoLabel` (label `+4`).
#[cfg(test)]
const PLAY_ANIM: u8 = 0x20;
#[cfg(test)]
const GOTO_LABEL: u8 = 0x11;

#[cfg(test)]
fn word(c: &Cpu, a: u32) -> u32 {
    c.bus.ram_u32(a)
}

#[cfg(test)]
fn half(c: &Cpu, a: u32) -> u16 {
    (c.bus.ram_u32(a & !3) >> (8 * (a & 2))) as u16
}

#[cfg(test)]
fn byte(c: &Cpu, a: u32) -> u8 {
    (c.bus.ram_u32(a & !3) >> (8 * (a & 3))) as u8
}

/// What a flake's screen script does with it: the frame its path starts
/// at (`start`, the animation `anim`), and the cycle: the frame `end` goes
/// back to the label at frame `label`.
#[derive(Debug, PartialEq)]
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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
#[cfg(test)]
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

/// `UIIcon_Render`'s quad as `o + s * u + t * v` (`s`, `t` 0 or 1): the
/// position aligned by `align` (`UIObject_ApplyAlignment`), offset by `at`, and the
/// corners turned about the position by `m` = Rz Ry Rx `base` (x, y and z
/// angles in radians, each about its unit axis).
#[cfg(test)]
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
