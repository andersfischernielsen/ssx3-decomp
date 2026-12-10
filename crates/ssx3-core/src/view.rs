//! How the game is placed in the window, shared between the renderer (which
//! knows the window's size), the app loop (which writes the projection the
//! game renders with) and the game code that lays out the screens: the view's
//! aspect and field of view, the squeeze of the 2D layer, and which screen
//! the game is showing.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

static ASPECT: AtomicU32 = AtomicU32::new(0);
static FOV: AtomicU32 = AtomicU32::new(0x3f80_0000);
static HUD_SQUEEZE: AtomicU32 = AtomicU32::new(0x3f80_0000);
static SAFE_SIDE: AtomicU32 = AtomicU32::new(0);
static MENU_ASPECT: AtomicU8 = AtomicU8::new(MenuAspect::Fill as u8);
static LAYOUT: std::sync::Mutex<Settle> = std::sync::Mutex::new(Settle::new());

/// The view the game is rendered for: `aspect` (width / height; 0: the game's
/// own) and the field-of-view multiplier `fov` (1: the game's).
pub fn set_view(aspect: f32, fov: f32) {
    ASPECT.store(aspect.to_bits(), Ordering::Release);
    FOV.store(fov.to_bits(), Ordering::Release);
}

/// The aspect set with [`set_view`] (0: the game's own).
pub fn aspect() -> f32 {
    f32::from_bits(ASPECT.load(Ordering::Acquire))
}

/// The field-of-view multiplier set with [`set_view`] (1: the game's).
pub fn fov() -> f32 {
    let f = f32::from_bits(FOV.load(Ordering::Acquire));
    if f > 0.0 {
        f
    } else {
        1.0
    }
}

/// The width that keeps a picture drawn flat over the 3D view (the sun and
/// its lens flares) in its 4:3 proportions, relative to its authored width:
/// the view is widened for the window, these are sized in pixels of the 4:3
/// frame and would be stretched with it.
pub fn flat_width() -> f32 {
    flat_width_at(aspect())
}

fn flat_width_at(aspect: f32) -> f32 {
    if aspect > 0.0 {
        (4.0 / 3.0) / aspect
    } else {
        1.0
    }
}

/// The renderer's squeeze of the 2D layer around the frame's centre (1: none;
/// below 1: the 4:3 layer is narrower than a wider window).
pub fn set_hud_squeeze(s: f32) {
    HUD_SQUEEZE.store(s.to_bits(), Ordering::Release);
}

/// The squeeze set with [`set_hud_squeeze`] (1 until a window sets it).
pub fn hud_squeeze() -> f32 {
    f32::from_bits(HUD_SQUEEZE.load(Ordering::Acquire))
}

/// The share of the window's width to keep the race HUD clear of at each
/// side (a phone's notch or rounded corners; 0 on a plain window).
pub fn set_safe_side(share: f32) {
    let share = if share > 0.0 { share.min(0.5) } else { 0.0 };
    SAFE_SIDE.store(share.to_bits(), Ordering::Release);
}

/// The share set with [`set_safe_side`] (0 until a front end sets one).
pub fn safe_side() -> f32 {
    f32::from_bits(SAFE_SIDE.load(Ordering::Acquire))
}

/// How the 4:3 front end fills a wide surface (`SSX3_MENU_ASPECT`): `Fill`
/// (the default) crops it to fill the surface, `Stock` shows it whole at
/// 4:3 with bars at the sides, `Dynamic` lays the parts of a menu with a
/// layout table out across the surface. Races follow the surface either
/// way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum MenuAspect {
    Stock,
    Fill,
    Dynamic,
}

/// Set the [`MenuAspect`] (the engine, from its setting).
pub fn set_menu_aspect(aspect: MenuAspect) {
    MENU_ASPECT.store(aspect as u8, Ordering::Release);
}

/// The [`MenuAspect`] chosen (`Fill` until the engine sets one).
pub fn menu_aspect() -> MenuAspect {
    match MENU_ASPECT.load(Ordering::Acquire) {
        x if x == MenuAspect::Stock as u8 => MenuAspect::Stock,
        x if x == MenuAspect::Dynamic as u8 => MenuAspect::Dynamic,
        _ => MenuAspect::Fill,
    }
}

