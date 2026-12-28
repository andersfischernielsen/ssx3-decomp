//! The view manager (`docs/plans/typed-state.md`, `target/gate/native/lo/sm/plan.md`): `cGameViewMan`,
//! the 0x38-byte block `GameModule::view_man` points at, every byte a field.
//!
//! Every helper is keyed by the manager's address and never adopts: the typed manager when one
//! lives there, else a view over the guest bytes. So a null, foreign or out-of-range pointer reads
//! and writes the same bytes as the raw access it replaces. Only the creator adopts
//! ([`adopt_view_man`], at the top of `GameViewMan_ctor`).
//!
//! The view rects are handed by pointer (`vm + 0x18 + 0x10 * i`) to the viewport setter:
//! [`view_rect_at`] reads the rect at such a pointer, typed inside a live manager, raw outside.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;

/// The manager's allocation (`new(0x38, "GameViewMan")`).
pub const VIEW_MAN_SIZE: u32 = 0x38;
/// `PlayerCamera[2]`.
pub const CAMERAS: u32 = 0x4;
/// `m_uiNumView`.
pub const NUM_VIEW: u32 = 0x10;
/// `m_uiCurrentView`.
pub const CURRENT_VIEW: u32 = 0x14;
/// `m_ViewRect[2]`.
pub const VIEW_RECT: u32 = 0x18;
/// The distance between two view rects (`tRect`: x, y, w, h).
pub const RECT_STRIDE: u32 = 0x10;

ssx3_ee_rt::guest_struct! {
    /// `cGameViewMan`.
    pub struct GameViewMan: 0x38 {
        0x00 =>
            /// `m_uiNumPlayers`: the ctor's count and the dtor's loop bound.
            pub num_players: u32,
        0x04 =>
            /// `PlayerCamera[2]`: `GameCamera` addresses or 0.
            pub cameras: [u32; 2],
        0x0c =>
            /// `m_GFState`: compared with the game module's current state id (sign-extended).
            pub gf_state: i32,
        0x10 =>
            /// `m_uiNumView`: 1 or 2.
            pub num_view: u32,
        0x14 =>
            /// `m_uiCurrentView`: 0 or 1.
            pub current_view: u32,
        0x18 =>
            /// `m_ViewRect[2]`: x, y, w, h.
            pub view_rect: [[f32; 4]; 2],
    }
}

impl GameViewMan {
    /// The block as the guest holds it.
    fn to_bytes(&self) -> [u8; VIEW_MAN_SIZE as usize] {
        let mut b = [0u8; VIEW_MAN_SIZE as usize];
        GuestField::to_le(&self.num_players, &mut b[0x00..0x04]);
        GuestField::to_le(&self.cameras, &mut b[0x04..0x0c]);
        GuestField::to_le(&self.gf_state, &mut b[0x0c..0x10]);
        GuestField::to_le(&self.num_view, &mut b[0x10..0x14]);
        GuestField::to_le(&self.current_view, &mut b[0x14..0x18]);
        GuestField::to_le(&self.view_rect, &mut b[0x18..0x38]);
        b
    }

    /// Set every field from the block's bytes.
    fn set_bytes(&mut self, b: &[u8; VIEW_MAN_SIZE as usize]) {
        self.num_players = <u32 as GuestField>::from_le(&b[0x00..]);
        self.cameras = <[u32; 2]>::from_le(&b[0x04..]);
        self.gf_state = <i32 as GuestField>::from_le(&b[0x0c..]);
        self.num_view = <u32 as GuestField>::from_le(&b[0x10..]);
        self.current_view = <u32 as GuestField>::from_le(&b[0x14..]);
        self.view_rect = <[[f32; 4]; 2]>::from_le(&b[0x18..]);
    }

    /// The word at byte offset `off` (word aligned, inside the block), `None` outside it.
    pub fn word(&self, off: u32) -> Option<u32> {
        if off % 4 != 0 || off + 4 > VIEW_MAN_SIZE {
            return None;
        }
        let b = self.to_bytes();
        Some(u32::from_le_bytes(
            b[off as usize..off as usize + 4]
                .try_into()
                .expect("4 bytes"),
        ))
    }

    /// Set the word at byte offset `off`; false (nothing changes) outside the block.
    pub fn set_word(&mut self, off: u32, bits: u32) -> bool {
        if off % 4 != 0 || off + 4 > VIEW_MAN_SIZE {
            return false;
        }
        let mut b = self.to_bytes();
        b[off as usize..off as usize + 4].copy_from_slice(&bits.to_le_bytes());
        self.set_bytes(&b);
        true
    }
}

/// Adopt the manager at `vm` (at the creator, before its first store).
pub fn adopt_view_man(c: &mut Cpu, vm: u32) {
    c.object::<GameViewMan>(vm);
}

/// Write back and drop the manager at `vm` (for old bodies that read the block as guest bytes).
pub fn release_view_man(c: &mut Cpu, vm: u32) {
    c.release_object(vm);
}

