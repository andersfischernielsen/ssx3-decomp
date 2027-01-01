//! Settings: what the player chose, kept in `saves/ssx3-settings.cfg`
//! (`SSX3_SETTINGS=<path>` elsewhere) and edited in the settings overlay
//! (F10 in the window).
//!
//! The file holds only values the player set through the menu (or wrote by
//! hand), one `KEY = value` line each, in order. Keys the table does not
//! know (another front end's, a plugin's later) are kept on save.
//! In memory the session holds the file's values with the environment over
//! them (the environment wins, as on main) plus every step made in the
//! menu; the file itself never takes an environment value.
//! [`Desktop`] is the engine's settings and so every crate's
//! (`ssx3_core::config`, under the environment). The overlay reads and
//! writes the file through it; settings the window applies while running
//! (field of view, aspect, resolution, catch-up, fullscreen, the
//! renderer's options) are read through [`get`], which sees changes made
//! in the overlay.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::RwLock;

use ssx3_engine::settings_menu::{ITEMS, View};

struct State {
    /// What runs and what the overlay shows: the file's values with the
    /// environment over them, plus every step made in the menu.
    values: BTreeMap<String, String>,
    /// The file's own rows, in order. Only these are written, and only
    /// with non-default values; the environment never lands here.
    file: Vec<(String, String)>,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);

fn path() -> PathBuf {
    ssx3_core::platform_paths::save_file(
        "SSX3_SETTINGS",
        "ssx3-settings.cfg",
        PathBuf::from("saves/ssx3-settings.cfg"),
    )
}

fn parse(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        let k = k.trim();
        // Only the game's own keys, known or not; comments and anything
        // else never reach the file values. A repeated key keeps its first
        // position with the last value, as the old keyed map did.
        if !k.starts_with("SSX3_") {
            continue;
        }
        if let Some(slot) = out.iter_mut().find(|(k2, _)| k2 == k) {
            slot.1 = v.trim().to_string();
        } else {
            out.push((k.to_string(), v.trim().to_string()));
        }
    }
    out
}

/// Read the settings file: only what the player chose (or wrote by hand).
/// The environment joins in memory (below) and is never written back.
/// Call first thing in `main`, before the engine boots.
pub fn load() {
    let file: Vec<(String, String)> = std::fs::read_to_string(path())
        .map(|t| parse(&t))
        .unwrap_or_default();
    let mut values: BTreeMap<String, String> = file.iter().cloned().collect();
    for key in ITEMS.iter().map(|i| i.key).chain(GAME_KEYS.iter().copied()) {
        if let Ok(v) = std::env::var(key) {
            values.insert(key.to_string(), v);
        }
    }
    *STATE.write().unwrap() = Some(State { values, file });
}

/// A setting's current value (`None`: the default): the file's value with
/// the environment over it, plus every step made in the menu.
pub fn get(key: &str) -> Option<String> {
    match STATE.read().unwrap().as_ref() {
        Some(s) => s.values.get(key).filter(|v| !v.is_empty()).cloned(),
        None => std::env::var(key).ok().filter(|v| !v.is_empty()),
    }
}

/// The engine's view of the settings: the file's values with the
/// environment over them for the overlay's keys, the environment for every
/// other key. The overlay steps through [`Desktop`] and shows what it reads
/// back, so a stepped row shows its new value at once.
pub struct Desktop;

/// Keys the game's own menus keep in the file (no row of the overlay): its
/// options that the memory card has no room for.
const GAME_KEYS: &[&str] = &[ssx3_core::speakers::KEY];

impl ssx3_engine::Settings for Desktop {
    fn get(&self, key: &str) -> Option<String> {
        if ITEMS.iter().any(|i| i.key == key) || GAME_KEYS.contains(&key) {
            get(key)
        } else {
            std::env::var(key).ok().filter(|v| !v.is_empty())
        }
    }
    fn set(&self, key: &str, value: &str) {
        set(key, value);
    }
}

