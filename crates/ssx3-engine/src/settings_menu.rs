//! The settings menu every front end offers: the game's settings table
//! (`ITEMS`) and the menu state (`Menu`) over a front end's [`Settings`].
//! The menu reads and writes through the settings; each front end draws
//! [`Menu::view`] with its own font.

use crate::Settings;

/// The variable the menu-aspect choice is stored under. It is named in
/// this one place (the row below and the engine's read of it), so
/// renaming the variable is a one-line change here plus the settings
/// files, docs and front ends that spell it.
pub const ASPECT_KEY: &str = "SSX3_MENU_ASPECT";

/// One setting: its variable, label, the values offered (`""` is the
/// default, the variable unset), whether a change applies at once, and
/// whether it is one of the debug group's (drawn apart, never saved).
/// Built-in rows borrow static strings; a front end builds its own rows
/// over strings it owns (a plugin's rows over its manifest strings).
/// `choices` holds at least one entry with one `""` default; a row with no
/// choices draws blank and never steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub choices: &'a [(&'a str, &'a str)],
    pub live: bool,
    pub debug: bool,
}

const GAME_RATES: &[(&str, &str)] = &[
    ("", "60 Hz"),
    ("90", "90 Hz (exp.)"),
    ("120", "120 Hz (exp.)"),
    ("144", "144 Hz (exp.)"),
    ("240", "240 Hz (exp.)"),
    (ssx3_game::tick::MATCH_DISPLAY, "Match display (exp.)"),
];

/// The highest offered rate that fits the active refresh rate, allowing 1% for modes
/// such as 119.88 Hz, rounded down: Windows reports 89.91 Hz as 89. The default (empty
/// setting) is 60 Hz.
pub(crate) fn display_rate(display_hz: Option<f64>) -> u32 {
    GAME_RATES
        .iter()
        .filter_map(|(value, _)| value.parse::<u32>().ok())
        .filter(|&rate| display_hz.is_some_and(|hz| hz >= (f64::from(rate) * 0.99).floor()))
        .max()
        .unwrap_or(60)
}

pub const ITEMS: &[Item<'static>] = &[
    Item {
        key: "SSX3_TICK_HZ",
        label: "Game rate",
        choices: GAME_RATES,
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_CATCHUP",
        label: "Keep speed when slow",
        choices: &[("", "On"), ("0", "Off")],
        live: true,
        debug: false,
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
        debug: false,
    },
    Item {
        key: ASPECT_KEY,
        label: "Menu aspect",
        choices: &[
            ("", "Fill (16:9)"),
            ("4:3", "Stock (4:3)"),
            ("dynamic", "Dynamic"),
        ],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_HUD_EDGE",
        label: "HUD aspect",
        choices: &[("", "Fill"), ("16:9", "16:9"), ("0", "Stock (4:3)")],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_RESOLUTION",
        label: "Resolution",
        choices: &[("", "100%"), ("75", "75%"), ("50", "50%")],
        live: true,
        debug: false,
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
        debug: false,
    },
    Item {
        key: "SSX3_FULLSCREEN",
        label: "Fullscreen",
        choices: &[("", "Off"), ("1", "On")],
        live: true,
        debug: false,
    },
    // Modern graphics (all off/original by default: the game as it was).
    Item {
        key: "SSX3_AA",
        label: "Anti-aliasing",
        choices: &[("", "Off"), ("fxaa", "FXAA")],
        live: true,
        debug: false,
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
        debug: false,
    },
    Item {
        key: "SSX3_AO",
        label: "Ambient occlusion",
        choices: &[("", "Off"), ("fast", "Fast"), ("1", "Full")],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_SHADOWS",
        label: "Real-time lighting",
        choices: &[("", "Off"), ("1", "On (exp.)")],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_BLOOM",
        label: "Bloom",
        choices: &[("", "Original"), ("modern", "Modern"), ("off", "Off")],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_SNOW",
        label: "Snow sparkle",
        choices: &[("", "Off"), ("1", "On")],
        live: true,
        debug: false,
    },
    Item {
        key: "SSX3_FAST_MATH",
        label: "Fast math",
        choices: &[("", "Off"), ("1", "On")],
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_RENDER",
        label: "Renderer",
        choices: &[("", "Native (wgpu)"), ("emu", "Emulated GS")],
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_SND",
        label: "Sound",
        choices: &[("", "Native mixer"), ("iop", "Emulated IOP")],
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_IOP_SIO2",
        label: "Pads & memory card",
        choices: &[("", "Native"), ("1", "Emulated IOP")],
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_NATIVE_FILES",
        label: "Game files",
        choices: &[("", "Native"), ("0", "Emulated CD")],
        live: false,
        debug: false,
    },
    Item {
        key: "SSX3_SKIP_MOVIES",
        label: "Intro movies",
        choices: &[("", "Play"), ("1", "Skip")],
        live: false,
        debug: false,
    },
    // Debug: the real-time lighting's views and switches (the renderer's
    // debug knobs, `ssx3_gfx::DEBUG_KNOBS`, `docs/options.md`). Last, set
    // apart when drawn, and not saved: they last for this run.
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
        debug: true,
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
        debug: true,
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
        debug: true,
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
        debug: true,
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
        debug: true,
    },
];

