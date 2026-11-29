//! Settings: what the `SSX3_*` environment variables choose, kept in
//! `saves/ssx3-settings.cfg` (`SSX3_SETTINGS=<path>` elsewhere) and edited in
//! the settings overlay (F10 in the window).
//!
//! The file holds `KEY = value` lines with the environment variables' names.
//! [`Desktop`] is the engine's settings and so every crate's
//! (`ssx3_core::config`, under the environment). Settings the window
//! applies while running (field of view, aspect, resolution, catch-up,
//! fullscreen, the renderer's options) are read through [`get`], which sees
//! changes made in the overlay; the others keep their value from startup
//! until the next start.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::RwLock;

/// One setting: its variable, label, the values offered (`""` = the
/// default, variable unset) and whether a change applies at once.
pub struct Item {
    pub key: &'static str,
    pub label: &'static str,
    pub choices: &'static [(&'static str, &'static str)],
    pub live: bool,
}

pub const ITEMS: &[Item] = &[
    Item {
        key: "SSX3_TICK_HZ",
        label: "Game rate",
        choices: &[
            ("", "60 Hz"),
            ("120", "120 Hz (exp.)"),
            ("144", "144 Hz (exp.)"),
            ("240", "240 Hz (exp.)"),
        ],
        live: false,
    },
    Item {
        key: "SSX3_CATCHUP",
        label: "Keep speed when slow",
        choices: &[("", "On"), ("0", "Off")],
        live: true,
    },
    Item {
        key: "SSX3_FOV",
        label: "Field of view",
        choices: &[
            ("0.9", "-10%"),
            ("", "Standard"),
            ("1.1", "+10%"),
            ("1.2", "+20%"),
            ("1.3", "+30%"),
            ("1.4", "+40%"),
            ("1.5", "+50%"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_ASPECT",
        label: "Aspect ratio",
        choices: &[
            ("", "Fill window"),
            ("16:9", "16:9"),
            ("4:3", "4:3 (original)"),
            ("cover", "Cover (menus fill)"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_HUD_EDGE",
        label: "Race HUD at screen edges",
        choices: &[("", "On"), ("0", "Off (centred, 4:3)")],
        live: true,
    },
    Item {
        key: "SSX3_RESOLUTION",
        label: "Resolution",
        choices: &[("", "100%"), ("75", "75%"), ("50", "50%")],
        live: true,
    },
    Item {
        key: "SSX3_ANISO",
        label: "Anisotropic filter",
        choices: &[
            ("1", "Off"),
            ("2", "2x"),
            ("4", "4x"),
            ("8", "8x"),
            ("", "16x"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_FULLSCREEN",
        label: "Fullscreen",
        choices: &[("", "Off"), ("1", "On")],
        live: true,
    },
    // Modern graphics (all off/original by default: the game as it was).
    Item {
        key: "SSX3_AA",
        label: "Anti-aliasing",
        choices: &[("", "Off"), ("fxaa", "FXAA")],
        live: true,
    },
    Item {
        key: "SSX3_LOD_BIAS",
        label: "Texture sharpness",
        choices: &[
            ("0.5", "Soft"),
            ("", "Standard"),
            ("-0.5", "Sharp"),
            ("-1", "Sharper"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_AO",
        label: "Ambient occlusion",
        choices: &[("", "Off"), ("1", "On")],
        live: true,
    },
    Item {
        key: "SSX3_SHADOWS",
        label: "Real-time lighting",
        choices: &[("", "Off"), ("1", "On (exp.)")],
        live: true,
    },
    Item {
        key: "SSX3_BLOOM",
        label: "Bloom",
        choices: &[("", "Original"), ("modern", "Modern"), ("off", "Off")],
        live: true,
    },
    Item {
        key: "SSX3_SNOW",
        label: "Snow sparkle",
        choices: &[("", "Off"), ("1", "On")],
        live: true,
    },
    Item {
        key: "SSX3_FAST_MATH",
        label: "Fast math",
        choices: &[("", "Off"), ("1", "On")],
        live: false,
    },
    Item {
        key: "SSX3_RENDER",
        label: "Renderer",
        choices: &[("", "Native (wgpu)"), ("emu", "Emulated GS")],
        live: false,
    },
    Item {
        key: "SSX3_SND",
        label: "Sound",
        choices: &[("", "Native mixer"), ("iop", "Emulated IOP")],
        live: false,
    },
    Item {
        key: "SSX3_IOP_SIO2",
        label: "Pads & memory card",
        choices: &[("", "Native"), ("1", "Emulated IOP")],
        live: false,
    },
    Item {
        key: "SSX3_NATIVE_FILES",
        label: "Game files",
        choices: &[("", "Native"), ("0", "Emulated CD")],
        live: false,
    },
    Item {
        key: "SSX3_SKIP_MOVIES",
        label: "Intro movies",
        choices: &[("", "Play"), ("1", "Skip")],
        live: false,
    },
    // Debug: the real-time lighting's views and switches (the renderer's
    // debug knobs, `ssx3_gfx::DEBUG_KNOBS`, `docs/options.md`). Last, set
    // apart in the overlay, and not saved: they last for this run.
    Item {
        key: "SSX3_SHADOW_SHOW",
        label: "Lighting view",
        choices: &[
            ("", "Off"),
            ("factor", "Shadow factor"),
            ("cascade", "Cascades"),
            ("ndl", "N.L"),
            ("normals", "Normals"),
            ("sunlit", "Sun lit"),
            ("fit", "Fit data"),
            ("stripcol", "Strip colour"),
            ("wp", "World position"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_GFX_SHOW",
        label: "Buffer view",
        choices: &[
            ("", "Off"),
            ("shadow-map", "Shadow map"),
            ("world", "World pos."),
            ("normal", "Normals"),
            ("light-uv", "Light UV"),
            ("light-depth", "Light depth"),
            ("ao", "AO mask"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_SUN",
        label: "Sun direction",
        choices: &[
            ("", "Game"),
            ("flare", "Sun sprite"),
            ("90,85", "Overhead"),
            ("0,45", "High +X"),
            ("0,15", "Low +X"),
            ("90,15", "Low +Y"),
            ("180,15", "Low -X"),
            ("270,15", "Low -Y"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_CASTERS",
        label: "Shadow casters",
        choices: &[
            ("", "All"),
            ("patches", "Patches only"),
            ("instances", "Instances only"),
            ("shown", "Shown sections"),
            ("no-world", "On-screen only"),
            ("no-items", "World only"),
            ("no-pass", "None"),
        ],
        live: true,
    },
    Item {
        key: "SSX3_BAKED",
        label: "Baked lighting",
        choices: &[
            ("", "Off"),
            ("tint", "Tint"),
            ("baked", "Full bake"),
            ("sub-only", "Bake only"),
            ("no-sub", "No sub layer"),
            ("no-add", "No add layer"),
        ],
        live: true,
    },
];

/// Whether `item` is one of the debug group's (not saved; drawn apart).
pub fn is_debug(item: &Item) -> bool {
    ssx3_gfx::DEBUG_KNOBS.contains(&item.key)
}

struct State {
    values: BTreeMap<String, String>,
    /// The values at startup (settings that apply at the next start).
    boot: BTreeMap<String, String>,
    /// Keys the environment set when the program started (they win over the
    /// file at the next start too).
    from_env: Vec<String>,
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
    let mut from_env = Vec::new();
    for item in ITEMS {
        if let Ok(v) = std::env::var(item.key) {
            values.insert(item.key.to_string(), v);
            from_env.push(item.key.to_string());
        }
    }
    let boot = values.clone();
    *STATE.write().unwrap() = Some(State {
        values,
        boot,
        from_env,
    });
}

/// A setting's current value (`None`: the default).
pub fn get(key: &str) -> Option<String> {
    match STATE.read().unwrap().as_ref() {
        Some(s) => s.values.get(key).filter(|v| !v.is_empty()).cloned(),
        None => std::env::var(key).ok().filter(|v| !v.is_empty()),
    }
}

/// The engine's view of the settings: the file (with the environment over
/// it) for the overlay's keys, the environment for every other key.
pub struct Desktop;

impl ssx3_engine::Settings for Desktop {
    fn get(&self, key: &str) -> Option<String> {
        match ITEMS.iter().find(|i| i.key == key) {
            Some(i) if i.live => get(key),
            // Applies at the next start: the value at startup.
            Some(_) => STATE
                .read()
                .unwrap()
                .as_ref()
                .and_then(|s| s.boot.get(key).filter(|v| !v.is_empty()).cloned()),
            None => std::env::var(key).ok().filter(|v| !v.is_empty()),
        }
    }
}

/// Whether the environment set `key` at startup.
pub fn from_env(key: &str) -> bool {
    STATE
        .read()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.from_env.iter().any(|k| k == key))
}

/// Change a setting and save the file.
pub fn set(key: &str, value: &str) {
    let mut g = STATE.write().unwrap();
    let s = g.get_or_insert_with(|| State {
        values: BTreeMap::new(),
        boot: BTreeMap::new(),
        from_env: Vec::new(),
    });
    s.values.insert(key.to_string(), value.to_string());
    let mut text = String::from("# SSX 3 settings (edited by the settings overlay, F10). The SSX3_* environment\n# variables of the same names override these.\n");
    for item in ITEMS.iter().filter(|i| !is_debug(i)) {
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

/// The index of a setting's current value among its choices.
pub fn choice(item: &Item) -> usize {
    let v = get(item.key).unwrap_or_default();
    item.choices
        .iter()
        .position(|(c, _)| *c == v)
        .unwrap_or_else(|| {
            item.choices
                .iter()
                .position(|(c, _)| c.is_empty())
                .unwrap_or(0)
        })
}

/// Step a setting to the next (`+1`) or previous (`-1`) choice; returns its
/// new value.
pub fn step(item: &Item, dir: i32) -> String {
    let n = item.choices.len() as i32;
    let i = (choice(item) as i32 + dir).rem_euclid(n) as usize;
    let v = item.choices[i].0;
    set(item.key, v);
    v.to_string()
}

// ------------------------------------------------------------------ overlay

/// The overlay panel: rows of the settings plus "Close", `sel` highlighted.
/// RGBA8 words (`r | g << 8 | b << 16 | a << 24`), 1 pixel per font pixel
/// (the presenter scales it up).
pub fn draw(sel: usize, restart_pending: bool) -> (u32, u32, Vec<u32>) {
    const W: u32 = 320;
    const ROW: u32 = 12;
    // The rows: the settings, then "Close". At most VISIBLE at a time,
    // scrolled to keep the selection in view (centred where possible).
    let total = ITEMS.len() + 1;
    let shown = total.min(VISIBLE);
    let top = sel.saturating_sub(shown / 2).min(total - shown);
    let h = 28 + shown as u32 * ROW + 26;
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
    text(&mut img, W, 10, 9, "SETTINGS", orange);
    text(&mut img, W, W - 10 - 8 * 7, 9, "F10/ESC", grey);
    let mut y = 28;
    for i in top..top + shown {
        let selected = i == sel;
        if selected {
            fill(&mut img, 4, y - 2, W - 8, ROW, rgba(255, 120, 20, 90));
        }
        let mut c = if selected { white } else { grey };
        let Some(item) = ITEMS.get(i) else {
            text(&mut img, W, 10, y, "Close", c);
            y += ROW;
            continue;
        };
        // The debug group: a rule above it, its labels in blue.
        if is_debug(item) {
            if i > 0 && !is_debug(&ITEMS[i - 1]) {
                fill(&mut img, 10, y - 3, W - 20, 1, orange);
            }
            if !selected {
                c = rgba(120, 190, 235, 255);
            }
        }
        let label = if item.live {
            item.label.to_string()
        } else {
            format!("{}*", item.label)
        };
        text(&mut img, W, 10, y, &label, c);
        let mut value = item.choices[choice(item)].1.to_string();
        if from_env(item.key) {
            value += " (env)";
        }
        let vx = W - 10 - 8 * value.len() as u32;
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
    let note = if restart_pending {
        "* changed: applies after a restart"
    } else {
        "* applies after a restart"
    };
    text(
        &mut img,
        W,
        10,
        h - 16,
        note,
        if restart_pending { orange } else { grey },
    );
    (W, h, img)
}

/// Rows the overlay shows at once (it scrolls).
const VISIBLE: usize = 16;

fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16 | (a as u32) << 24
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

    #[test]
    fn file_lines() {
        let m = parse("# c\nSSX3_FOV = 1.2\nSSX3_BOGUS=1\n SSX3_TICK_HZ=120 \n");
        assert_eq!(m.get("SSX3_FOV").map(String::as_str), Some("1.2"));
        assert_eq!(m.get("SSX3_TICK_HZ").map(String::as_str), Some("120"));
        assert!(!m.contains_key("SSX3_BOGUS"));
    }

    #[test]
    fn overlay_scrolls_to_the_selection() {
        // Every row, including "Close", can be selected and drawn.
        for sel in 0..=ITEMS.len() {
            let (w, h, img) = draw(sel, false);
            assert_eq!(img.len(), (w * h) as usize);
            assert!(h <= 28 + VISIBLE as u32 * 12 + 26);
        }
    }

    #[test]
    fn debug_group_is_last_and_known() {
        // The debug items come after every other one, and the renderer
        // takes each of their keys.
        let first = ITEMS.iter().position(is_debug).unwrap();
        assert!(ITEMS[first..].iter().all(is_debug));
        for i in &ITEMS[first..] {
            assert!(i.live, "{}", i.key);
        }
    }

    #[test]
    fn every_item_has_a_default() {
        for i in ITEMS {
            assert!(i.choices.iter().any(|(v, _)| v.is_empty()), "{}", i.key);
        }
    }

    /// Byte-identical-output guard for the shared-menu move: every row ×
    /// restart footer over a fixture store, hashed into one number. The
    /// hash stays put through the move; the desktop keeps passing
    /// `"F10/ESC"`, so its output never changes.
    #[test]
    fn golden_draw_hashes() {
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
        *STATE.write().unwrap() = Some(State {
            boot: values.clone(),
            values,
            from_env: vec!["SSX3_FOV".to_string()],
        });
        let mut h = 0xcbf29ce484222325u64;
        for sel in 0..=ITEMS.len() {
            for restart in [false, true] {
                let (w, hh, img) = draw(sel, restart);
                h = fnv(&w.to_le_bytes(), h);
                h = fnv(&hh.to_le_bytes(), h);
                for p in &img {
                    h = fnv(&p.to_le_bytes(), h);
                }
            }
        }
        *STATE.write().unwrap() = None;
        assert_eq!(h, GOLDEN_DRAW_HASHES);
    }

    /// `golden_draw_hashes` over the fixture above (a restart row stepped,
    /// a live row stepped, an env-set row, a debug row).
    const GOLDEN_DRAW_HASHES: u64 = 13803755194567369201;
}