/// Read the manager at `vm` (typed when live, else the guest words).
pub fn read_view_man<R>(c: &mut Cpu, vm: u32, f: impl FnOnce(&GameViewMan) -> R) -> R {
    c.read_object(vm, f)
}

/// Change the manager at `vm` (typed when live, else the guest words, written back at once).
pub fn with_view_man<R>(c: &mut Cpu, vm: u32, f: impl FnOnce(&mut GameViewMan) -> R) -> R {
    c.with_view(vm, f)
}

/// `m_uiNumView`.
pub fn view_count(c: &mut Cpu, vm: u32) -> u32 {
    read_view_man(c, vm, |v| v.num_view)
}

/// `m_uiCurrentView`.
pub fn current_view(c: &mut Cpu, vm: u32) -> u32 {
    read_view_man(c, vm, |v| v.current_view)
}

/// The word at byte offset `off` of the manager at `vm`: the typed manager's word when one lives
/// there and holds `off`, else the guest word (a cursor walking `vm + 4 + 4 * i` past `cameras`
/// reads the neighbouring field exactly as the raw word did).
pub fn view_man_word(c: &mut Cpu, vm: u32, off: u32) -> u32 {
    let at = vm.wrapping_add(off);
    if c.live_object::<GameViewMan>(vm).is_some() {
        match read_view_man(c, vm, |v| v.word(off)) {
            Some(w) => w,
            None => c.bus.read32(at),
        }
    } else {
        c.lw(at) as u32
    }
}

/// Set the word at byte offset `off` of the manager at `vm` (see [`view_man_word`]).
pub fn set_view_man_word(c: &mut Cpu, vm: u32, off: u32, bits: u32) {
    let at = vm.wrapping_add(off);
    if c.live_object::<GameViewMan>(vm).is_some() {
        if !with_view_man(c, vm, |v| v.set_word(off, bits)) {
            c.sw(at, bits as u64);
        }
    } else {
        c.sw(at, bits as u64);
    }
}

/// `PlayerCamera[i]`. An index past the two cameras reads the neighbouring field, as the raw word.
pub fn view_camera(c: &mut Cpu, vm: u32, i: u32) -> u32 {
    if i < 2 {
        read_view_man(c, vm, |v| v.cameras[i as usize])
    } else {
        view_man_word(c, vm, CAMERAS.wrapping_add(i.wrapping_mul(4)))
    }
}

/// `PlayerCamera[m_uiCurrentView]`.
pub fn current_camera(c: &mut Cpu, vm: u32) -> u32 {
    let (cur, cam) = read_view_man(c, vm, |v| {
        (
            v.current_view,
            v.cameras.get(v.current_view as usize).copied(),
        )
    });
    match cam {
        Some(cam) => cam,
        None => view_man_word(c, vm, CAMERAS.wrapping_add(cur.wrapping_mul(4))),
    }
}