/// One menu input; every front end translates its pads and keys to these.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Select,
    Close,
}

/// What one input did; the front end applies live changes itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome<'a> {
    /// Moved, or nothing to do.
    Stay,
    /// The value stepped and stored: the row's key, and whether it applies
    /// at once. Reported only when reading the store back shows the stepped
    /// value: over a read-only store the step lands nowhere and input
    /// reports `Stay` instead, with no latch.
    Changed { key: &'a str, live: bool },
    /// The Close row or `Action::Close`: hide the menu (the front end
    /// unpauses and keeps the `Menu` for the next opening).
    Closed,
}

/// The menu, kept for the app's lifetime: the rows offered, the selection,
/// whether a restart row changed. The front end shows and hides it
/// (`reopen` when shown again); `Closed` means hide.
pub struct Menu<'a> {
    rows: Vec<Item<'a>>,
    sel: usize,
    restart_pending: bool,
}

impl<'a> Menu<'a> {
    /// Keep one `Menu` over `rows` (usually the whole table; a front end
    /// passes fewer, plus its own rows, if it offers fewer) for the app's
    /// lifetime: hide it on `Closed`, call `reopen()` when shown again.
    pub fn new(rows: Vec<Item<'a>>) -> Menu<'a> {
        Menu {
            rows,
            sel: 0,
            restart_pending: false,
        }
    }

    /// Show again from the first row (the desktop reopens there); a
    /// changed restart footer persists: the menu lives for the app's
    /// lifetime, open and close only toggle whether it is shown.
    pub fn reopen(&mut self) {
        self.sel = 0;
    }

    /// Feed one input; on `Changed` the front end applies the item (pause,
    /// live-apply, preview frames) and on `Closed` it hides the menu.
    pub fn input(&mut self, settings: &dyn Settings, action: Action) -> Outcome<'a> {
        let total = self.rows.len() + 1;
        match action {
            Action::Up => {
                self.sel = (self.sel + total - 1) % total;
                Outcome::Stay
            }
            Action::Down => {
                self.sel = (self.sel + 1) % total;
                Outcome::Stay
            }
            Action::Close => Outcome::Closed,
            Action::Left | Action::Right | Action::Select if self.sel >= self.rows.len() => {
                // The Close row: only Select closes.
                if action == Action::Select {
                    Outcome::Closed
                } else {
                    Outcome::Stay
                }
            }
            Action::Left | Action::Right | Action::Select => {
                let item = self.rows[self.sel];
                // Rows come from plugins later: a row with nothing to offer
                // draws blank and never steps.
                if item.choices.is_empty() {
                    return Outcome::Stay;
                }
                let dir = if action == Action::Left { -1 } else { 1 };
                let current = settings.get(item.key).unwrap_or_default();
                let v = stepped(&item, &current, dir);
                settings.set(item.key, v);
                // A read-only store keeps nothing: report no change and
                // latch nothing.
                if settings.get(item.key).unwrap_or_default() != v {
                    return Outcome::Stay;
                }
                if !item.live {
                    self.restart_pending = true;
                }
                Outcome::Changed {
                    key: item.key,
                    live: item.live,
                }
            }
        }
    }

