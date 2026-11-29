//! Settings: what the `SSX3_*` environment variables choose, kept in
//! `saves/ssx3-settings.cfg` (`SSX3_SETTINGS=<path>` elsewhere) and edited in
//! the settings overlay (F10 in the window).
//!
//! The file holds `KEY = value` lines with the environment variables' names.
//! [`Desktop`] is the engine's settings and so every crate's
//! (`ssx3_core::config`, under the environment). The overlay reads and
//! writes through it; settings the window applies while running (field of
//! view, aspect, resolution, catch-up, fullscreen, the renderer's options)
//! are read through [`get`], which sees changes made in the overlay.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::RwLock;

use ssx3_engine::settings_menu::{View, ITEMS};

struct State {
    values: BTreeMap<String, String>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);

fn path() -> PathBuf {
    ssx3_core::platform_paths::save_file(
        "SSX3_SETTINGS",
        "ssx3-settings.cfg",
        PathBuf::from("saves/ssx3-settings.cfg"),
    )
}

fn parse(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.starts_with('#') {
                return None;
            }
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .filter(|(k, _)| ITEMS.iter().any(|i| i.key == k))
        .collect()
}

/// Read the settings file (the environment over it). Call first thing in
/// `main`, before the engine boots.
pub fn load() {
    let mut values = std::fs::read_to_string(path())
        .map(|t| parse(&t))
        .unwrap_or_default();
    for item in ITEMS {
        if let Ok(v) = std::env::var(item.key) {
            values.insert(item.key.to_string(), v);
        }
    }
    *STATE.write().unwrap() = Some(State { values });
}

/// A setting's current value (`None`: the default).
pub fn get(key: &str) -> Option<String> {
    match STATE.read().unwrap().as_ref() {
        Some(s) => s.values.get(key).filter(|v| !v.is_empty()).cloned(),
        None => std::env::var(key).ok().filter(|v| !v.is_empty()),
    }
}

/// The engine's view of the settings: the file (with the environment over
/// it) for the overlay's keys, the environment for every other key. The
/// overlay steps through [`Desktop`] and shows what it reads back, so a
/// stepped row shows its new value at once.
pub struct Desktop;

impl ssx3_engine::Settings for Desktop {
    fn get(&self, key: &str) -> Option<String> {
        match ITEMS.iter().find(|i| i.key == key) {
            Some(_) => get(key),
            None => std::env::var(key).ok().filter(|v| !v.is_empty()),
        }
    }
    fn set(&self, key: &str, value: &str) {
        set(key, value);
    }
}

/// Change a setting and save the file.
pub fn set(key: &str, value: &str) {
    let mut g = STATE.write().unwrap();
    let s = g.get_or_insert_with(|| State {
        values: BTreeMap::new(),
    });
    s.values.insert(key.to_string(), value.to_string());
    let mut text = String::from("# SSX 3 settings (edited by the settings overlay, F10). The SSX3_* environment\n# variables of the same names override these.\n");
    for item in ITEMS.iter().filter(|i| !i.debug) {
        if let Some(v) = s.values.get(item.key).filter(|v| !v.is_empty()) {
            text += &format!("{} = {v}\n", item.key);
        }
    }
    let p = path();
    if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&p, text) {
        eprintln!("[settings] cannot write {}: {e}", p.display());
    }
}

// ------------------------------------------------------------------ overlay