/// The rect (x, y, w, h as bits) at `ptr`: the typed rect when `ptr` is `vm + 0x18 + 0x10 * i`
/// of a live manager, else the four guest words.
pub fn view_rect_at(c: &mut Cpu, ptr: u32) -> [u32; 4] {
    for i in 0..2u32 {
        let vm = ptr.wrapping_sub(VIEW_RECT + RECT_STRIDE * i);
        if c.live_object::<GameViewMan>(vm).is_some() {
            return read_view_man(c, vm, |v| v.view_rect[i as usize].map(f32::to_bits));
        }
    }
    [0, 4, 8, 12].map(|k| c.lw(ptr.wrapping_add(k)) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    const VM: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn layout() {
        GameViewMan::check_layout();
        assert_eq!(GameViewMan::SIZE, VIEW_MAN_SIZE);
        let named: usize = GameViewMan::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, VIEW_MAN_SIZE as usize, "every byte is a field");
        let at = |name: &str| {
            GameViewMan::FIELDS
                .iter()
                .find(|f| f.0 == name)
                .expect("field")
                .1 as u32
        };
        assert_eq!(at("cameras"), CAMERAS);
        assert_eq!(at("num_view"), NUM_VIEW);
        assert_eq!(at("current_view"), CURRENT_VIEW);
        assert_eq!(at("view_rect"), VIEW_RECT);
        assert_eq!(VIEW_RECT + 2 * RECT_STRIDE, VIEW_MAN_SIZE);
    }

    #[test]
    fn round_trips_every_byte() {
        let mut c = Cpu::detached();
        let bytes = pattern(VIEW_MAN_SIZE);
        c.bus.write_bytes(VM, &bytes);
        adopt_view_man(&mut c, VM);
        c.flush_objects();
        assert_eq!(c.bus.read_bytes(VM, VIEW_MAN_SIZE as usize), bytes);
        release_view_man(&mut c, VM);
        assert_eq!(c.bus.read_bytes(VM, VIEW_MAN_SIZE as usize), bytes);

        // The same through the view path (nothing adopted).
        let mut c2 = Cpu::detached();
        c2.bus.write_bytes(VM, &bytes);
        with_view_man(&mut c2, VM, |v| v.current_view ^= 0);
        assert_eq!(c2.bus.read_bytes(VM, VIEW_MAN_SIZE as usize), bytes);
    }

    #[test]
    fn typed_and_view_paths_agree() {
        for adopt in [false, true] {
            let mut c = Cpu::detached();
            c.bus.write_bytes(VM, &pattern(VIEW_MAN_SIZE));
            let first = c.bus.read32(VM + NUM_VIEW);
            if adopt {
                adopt_view_man(&mut c, VM);
            }
            assert_eq!(view_count(&mut c, VM), first);
            with_view_man(&mut c, VM, |v| {
                v.num_view = 2;
                v.current_view = 1;
                v.cameras = [0xaaaa, 0xbbbb];
            });
            assert_eq!(view_count(&mut c, VM), 2);
            assert_eq!(current_view(&mut c, VM), 1);
            assert_eq!(view_camera(&mut c, VM, 0), 0xaaaa);
            assert_eq!(current_camera(&mut c, VM), 0xbbbb);
            c.flush_objects();
            assert_eq!(c.bus.read32(VM + NUM_VIEW), 2);
            assert_eq!(c.bus.read32(VM + CAMERAS + 4), 0xbbbb);
        }
    }

    /// A cursor past `cameras` reads the neighbouring fields, typed or raw.
    #[test]
    fn view_man_word_past_cameras_reads_gf_state_and_num_view() {
        for adopt in [false, true] {
            let mut c = Cpu::detached();
            c.bus.write_bytes(VM, &pattern(VIEW_MAN_SIZE));
            c.bus.write32(VM + 0x0c, -5i32 as u32);
            c.bus.write32(VM + 0x10, 2);
            let neighbour = c.bus.read32(VM + 0x14);
            if adopt {
                adopt_view_man(&mut c, VM);
            }
            assert_eq!(view_camera(&mut c, VM, 2), -5i32 as u32);
            assert_eq!(view_camera(&mut c, VM, 3), 2);
            assert_eq!(view_man_word(&mut c, VM, 0x0c), -5i32 as u32);
            // Past the block: the guest word.
            c.bus.write32(VM + 0x40, 0x77);
            assert_eq!(view_camera(&mut c, VM, 15), 0x77);

            set_view_man_word(&mut c, VM, 0x0c, 9);
            set_view_man_word(&mut c, VM, 0x10, 1);
            set_view_man_word(&mut c, VM, 0x40, 0x88);
            assert_eq!(
                read_view_man(&mut c, VM, |v| (v.gf_state, v.num_view)),
                (9, 1)
            );
            c.flush_objects();
            assert_eq!(c.bus.read32(VM + 0x0c), 9);
            assert_eq!(c.bus.read32(VM + 0x10), 1);
            assert_eq!(c.bus.read32(VM + 0x40), 0x88);
            // The neighbours of the words changed are untouched.
            assert_eq!(c.bus.read32(VM + 0x14), neighbour);
        }
    }

    #[test]
    fn current_camera_past_cameras() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(VM, &pattern(VIEW_MAN_SIZE));
        adopt_view_man(&mut c, VM);
        // current_view 3 reads word 4 + 12 = 0x10, the view count.
        with_view_man(&mut c, VM, |v| {
            v.current_view = 3;
            v.num_view = 0x1234;
        });
        assert_eq!(current_camera(&mut c, VM), 0x1234);
    }

    #[test]
    fn view_rect_at_reads_the_typed_rect_inside_a_live_manager_and_raw_bytes_outside() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(VM, &pattern(VIEW_MAN_SIZE));
        let raw = |c: &mut Cpu, at: u32| [0, 4, 8, 12].map(|k| c.bus.read32(at + k));
        // Not adopted: the guest words, at the rect and anywhere else.
        for at in [VM + 0x18, VM + 0x28, VM + 0x20, 0x0020_0000] {
            let want = raw(&mut c, at);
            assert_eq!(view_rect_at(&mut c, at), want);
        }
        adopt_view_man(&mut c, VM);
        with_view_man(&mut c, VM, |v| {
            v.view_rect = [[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.5]];
        });
        assert_eq!(
            view_rect_at(&mut c, VM + 0x18),
            [1.0f32, 2.0, 3.0, 4.0].map(f32::to_bits)
        );
        assert_eq!(
            view_rect_at(&mut c, VM + 0x28),
            [5.0f32, 6.0, 7.0, 8.5].map(f32::to_bits)
        );
        // A pointer that is not a rect of the live manager reads raw bytes.
        c.bus.write_bytes(0x0020_0000, &pattern(16));
        let want = raw(&mut c, 0x0020_0000);
        assert_eq!(view_rect_at(&mut c, 0x0020_0000), want);
    }
}