    /// What the front end draws: one row per offered setting, which is
    /// selected, whether the restart note shows. The front end appends its
    /// Close row after `rows` itself. The row texts borrow the menu's rows,
    /// so a `View` is drawn, never stored.
    pub fn view(&self, settings: &dyn Settings) -> View<'_> {
        View {
            rows: self
                .rows
                .iter()
                .map(|item| {
                    let current = settings.get(item.key).unwrap_or_default();
                    let (value, default) = if item.choices.is_empty() {
                        ("", false)
                    } else {
                        let choice = &item.choices[choice_of(item, &current)];
                        (choice.1, choice.0.is_empty())
                    };
                    Row {
                        label: item.label,
                        value,
                        live: item.live,
                        debug: item.debug,
                        env_set: env_set(item.key),
                        default,
                    }
                })
                .collect(),
            selected: self.sel,
            restart_pending: self.restart_pending,
        }
    }
}

/// One visible settings row: what the front end draws.
pub struct Row<'a> {
    /// The setting's label (the front end marks restart rows itself).
    pub label: &'a str,
    /// The current choice's text (blank for a row with no choices).
    pub value: &'a str,
    /// Whether a change applies at once (else at the next start).
    pub live: bool,
    /// Whether it is one of the debug group's (drawn apart, never saved).
    pub debug: bool,
    /// Whether the environment set it (drawn as `" (env)"`).
    pub env_set: bool,
    /// Whether the current value is the default (the `""` choice).
    pub default: bool,
}

/// What the front end draws: the rows, which is selected (past the end is
/// its Close row), whether the restart note shows.
pub struct View<'a> {
    pub rows: Vec<Row<'a>>,
    pub selected: usize,
    pub restart_pending: bool,
}

/// Whether the environment set `key`, the engine's env-first precedence
/// (`EnvFirst`): a set variable wins even when empty (then the default).
fn env_set(key: &str) -> bool {
    std::env::var(key).is_ok()
}

/// The index of a setting's current value among its choices (an unknown
/// value shows the default row).
fn choice_of(item: &Item<'_>, current: &str) -> usize {
    item.choices
        .iter()
        .position(|(c, _)| *c == current)
        .unwrap_or_else(|| {
            item.choices
                .iter()
                .position(|(c, _)| c.is_empty())
                .unwrap_or(0)
        })
}