/// The overlay panel over `view`: its rows plus "Close", `view.selected`
/// highlighted. RGBA8 words (`r | g << 8 | b << 16 | a << 24`), 1 pixel
/// per font pixel (the presenter scales it up). `close_hint` names the
/// desktop's close key (`"F10/ESC"`); a phone passes `""`.
pub fn draw(view: &View<'_>, close_hint: &str) -> (u32, u32, Vec<u32>) {
    const W: u32 = 320;
    // The rows: the settings, then "Close". At most VISIBLE at a time,
    // scrolled to keep the selection in view (centred where possible).
    let total = view.rows.len() + 1;
    let shown = total.min(VISIBLE);
    let top = view.selected.saturating_sub(shown / 2).min(total - shown);
    let h = HEAD_H + shown as u32 * ROW + FOOT_H;
    let mut img = vec![rgba(10, 20, 40, 225); (W * h) as usize];
    let fill = |img: &mut Vec<u32>, x0: u32, y0: u32, w: u32, hh: u32, c: u32| {
        for y in y0..(y0 + hh).min(h) {
            for x in x0..(x0 + w).min(W) {
                img[(y * W + x) as usize] = c;
            }
        }
    };
    let orange = rgba(255, 120, 20, 255);
    let white = rgba(235, 240, 250, 255);
    let grey = rgba(150, 165, 190, 255);
    // Frame and title bar.
    fill(&mut img, 0, 0, W, 2, orange);
    fill(&mut img, 0, h - 2, W, 2, orange);
    text(&mut img, W, PAD, TITLE_Y, "SETTINGS", orange);
    text(
        &mut img,
        W,
        W - PAD - 8 * close_hint.len() as u32,
        TITLE_Y,
        close_hint,
        grey,
    );
    let mut y = HEAD_H;
    for i in top..top + shown {
        let selected = i == view.selected;
        if selected {
            fill(&mut img, 4, y - 2, W - 8, ROW, rgba(255, 120, 20, 90));
        }
        let mut c = if selected { white } else { grey };
        let Some(row) = view.rows.get(i) else {
            text(&mut img, W, PAD, y, "Close", c);
            y += ROW;
            continue;
        };
        // The debug group: a rule above it, its labels in blue.
        if row.debug {
            if i > 0 && !view.rows[i - 1].debug {
                fill(&mut img, PAD, y - 3, W - 20, 1, orange);
            }
            if !selected {
                c = rgba(120, 190, 235, 255);
            }
        }
        let label = if row.live {
            row.label.to_string()
        } else {
            format!("{}*", row.label)
        };
        text(&mut img, W, PAD, y, &label, c);
        let mut value = row.value.to_string();
        if row.env_set {
            value += " (env)";
        }
        let vx = W - PAD - 8 * value.len() as u32;
        text(
            &mut img,
            W,
            vx,
            y,
            &value,
            if selected { orange } else { white },
        );
        if selected {
            text(&mut img, W, vx - 12, y, "<", orange);
        }
        y += ROW;
    }
    // Scroll markers: more rows above / below.
    if top > 0 {
        text(&mut img, W, W / 2 - 4, 18, "^", orange);
    }
    if top + shown < total {
        text(&mut img, W, W / 2 - 4, y - 2, "v", orange);
    }
    let note = if view.restart_pending {
        "* changed: applies after a restart"
    } else {
        "* applies after a restart"
    };
    text(
        &mut img,
        W,
        PAD,
        h - 16,
        note,
        if view.restart_pending { orange } else { grey },
    );
    (W, h, img)
}

/// Rows the overlay shows at once (it scrolls).
const VISIBLE: usize = 16;

/// Panel geometry (the golden draw hash pins every pixel these place).
const ROW: u32 = 12; // row height
const HEAD_H: u32 = 28; // title bar and top margin
const FOOT_H: u32 = 26; // restart note and bottom margin
const PAD: u32 = 10; // side margin
const TITLE_Y: u32 = 9; // title baseline

fn rgba(r: u8, g: u8, b: u8, a: u32) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16 | a << 24
}