/// Whether `key` is one of the debug group's (drawn apart, never saved).
fn is_debug_key(key: &str) -> bool {
    ITEMS.iter().any(|i| i.key == key && i.debug)
}

/// Change a setting and save the file. The session always takes the step
/// (the overlay shows it); the file takes only player choices, updated in
/// place and appended when new, removed on the default. The environment
/// never lands in the file.
pub fn set(key: &str, value: &str) {
    let mut g = STATE.write().unwrap();
    let s = g.get_or_insert_with(|| State {
        values: BTreeMap::new(),
        file: Vec::new(),
    });
    s.values.insert(key.to_string(), value.to_string());
    if value.is_empty() {
        s.file.retain(|(k, _)| k != key);
    } else if let Some(slot) = s.file.iter_mut().find(|(k, _)| k == key) {
        slot.1 = value.to_string();
    } else {
        s.file.push((key.to_string(), value.to_string()));
    }
    let mut text = String::from(
        "# SSX 3 settings (edited by the settings overlay, F10). The SSX3_* environment\n# variables of the same names override these.\n",
    );
    for (k, v) in &s.file {
        if v.is_empty() || is_debug_key(k) {
            continue;
        }
        text += &format!("{k} = {v}\n");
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
                    if px < w
                        && let Some(p) = img.get_mut((py * w + px) as usize)
                    {
                        *p = c;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_engine::Settings;
    use ssx3_engine::settings_menu::{Action, Menu, Outcome};
    use std::sync::Mutex;

    /// Tests that set the global store take this (the golden fixture and
    /// the wiring test below would otherwise race each other).
    static STATE_LOCK: Mutex<()> = Mutex::new(());

    /// Run `f` with the settings file holding `fixture`, `env` applied
    /// (`Some` sets, `None` removes), loaded the real way: the session
    /// merges the environment over the file exactly as in the game.
    /// Restores the environment, the file location and the store after.
    fn with_temp_store(fixture: &str, env: &[(&str, Option<&str>)], f: impl FnOnce()) {
        let _lock = STATE_LOCK.lock().unwrap();
        let dir = std::env::temp_dir().join(format!("ssx3-test-settings-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut keys = vec!["SSX3_SETTINGS"];
        keys.extend(env.iter().map(|(k, _)| *k));
        let priors: Vec<(&str, Option<String>)> =
            keys.iter().map(|k| (*k, std::env::var(k).ok())).collect();
        // SAFETY: test-only environment write, as before Rust 2024 made it `unsafe`.
        unsafe { std::env::set_var("SSX3_SETTINGS", dir.join("ssx3-settings.cfg")) };
        std::fs::write(path(), fixture).unwrap();
        for (k, v) in env {
            match v {
                // SAFETY: test-only environment write, as before Rust 2024 made it `unsafe`.
                Some(v) => unsafe { std::env::set_var(k, v) },
                None => unsafe { std::env::remove_var(k) },
            }
        }
        load();
        f();
        for (k, v) in priors {
            match v {
                // SAFETY: test-only environment write, as before Rust 2024 made it `unsafe`.
                Some(v) => unsafe { std::env::set_var(k, v) },
                None => unsafe { std::env::remove_var(k) },
            }
        }
        *STATE.write().unwrap() = None;
    }

    fn settings_file() -> String {
        std::fs::read_to_string(path()).unwrap_or_default()
    }

    #[test]
    fn old_emulation_rows_in_the_file_are_ignored() {
        let old = "SSX3_SND=iop\nSSX3_IOP_SIO2=1\nSSX3_RENDER=emu\nSSX3_NATIVE_FILES=0\n";
        let unset: Vec<_> = old
            .lines()
            .map(|l| (l.split_once('=').unwrap().0, None))
            .collect();
        with_temp_store(old, &unset, || {
            for &(key, _) in &unset {
                assert_eq!(Desktop.get(key), None, "{key}");
            }
        });
    }

    #[test]
    fn file_lines() {
        // Known and unknown SSX3_* keys stay, in order; comments and other
        // keys never reach the file values.
        let m = parse("# c\nSSX3_FOV = 1.2\nSSX3_BOGUS=1\n SSX3_TICK_HZ=120 \nNOT_A_SETTING=1\n");
        let keys: Vec<&str> = m.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["SSX3_FOV", "SSX3_BOGUS", "SSX3_TICK_HZ"]);
        assert_eq!(m[0].1, "1.2");
    }

    #[test]
    fn env_set_row_reads_the_env_value_at_start() {
        // The environment wins over the file, as on main; the row shows it.
        with_temp_store("SSX3_FOV = 1.1\n", &[("SSX3_FOV", Some("1.3"))], || {
            assert_eq!(get("SSX3_FOV").as_deref(), Some("1.3"));
            let menu = open_menu();
            let view = menu.view(&Desktop);
            assert_eq!(view.rows[fov_row()].value, "+30%");
            assert!(view.rows[fov_row()].env_set);
        });
    }

    #[test]
    fn env_set_values_never_reach_the_file() {
        // Saving another row writes the file's own rows only: the env-set
        // value reads back but is never stored.
        with_temp_store(
            "SSX3_FOV = 1.2\n",
            &[("SSX3_MENU_ASPECT", Some("cover"))],
            || {
                assert_eq!(get("SSX3_MENU_ASPECT").as_deref(), Some("cover"));
                Desktop.set("SSX3_TICK_HZ", "120");
                let text = settings_file();
                assert!(text.contains("SSX3_FOV = 1.2\n"), "{text}");
                assert!(text.contains("SSX3_TICK_HZ = 120\n"), "{text}");
                assert!(!text.contains("SSX3_MENU_ASPECT"), "{text}");
            },
        );
    }

    #[test]
    fn stepping_an_env_set_row_runs_and_writes_the_step() {
        // The step applies to the session (so it runs) and lands in the
        // file under the row's key; the env value itself is never written.
        with_temp_store("SSX3_FOV = 1.1\n", &[("SSX3_FOV", Some("1.3"))], || {
            let mut menu = open_menu();
            for _ in 0..fov_row() {
                menu.input(&Desktop, Action::Down);
            }
            assert!(matches!(
                menu.input(&Desktop, Action::Right),
                Outcome::Changed { key, .. } if key == "SSX3_FOV"
            ));
            assert_eq!(get("SSX3_FOV").as_deref(), Some("1.4"));
            assert_eq!(menu.view(&Desktop).rows[fov_row()].value, "+40%");
            let text = settings_file();
            assert!(text.contains("SSX3_FOV = 1.4\n"), "{text}");
            assert!(!text.contains("1.3"), "{text}");
        });
    }

    #[test]
    fn file_value_under_env_survives_a_save_untouched() {
        // Saving another row keeps the file's own value under an env-set
        // row; the env value never replaces it on disk.
        with_temp_store("SSX3_FOV = 1.1\n", &[("SSX3_FOV", Some("1.3"))], || {
            Desktop.set("SSX3_TICK_HZ", "120");
            let text = settings_file();
            assert!(text.contains("SSX3_FOV = 1.1\n"), "{text}");
            assert!(!text.contains("1.3"), "{text}");
        });
    }

    #[test]
    fn unknown_keys_survive_a_save_in_order() {
        // A hand-written key the table does not know stays, where it was.
        with_temp_store("SSX3_FOV = 1.2\nSSX3_FUTURE = 1\n", &[], || {
            Desktop.set("SSX3_TICK_HZ", "120");
            let text = settings_file();
            let fov = text.find("SSX3_FOV").unwrap();
            let future = text.find("SSX3_FUTURE").unwrap();
            let tick = text.find("SSX3_TICK_HZ").unwrap();
            assert!(fov < future && future < tick, "{text}");
        });
    }

    #[test]
    fn step_to_default_removes_the_line() {
        // Stepping a row back to its "" choice drops the line (and the
        // read-back falls to the default).
        with_temp_store("SSX3_TICK_HZ = 120\n", &[("SSX3_TICK_HZ", None)], || {
            let mut menu = open_menu();
            assert!(matches!(
                menu.input(&Desktop, Action::Left),
                Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
            ));
            let text = settings_file();
            assert!(!text.contains("SSX3_TICK_HZ"), "{text}");
            assert_eq!(Desktop.get("SSX3_TICK_HZ"), None);
            assert_eq!(menu.view(&Desktop).rows[0].value, "60 Hz");
            assert!(menu.view(&Desktop).rows[0].default);
        });
    }

    #[test]
    fn rows_report_whether_they_show_the_default() {
        // The default flag follows the shown value ("" choice), not the
        // environment: FOV is set, CATCHUP is untouched.
        with_temp_store(
            "SSX3_FOV = 1.2\n",
            &[("SSX3_FOV", None), ("SSX3_CATCHUP", None)],
            || {
                let menu = open_menu();
                let view = menu.view(&Desktop);
                assert!(!view.rows[fov_row()].default);
                assert_eq!(view.rows[fov_row()].value, "+20%");
                let catchup_at = ITEMS.iter().position(|i| i.key == "SSX3_CATCHUP").unwrap();
                assert!(view.rows[catchup_at].default);
            },
        );
    }

    fn open_menu() -> Menu<'static> {
        Menu::new(ITEMS.iter().cloned().collect())
    }

    fn fov_row() -> usize {
        ITEMS.iter().position(|i| i.key == "SSX3_FOV").unwrap()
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
        fn fnv(bytes: &[u8], mut h: u64) -> u64 {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100_0000_01b3);
            }
            h
        }
        // The `(env)` marker reads the process environment, the engine's
        // env-first precedence: the fixture's env-set row needs it set.
        with_temp_store(
            "SSX3_FOV = 1.2\nSSX3_MENU_ASPECT = cover\nSSX3_TICK_HZ = 120\nSSX3_SUN = flare\n",
            &[("SSX3_FOV", Some("1.2"))],
            || {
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
                assert_eq!(h, GOLDEN_DRAW_HASHES);
            },
        );
    }

    /// `golden_draw_hashes` over the fixture above (a restart row stepped,
    /// a live row stepped, an env-set row, a debug row).
    const GOLDEN_DRAW_HASHES: u64 = 10056271509138917597;

    /// The desktop wiring, end to end: stepping a restart row through
    /// `Menu` over the desktop store shows the stepped value and latches
    /// the footer; stepping an env-set row shows the step (the session
    /// holds the environment over the file, as on main).
    #[test]
    fn stepped_rows_show_and_latch_through_the_desktop_store() {
        // The FOV row is env-set (its `(env)` marker stays).
        with_temp_store(
            "SSX3_TICK_HZ = 120\nSSX3_FOV = 1.2\n",
            &[("SSX3_FOV", Some("1.2"))],
            || {
                // Restart row first: the stepped value shows, the footer latches.
                let mut menu = open_menu();
                assert!(matches!(
                    menu.input(&Desktop, Action::Right),
                    Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
                ));
                let view = menu.view(&Desktop);
                assert_eq!(view.rows[0].value, "144 Hz (exp.)");
                assert!(view.restart_pending);
                // Then the env-set live row: Down to FOV, Right steps it.
                for _ in 0..fov_row() {
                    menu.input(&Desktop, Action::Down);
                }
                assert!(matches!(
                    menu.input(&Desktop, Action::Right),
                    Outcome::Changed { key, .. } if key == "SSX3_FOV"
                ));
                let view = menu.view(&Desktop);
                assert_eq!(view.rows[fov_row()].value, "+30%");
                assert!(view.rows[fov_row()].env_set);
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
            },
        );
    }
}