/// How far the parts of a responsive menu spread from the 4:3 layout toward
/// the window's edges at 2D squeeze `squeeze`, as a share of the 4:3 layer's
/// half width: 0 at 4:3, 1/3 at 16:9 and at anything wider (past 16:9 the
/// layout stays a centred 16:9 box).
pub fn menu_spread(squeeze: f32) -> f32 {
    if squeeze > 0.0 && squeeze < 1.0 {
        1.0 / squeeze.max(0.75) - 1.0
    } else {
        0.0
    }
}

/// How many rendered frames a new window size must hold before the menus
/// are laid out for it (a window being dragged relays out once, at the end;
/// 12 frames, a fifth of a second at 60, is not noticed as a delay). While
/// a window narrows, the parts keep the wider layout for those frames, so
/// the outermost can be cut off at the window's edges until it settles.
const SETTLE_FRAMES: u32 = 12;

/// A squeeze that follows another once that one has stopped changing: the
/// first value at once, later ones after [`SETTLE_FRAMES`] frames unchanged.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Settle {
    settled: f32,
    seen: f32,
    frames: u32,
}

impl Settle {
    const fn new() -> Self {
        Self {
            settled: 0.0,
            seen: 0.0,
            frames: 0,
        }
    }

    /// One rendered frame at squeeze `now`: the settled squeeze.
    fn frame(&mut self, now: f32) -> f32 {
        if now != self.seen {
            self.seen = now;
            self.frames = 0;
        }
        self.frames = self.frames.saturating_add(1);
        if self.settled == 0.0 || self.frames >= SETTLE_FRAMES {
            self.settled = now;
        }
        self.settled
    }
}

/// The renderer's squeeze at one rendered frame ([`hud_squeeze`] then), for
/// [`layout_squeeze`].
pub fn layout_frame(squeeze: f32) {
    LAYOUT.lock().unwrap().frame(squeeze);
}

/// The squeeze the responsive menus are laid out for: [`hud_squeeze`] once
/// the window's size has settled (1 until a frame is rendered).
pub fn layout_squeeze() -> f32 {
    match LAYOUT.lock().unwrap().settled {
        s if s > 0.0 => s,
        _ => 1.0,
    }
}

/// What the game is showing, as far as the view cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    /// Menus, the intro and loading screens: authored for 4:3.
    FrontEnd,
    /// A race on screen (with its HUD): the view follows the window.
    Race,
    /// The pause menu over a race: 2D, authored for 4:3.
    Paused,
}

impl Screen {
    /// The course is presented edge to edge, so any race HUD still being
    /// drawn belongs at the window's edges too.
    pub fn full_course(self, aspect: MenuAspect) -> bool {
        self == Self::Race || (self == Self::Paused && aspect == MenuAspect::Dynamic)
    }
}

/// `cGame`, the application module that renders the course, including its
/// flythrough and pause overlay. The load screen is a separate module even
/// while it is constructing the race world.
fn renders_course(module_vtable: u32) -> bool {
    module_vtable == 0x0047_d110
}

/// The 3D projection's X/Y scales. Course cameras follow the window and FOV
/// even when an overlay pauses the simulation. Front-end models use the
/// authored camera because the renderer already fits their UI layer to 4:3.
pub fn projection_scales(module_vtable: u32, aspect: f32, fov: f32) -> [f32; 2] {
    if !renders_course(module_vtable) {
        return [1.0; 2];
    }
    [flat_width_at(aspect) / fov, 1.0 / fov]
}