fn text(img: &mut [u32], w: u32, x: u32, y: u32, s: &str, c: u32) {
    use font8x8::UnicodeFonts;
    for (k, ch) in s.chars().enumerate() {
        let Some(glyph) = font8x8::BASIC_FONTS.get(ch) else {
            continue;
        };
        for (gy, row) in glyph.iter().enumerate() {
            for gx in 0..8 {
                if row & (1 << gx) != 0 {
                    let (px, py) = (x + k as u32 * 8 + gx, y + gy as u32);
                    if px < w {
                        if let Some(p) = img.get_mut((py * w + px) as usize) {
                            *p = c;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_engine::settings_menu::{Action, Menu, Outcome};
    use std::sync::Mutex;

    /// Tests that set the global store take this (the golden fixture and
    /// the wiring test below would otherwise race each other).
    static STATE_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn file_lines() {
        let m = parse("# c\nSSX3_FOV = 1.2\nSSX3_BOGUS=1\n SSX3_TICK_HZ=120 \n");
        assert_eq!(m.get("SSX3_FOV").map(String::as_str), Some("1.2"));
        assert_eq!(m.get("SSX3_TICK_HZ").map(String::as_str), Some("120"));
        assert!(!m.contains_key("SSX3_BOGUS"));
    }

    fn open_menu() -> Menu<'static> {
        Menu::new(ITEMS.iter().cloned().collect())
    }

    #[test]
    fn overlay_scrolls_to_the_selection() {
        // Every row, including "Close", can be selected and drawn.
        for sel in 0..=ITEMS.len() {
            let mut menu = open_menu();
            for _ in 0..sel {
                menu.input(&Desktop, Action::Down);
            }
            let (w, h, img) = draw(&menu.view(&Desktop), "F10/ESC");
            assert_eq!(img.len(), (w * h) as usize);
            assert!(h <= HEAD_H + VISIBLE as u32 * ROW + FOOT_H);
        }
    }

    #[test]
    fn close_hint_is_front_end_text() {
        // An empty hint (a phone, which opens the menu with a chord)
        // and the desktop hint both draw valid panels, differently.
        let menu = open_menu();
        let view = menu.view(&Desktop);
        let (w, h, img) = draw(&view, "F10/ESC");
        assert_eq!(img.len(), (w * h) as usize);
        let (_, _, img2) = draw(&view, "");
        assert_eq!(img2.len(), (w * h) as usize);
        assert_ne!(img, img2);
    }

    /// Byte-identical-output guard for the shared menu: every row ×
    /// restart footer over a fixture store, hashed into one number. The
    /// hash stays put through the move into the engine; the desktop keeps
    /// passing `"F10/ESC"`, so its output never changes.
    #[test]
    fn golden_draw_hashes() {
        let _lock = STATE_LOCK.lock().unwrap();
        fn fnv(bytes: &[u8], mut h: u64) -> u64 {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
            h
        }
        let mut values = BTreeMap::new();
        values.insert("SSX3_FOV".to_string(), "1.2".to_string());
        values.insert("SSX3_ASPECT".to_string(), "cover".to_string());
        values.insert("SSX3_TICK_HZ".to_string(), "120".to_string());
        values.insert("SSX3_SUN".to_string(), "flare".to_string());
        *STATE.write().unwrap() = Some(State { values });
        // The `(env)` marker reads the process environment, the engine's
        // env-first precedence: the fixture's env-set row needs it set.
        let prior_fov = std::env::var("SSX3_FOV").ok();
        std::env::set_var("SSX3_FOV", "1.2");
        let mut h = 0xcbf29ce484222325u64;
        for sel in 0..=ITEMS.len() {
            for restart in [false, true] {
                let mut menu = open_menu();
                for _ in 0..sel {
                    menu.input(&Desktop, Action::Down);
                }
                let mut view = menu.view(&Desktop);
                // Both footers over the same values (navigation never
                // stores; the latch is the engine's, tested there).
                view.restart_pending = restart;
                let (w, hh, img) = draw(&view, "F10/ESC");
                h = fnv(&w.to_le_bytes(), h);
                h = fnv(&hh.to_le_bytes(), h);
                for p in &img {
                    h = fnv(&p.to_le_bytes(), h);
                }
            }
        }
        match prior_fov {
            Some(v) => std::env::set_var("SSX3_FOV", v),
            None => std::env::remove_var("SSX3_FOV"),
        }
        *STATE.write().unwrap() = None;
        assert_eq!(h, GOLDEN_DRAW_HASHES);
    }

    /// `golden_draw_hashes` over the fixture above (a restart row stepped,
    /// a live row stepped, an env-set row, a debug row).
    const GOLDEN_DRAW_HASHES: u64 = 13803755194567369201;

    /// The desktop wiring, end to end: stepping a restart row through
    /// `Menu` over the desktop store shows the stepped value and latches
    /// the footer; stepping an env-set row shows the step (the environment
    /// no longer shadows the overlay's own store).
    #[test]
    fn stepped_rows_show_and_latch_through_the_desktop_store() {
        let _lock = STATE_LOCK.lock().unwrap();
        let mut values = BTreeMap::new();
        values.insert("SSX3_TICK_HZ".to_string(), "120".to_string());
        values.insert("SSX3_FOV".to_string(), "1.2".to_string());
        *STATE.write().unwrap() = Some(State { values });
        // The FOV row is env-set (its `(env)` marker stays); the settings
        // file it writes goes to a temp dir.
        let prior_fov = std::env::var("SSX3_FOV").ok();
        std::env::set_var("SSX3_FOV", "1.2");
        let prior_settings = std::env::var("SSX3_SETTINGS").ok();
        let scratch = std::env::temp_dir().join("ssx3-test-menu-settings");
        let _ = std::fs::create_dir_all(&scratch);
        std::env::set_var("SSX3_SETTINGS", scratch.join("ssx3-settings.cfg"));
        // Restart row first: the stepped value shows, the footer latches.
        let mut menu = open_menu();
        assert!(matches!(
            menu.input(&Desktop, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
        ));
        let view = menu.view(&Desktop);
        assert_eq!(view.rows[0].value, "144 Hz (exp.)");
        assert!(view.restart_pending);
        // Then the env-set live row: two Downs to FOV, Right steps it.
        menu.input(&Desktop, Action::Down);
        menu.input(&Desktop, Action::Down);
        assert!(matches!(
            menu.input(&Desktop, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_FOV"
        ));
        let view = menu.view(&Desktop);
        assert_eq!(view.rows[2].value, "+30%");
        assert!(view.rows[2].env_set);
        assert!(view.restart_pending);
        // The latched footer draws orange (the frame borders are orange
        // too, so look only at the footer text rows above them).
        let orange = 255u32 | (120u32 << 8) | (20u32 << 16) | (255u32 << 24);
        let footer_is_orange = |(w, h, img): (u32, u32, Vec<u32>)| {
            (h - 16..h - 2).any(|y| (0..w).any(|x| img[(y * w + x) as usize] == orange))
        };
        assert!(footer_is_orange(draw(&view, "F10/ESC")));
        assert!(!footer_is_orange(draw(
            &open_menu().view(&Desktop),
            "F10/ESC"
        )));
        match prior_fov {
            Some(v) => std::env::set_var("SSX3_FOV", v),
            None => std::env::remove_var("SSX3_FOV"),
        }
        match prior_settings {
            Some(v) => std::env::set_var("SSX3_SETTINGS", v),
            None => std::env::remove_var("SSX3_SETTINGS"),
        }
        *STATE.write().unwrap() = None;
    }
}