/// Step a setting's value to the next (`+1`) or previous (`-1`) choice.
fn stepped<'a>(item: &Item<'a>, current: &str, dir: i32) -> &'a str {
    let n = item.choices.len() as i32;
    let i = (choice_of(item, current) as i32 + dir).rem_euclid(n) as usize;
    item.choices[i].0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct MemSettings {
        map: Mutex<HashMap<String, String>>,
    }

    impl MemSettings {
        fn with(pairs: &[(&str, &str)]) -> MemSettings {
            MemSettings {
                map: Mutex::new(
                    pairs
                        .iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                ),
            }
        }
    }

    impl Settings for MemSettings {
        fn get(&self, key: &str) -> Option<String> {
            self.map.lock().unwrap().get(key).cloned()
        }
        fn set(&self, key: &str, value: &str) {
            self.map
                .lock()
                .unwrap()
                .insert(key.to_string(), value.to_string());
        }
    }

    fn full_rows() -> Vec<Item<'static>> {
        ITEMS.to_vec()
    }

    fn fov_row() -> usize {
        ITEMS.iter().position(|i| i.key == "SSX3_FOV").unwrap()
    }

    fn open_full() -> (MemSettings, Menu<'static>) {
        let settings = MemSettings::with(&[
            ("SSX3_FOV", "1.2"),
            ("SSX3_MENU_ASPECT", "cover"),
            ("SSX3_TICK_HZ", "120"),
            ("SSX3_SUN", "flare"),
        ]);
        (settings, Menu::new(full_rows()))
    }

    #[test]
    fn match_display_is_a_choice_that_needs_a_restart() {
        let settings = MemSettings::with(&[]);
        let mut menu = Menu::new(full_rows());
        assert_eq!(menu.view(&settings).rows[0].value, "60 Hz");
        menu.input(&settings, Action::Left);
        assert_eq!(settings.get("SSX3_TICK_HZ").as_deref(), Some("display"));
        assert_eq!(menu.view(&settings).rows[0].value, "Match display (exp.)");
        assert!(menu.view(&settings).restart_pending);
        menu.input(&settings, Action::Right);
        assert!(menu.view(&settings).rows[0].default);
        menu.input(&settings, Action::Right);
        assert_eq!(menu.view(&settings).rows[0].value, "90 Hz (exp.)");
        assert_eq!(settings.get("SSX3_TICK_HZ").as_deref(), Some("90"));
    }

    #[test]
    fn match_display_uses_the_active_refresh_rate() {
        assert_eq!(display_rate(None), 60);
        for (hz, rate) in [
            (30.0, 60),
            (59.94, 60),
            (60.0, 60), // Even on a 240 Hz monitor running at 60 Hz.
            (75.0, 60),
            (88.9, 60),
            (89.0, 90),
            (90.0, 90),
            (100.0, 90),
            (110.0, 90),
            (117.9, 90),
            (118.0, 120),
            (119.88, 120),
            (120.0, 120),
            (141.9, 120),
            (142.0, 144),
            (143.86, 144),
            (144.0, 144),
            (165.0, 144),
            (236.9, 144),
            (237.0, 240),
            (239.76, 240),
            (240.0, 240),
            (360.0, 240),
        ] {
            assert_eq!(display_rate(Some(hz)), rate, "{hz} Hz");
        }
    }

    #[test]
    fn steps_wrap_around_the_choices() {
        // SSX3_CATCHUP is On,Off: Right turns it off, Right again wraps on.
        let (settings, mut menu) = open_full();
        menu.input(&settings, Action::Down);
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_CATCHUP"
        ));
        assert_eq!(settings.get("SSX3_CATCHUP").as_deref(), Some("0"));
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_CATCHUP"
        ));
        assert_eq!(settings.get("SSX3_CATCHUP").as_deref(), Some(""));
        // Left from the default wraps to the last choice.
        let (settings, mut menu) = open_full();
        menu.input(&settings, Action::Down);
        assert!(matches!(
            menu.input(&settings, Action::Left),
            Outcome::Changed { key, .. } if key == "SSX3_CATCHUP"
        ));
        assert_eq!(settings.get("SSX3_CATCHUP").as_deref(), Some("0"));
    }

    #[test]
    fn navigation_wraps_over_rows_and_close() {
        let (settings, mut menu) = open_full();
        let total = ITEMS.len() + 1;
        assert_eq!(menu.input(&settings, Action::Up), Outcome::Stay);
        // Up from the first row lands on Close; Select there closes.
        assert_eq!(menu.input(&settings, Action::Select), Outcome::Closed);
        let (settings, mut menu) = open_full();
        for _ in 0..total {
            assert_eq!(menu.input(&settings, Action::Down), Outcome::Stay);
        }
        // Down wraps all the way around to the first row: stepping
        // changes the first row, so it is not Close.
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { .. }
        ));
        // The Close row's Left/Right do nothing.
        let (settings, mut menu) = open_full();
        assert_eq!(menu.input(&settings, Action::Up), Outcome::Stay);
        assert_eq!(menu.input(&settings, Action::Left), Outcome::Stay);
        assert_eq!(menu.input(&settings, Action::Right), Outcome::Stay);
    }

    #[test]
    fn hidden_rows_are_unreachable_and_extra_rows_step() {
        // Only the passed rows (plus Close) exist: a table row left out
        // is unreachable, while an extra row over owned strings steps
        // through its choices.
        let key = "X-TEST".to_string();
        let label = "Extra".to_string();
        let values = ["".to_string(), "1".to_string()];
        let texts = ["Off".to_string(), "On".to_string()];
        let extra_choices = [(&*values[0], &*texts[0]), (&*values[1], &*texts[1])];
        let extra = Item {
            key: &key,
            label: &label,
            choices: &extra_choices,
            live: true,
            debug: false,
        };
        let settings = MemSettings::with(&[]);
        let mut menu = Menu::new(vec![ITEMS[0], extra]);
        let view = menu.view(&settings);
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[1].label, "Extra");
        menu.input(&settings, Action::Down);
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "X-TEST"
        ));
        assert_eq!(settings.get("X-TEST").as_deref(), Some("1"));
        // Down wraps over the two rows and Close back to the first.
        assert_eq!(menu.input(&settings, Action::Down), Outcome::Stay);
        assert_eq!(menu.input(&settings, Action::Down), Outcome::Stay);
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
        ));
    }

    // A row built at runtime from owned strings, as a plugin's rows from
    // its manifest will be: no leaking, and it steps like a built-in row.
    #[test]
    fn runtime_rows_build_without_leaking() {
        let key = "X-PLUGIN".to_string();
        let label = "Plugin row".to_string();
        let values = ["".to_string(), "1".to_string()];
        let texts = ["Off".to_string(), "On".to_string()];
        let owned = Item {
            key: &key,
            label: &label,
            choices: &[(&*values[0], &*texts[0]), (&*values[1], &*texts[1])],
            live: true,
            debug: false,
        };
        let settings = MemSettings::with(&[]);
        let mut menu = Menu::new(vec![owned]);
        let view = menu.view(&settings);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].label, "Plugin row");
        assert_eq!(view.rows[0].value, "Off");
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "X-PLUGIN"
        ));
        assert_eq!(menu.view(&settings).rows[0].value, "On");
    }

    #[test]
    fn unknown_values_fall_back_to_the_default_row() {
        // A stored value with no choice shows (and steps from) the default.
        let settings = MemSettings::with(&[("SSX3_FOV", "bogus")]);
        let mut menu = Menu::new(full_rows());
        let view = menu.view(&settings);
        assert_eq!(view.rows[fov_row()].value, "Standard");
        for _ in 0..fov_row() {
            menu.input(&settings, Action::Down);
        }
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_FOV"
        ));
        assert_eq!(settings.get("SSX3_FOV").as_deref(), Some("1.1"));
    }

    #[test]
    fn restart_latch_survives_reopen() {
        // The old latch: once a restart row changes, every later opening
        // shows the restart note; reopening starts at the first row.
        let (settings, mut menu) = open_full();
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
        ));
        assert!(menu.view(&settings).restart_pending);
        menu.input(&settings, Action::Down);
        menu.input(&settings, Action::Down);
        menu.reopen();
        assert!(menu.view(&settings).restart_pending);
        assert_eq!(menu.view(&settings).selected, 0);
        // Reopening resets the selection: stepping changes the first row.
        let (settings, mut menu) = open_full();
        menu.input(&settings, Action::Down);
        menu.reopen();
        assert!(matches!(
            menu.input(&settings, Action::Right),
            Outcome::Changed { key, .. } if key == "SSX3_TICK_HZ"
        ));
    }

    #[test]
    fn live_and_restart_changes_report() {
        let (settings, mut menu) = open_full();
        match menu.input(&settings, Action::Right) {
            Outcome::Changed { key, live } => {
                assert_eq!(key, "SSX3_TICK_HZ");
                assert!(!live);
            }
            _ => unreachable!(),
        }
        // A live row reports itself live; the latch only follows restart
        // rows (pinned by restart_latch_survives_reopen).
        let (settings, mut menu) = open_full();
        menu.input(&settings, Action::Down);
        match menu.input(&settings, Action::Right) {
            Outcome::Changed { live, .. } => assert!(live),
            _ => unreachable!(),
        }
    }

    #[test]
    fn every_item_has_a_default() {
        for i in ITEMS {
            assert!(i.choices.iter().any(|(v, _)| v.is_empty()), "{}", i.key);
        }
    }

    #[test]
    fn debug_group_matches_the_renderers_knobs() {
        // The debug rows are exactly the renderer's debug knobs that have
        // rows: a knob without a row would never apply live, and a debug
        // row whose key the renderer ignores would never take effect.
        // SSX3_SHADOW_DEBUG is the one knob with no row (log switches,
        // read once from the environment).
        let mut rows: Vec<&str> = ITEMS.iter().filter(|i| i.debug).map(|i| i.key).collect();
        let mut knobs: Vec<&str> = ssx3_gfx::DEBUG_KNOBS
            .iter()
            .copied()
            .filter(|k| *k != "SSX3_SHADOW_DEBUG")
            .collect();
        rows.sort_unstable();
        knobs.sort_unstable();
        assert_eq!(rows, knobs);
        // The debug items come last and all apply at once.
        let first = ITEMS.iter().position(|i| i.debug).unwrap();
        assert!(ITEMS[first..].iter().all(|i| i.debug));
        for i in &ITEMS[first..] {
            assert!(i.live, "{}", i.key);
        }
    }

    #[test]
    fn view_reports_rows_selection_and_env() {
        let key = "SSX3_TEST_MENU_ENV";
        let prior = std::env::var(key).ok();
        // SAFETY: test-only environment write, as before Rust 2024 made it `unsafe`.
        unsafe { std::env::set_var(key, "1") };
        let settings = MemSettings::with(&[(key, "1")]);
        let mut menu = Menu::new(vec![Item {
            key,
            label: "Env row",
            choices: &[("", "Off"), ("1", "On")],
            live: true,
            debug: false,
        }]);
        let view = menu.view(&settings);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].value, "On");
        assert!(view.rows[0].env_set);
        assert_eq!(view.selected, 0);
        assert!(!view.restart_pending);
        menu.input(&settings, Action::Down);
        assert_eq!(menu.view(&settings).selected, 1);
        match prior {
            // SAFETY: test-only environment write, as before Rust 2024 made it `unsafe`.
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
    }

    // A row with no choices (a plugin's stub before its values load)
    // draws blank and never steps, latches nothing and reports nothing.
    #[test]
    fn empty_rows_draw_blank_and_never_step() {
        let settings = MemSettings::with(&[]);
        let mut menu = Menu::new(vec![Item {
            key: "X-EMPTY",
            label: "Empty",
            choices: &[],
            live: false,
            debug: false,
        }]);
        let view = menu.view(&settings);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].value, "");
        assert!(!view.restart_pending);
        assert_eq!(menu.input(&settings, Action::Right), Outcome::Stay);
        assert_eq!(menu.input(&settings, Action::Left), Outcome::Stay);
        assert_eq!(menu.input(&settings, Action::Select), Outcome::Stay);
        assert!(!menu.view(&settings).restart_pending);
    }

    // A closure over the front end's own values is still a Settings (the
    // web front end's shape): the default set() quietly keeps it read-only,
    // so input over it reports Stay and latches nothing.
    #[test]
    fn closure_settings_still_compile() {
        let map = HashMap::from([("SSX3_FOV".to_string(), "1.1".to_string())]);
        let get = |key: &str| map.get(key).cloned();
        let settings: &dyn Settings = &get;
        let mut menu = Menu::new(full_rows());
        for _ in 0..fov_row() {
            menu.input(settings, Action::Down);
        }
        assert_eq!(menu.view(settings).rows[fov_row()].value, "+10%");
        assert_eq!(menu.input(settings, Action::Right), Outcome::Stay);
        assert!(!menu.view(settings).restart_pending);
        assert_eq!(menu.view(settings).rows[fov_row()].value, "+10%");
    }
}