/// The screen being drawn by the app manager's active (not loading) module.
pub fn screen(ram_u32: impl Fn(u32) -> u32, gp: u32) -> Screen {
    if gp == 0 {
        return Screen::FrontEnd;
    }
    let app = ram_u32(gp.wrapping_add(0x2a74));
    if app == 0 {
        return Screen::FrontEnd;
    }
    let module = ram_u32(app);
    if module == 0 || !renders_course(ram_u32(module)) {
        return Screen::FrontEnd;
    }
    if ram_u32(gp.wrapping_sub(0x6a0)) & 1 != 0 {
        Screen::Paused
    } else {
        Screen::Race
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_pictures_keep_their_shape() {
        // Width and height of a square picture on a window of that aspect,
        // whose 4:3 frame is stretched over it.
        for aspect in [1.0f32, 4.0 / 3.0, 16.0 / 9.0, 21.0 / 9.0] {
            let stretch = aspect / (4.0 / 3.0);
            assert!((flat_width_at(aspect) * stretch - 1.0).abs() < 1e-6);
        }
        assert_eq!(flat_width_at(4.0 / 3.0), 1.0);
        assert_eq!(flat_width_at(0.0), 1.0, "the game's own view");
    }

    #[test]
    fn menu_spread_is_zero_at_4_3_full_at_16_9_and_fixed_beyond() {
        let squeeze = |aspect: f32| ((4.0f32 / 3.0) / aspect).min(1.0);
        assert_eq!(menu_spread(squeeze(4.0 / 3.0)), 0.0);
        assert_eq!(menu_spread(squeeze(5.0 / 4.0)), 0.0);
        assert_eq!(menu_spread(1.0), 0.0);
        assert_eq!(menu_spread(0.0), 0.0);
        // Half way in width between 4:3 and 16:9 is half the spread.
        let mid = menu_spread(squeeze((4.0 / 3.0 + 16.0 / 9.0) / 2.0));
        assert!((mid - 1.0 / 6.0).abs() < 1e-6, "{mid}");
        let full = menu_spread(squeeze(16.0 / 9.0));
        assert!((full - 1.0 / 3.0).abs() < 1e-6, "{full}");
        for wide in [2.17f32, 21.0 / 9.0, 32.0 / 9.0] {
            assert_eq!(menu_spread(squeeze(wide)), menu_spread(0.75));
        }
        // It grows with the window in between.
        let mut last = 0.0;
        for aspect in [1.4f32, 1.5, 1.6, 1.7] {
            let s = menu_spread(squeeze(aspect));
            assert!(s > last && s < full);
            last = s;
        }
    }

    #[test]
    fn layout_follows_the_window_once_its_size_holds() {
        let mut s = Settle::new();
        // The first size at once.
        assert_eq!(s.frame(0.75), 0.75);
        // A drag: every frame another size, the layout stays.
        for i in 0..40 {
            assert_eq!(s.frame(0.76 + i as f32 * 0.001), 0.75);
        }
        // The final size, held: the layout follows on the last frame.
        for _ in 0..SETTLE_FRAMES - 1 {
            assert_eq!(s.frame(0.9), 0.75);
        }
        assert_eq!(s.frame(0.9), 0.9);
        assert_eq!(s.frame(0.9), 0.9);
        // A size that comes back within the window does not count twice.
        assert_eq!(s.frame(0.8), 0.9);
        assert_eq!(s.frame(0.9), 0.9);
    }

    #[test]
    fn course_projection_preserves_shape_and_vertical_fov_as_the_window_widens() {
        for aspect in [4.0 / 3.0, 16.0 / 9.0, 2.5] {
            let [x, y] = projection_scales(0x0047_d110, aspect, 1.5);
            assert!((x * aspect - y * (4.0 / 3.0)).abs() < 1e-6);
            assert_eq!(y, 1.0 / 1.5);
            assert_eq!(projection_scales(0x0047_d788, aspect, 1.5), [1.0; 2]);
        }
    }

    #[test]
    fn screen_follows_the_module_drawing_not_the_one_loading() {
        let gp = 0x5000;
        let mut m = std::collections::HashMap::new();
        let ram = |m: &std::collections::HashMap<u32, u32>| {
            let m = m.clone();
            move |a: u32| m.get(&a).copied().unwrap_or(0)
        };
        assert_eq!(screen(ram(&m), 0), Screen::FrontEnd);
        assert_eq!(screen(ram(&m), gp), Screen::FrontEnd);
        m.insert(gp + 0x2a74, 0x100);
        m.insert(0x100, 0x200);
        m.insert(0x200, 0x0047_d788); // cGameLoadScreen
        m.insert(0x100 + 4, 0x300);
        m.insert(0x300, 0x0047_d110); // cGame
        assert_eq!(screen(ram(&m), gp), Screen::FrontEnd);
        m.insert(0x100, 0x300);
        assert_eq!(screen(ram(&m), gp), Screen::Race);
        m.insert(gp - 0x6a0, 0xffff_ffdb);
        assert_eq!(screen(ram(&m), gp), Screen::Paused);
        m.insert(gp - 0x6a0, 0xffff_ffda);
        assert_eq!(screen(ram(&m), gp), Screen::Race);
    }
}
