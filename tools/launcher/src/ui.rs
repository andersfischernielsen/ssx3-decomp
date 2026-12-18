//! What the launcher looks like: a three-peaked mountain under a dusk sky (dark) or a bright day
//! on the snow (light), glass panels and hot orange for the one thing to do next.

use std::f32::consts::PI;

use rune::{
    Color, Cursor, Cx, El, FileDialogOptions, Icon, LoopSpec, ScrollSpec, TextStyle, Tx, canvas,
    col, el, icon, oklch, oklcha, row, text,
};

use crate::app::{Event, Game, Phase, Rust, Tone};
use crate::art;
use crate::{State, dispatch};

/// The launcher's colours in one appearance: dusk when dark, a bright day on the snow when light.
pub struct Palette {
    pub dark: bool,
    pub page: Color,
    pub footer: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub accent: Color,
    pub orange: Color,
    pub amber: Color,
    pub ink: Color,
    pub good: Color,
    pub bad: Color,
    pub glass: Color,
    pub rim_top: Color,
    pub rim_bottom: Color,
    pub card_shadow: Color,
    /// Hairlines: dividers, the footer's top edge, quiet borders.
    pub line: Color,
    /// A neutral control's fill, and the overlay drawn while hovering one.
    pub control: Color,
    pub hover: Color,
    pub log: Color,
    pub log_text: Color,
    pub sky: [Color; 3],
    pub glow: [Color; 3],
    pub title: Color,
    pub title_glow: Color,
    pub subtitle: Color,
    pub pill: Color,
    pub pill_border: Color,
    pub pill_text: Color,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let orange = oklch(0.71, 0.19, 45.0);
        let amber = oklch(0.83, 0.16, 78.0);
        let ink = oklch(0.2, 0.05, 40.0);
        if dark {
            Self {
                dark,
                page: oklch(0.165, 0.035, 262.0),
                footer: oklch(0.13, 0.03, 262.0),
                text: oklch(0.97, 0.008, 240.0),
                muted: oklch(0.74, 0.03, 250.0),
                faint: oklch(0.56, 0.03, 255.0),
                accent: oklch(0.83, 0.11, 215.0),
                orange,
                amber,
                ink,
                good: oklch(0.82, 0.14, 165.0),
                bad: oklch(0.71, 0.17, 25.0),
                glass: oklcha(0.32, 0.05, 255.0, 0.34),
                rim_top: oklcha(1.0, 0.0, 0.0, 0.16),
                rim_bottom: oklcha(1.0, 0.0, 0.0, 0.04),
                card_shadow: oklcha(0.05, 0.02, 262.0, 0.45),
                line: oklcha(1.0, 0.0, 0.0, 0.07),
                control: oklcha(1.0, 0.0, 0.0, 0.05),
                hover: oklcha(1.0, 0.0, 0.0, 0.09),
                log: oklcha(0.09, 0.02, 262.0, 0.7),
                log_text: oklch(0.78, 0.03, 240.0),
                sky: [
                    oklch(0.21, 0.06, 268.0),
                    oklch(0.31, 0.08, 292.0),
                    oklch(0.42, 0.11, 330.0),
                ],
                glow: [
                    oklcha(0.8, 0.17, 58.0, 0.95),
                    oklcha(0.7, 0.17, 38.0, 0.4),
                    oklcha(0.6, 0.15, 30.0, 0.0),
                ],
                title: oklch(0.97, 0.008, 240.0),
                title_glow: Color { a: 0.55, ..orange },
                subtitle: oklch(0.83, 0.11, 215.0),
                pill: oklcha(0.13, 0.03, 262.0, 0.5),
                pill_border: oklcha(1.0, 0.0, 0.0, 0.12),
                pill_text: oklch(0.97, 0.008, 240.0),
            }
        } else {
            let navy = |a: f32| oklcha(0.25, 0.05, 258.0, a);
            Self {
                dark,
                page: oklch(0.968, 0.008, 238.0),
                footer: oklch(0.985, 0.004, 238.0),
                text: oklch(0.24, 0.05, 258.0),
                muted: oklch(0.47, 0.04, 255.0),
                faint: oklch(0.6, 0.03, 255.0),
                accent: oklch(0.55, 0.14, 238.0),
                orange,
                amber,
                ink,
                good: oklch(0.6, 0.14, 158.0),
                bad: oklch(0.56, 0.19, 27.0),
                glass: oklcha(1.0, 0.0, 0.0, 0.86),
                rim_top: oklcha(1.0, 0.0, 0.0, 1.0),
                rim_bottom: navy(0.1),
                card_shadow: navy(0.14),
                line: navy(0.09),
                control: navy(0.045),
                hover: navy(0.06),
                log: oklcha(1.0, 0.0, 0.0, 0.75),
                log_text: oklch(0.36, 0.04, 255.0),
                sky: [
                    oklch(0.6, 0.14, 245.0),
                    oklch(0.8, 0.08, 228.0),
                    oklch(0.93, 0.04, 85.0),
                ],
                glow: [
                    oklcha(0.99, 0.04, 90.0, 0.9),
                    oklcha(0.95, 0.07, 80.0, 0.35),
                    oklcha(0.95, 0.05, 80.0, 0.0),
                ],
                title: oklch(0.995, 0.003, 240.0),
                title_glow: oklcha(0.3, 0.1, 255.0, 0.45),
                subtitle: oklch(0.99, 0.01, 230.0),
                pill: oklcha(1.0, 0.0, 0.0, 0.6),
                pill_border: oklcha(1.0, 0.0, 0.0, 0.85),
                pill_text: oklch(0.24, 0.05, 258.0),
            }
        }
    }

    fn hairline(&self) -> Color {
        self.line
    }
}

const HEADER: f32 = 204.0;
/// The band the window's own controls sit in, over the header.
pub const TITLEBAR: f32 = 38.0;
const PAD: f32 = 24.0;

fn style(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

fn send(event: impl Fn() -> Event + 'static) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |s: &mut State, tx: &mut Tx| dispatch(s, tx, event())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Secondary,
    Ghost,
}

fn button(
    p: &Palette,
    key: &str,
    label: &str,
    glyph: &'static Icon,
    kind: Kind,
    on: Option<Action>,
) -> El {
    let enabled = on.is_some();
    // One height for every footer button.
    let h = 40.0;
    let (px, size) = match kind {
        Kind::Primary => (26.0, 14.0),
        Kind::Secondary => (18.0, 13.0),
        Kind::Ghost => (16.0, 13.0),
    };
    let ink = match (kind, enabled) {
        (_, false) => with_alpha(p.muted, 0.5),
        (Kind::Primary, true) => p.ink,
        (Kind::Secondary, true) => p.accent,
        (Kind::Ghost, true) => p.muted,
    };
    let label = if kind == Kind::Primary {
        text(label.to_uppercase()).font(style(size, 800.0).tracking(1.6))
    } else {
        text(label).font(style(size, 600.0))
    };
    let mut b = row()
        .key(key)
        .role("button")
        .label(label_of(key))
        .h(h)
        .px(px)
        .gap(9.0)
        .items_center()
        .justify_center()
        .radius(h / 2.0)
        .child(icon(glyph, if kind == Kind::Primary { 15.0 } else { 14.0 }).color(ink))
        .child(label.color(ink));
    b = match (kind, enabled) {
        (Kind::Primary, true) => b
            .linear_gradient(PI / 2.0, [(0.0, p.orange), (1.0, p.amber)])
            .border_gradient(1.0, oklcha(1.0, 0.0, 0.0, 0.45), oklcha(1.0, 0.0, 0.0, 0.0))
            .shadow(
                6.0,
                20.0,
                with_alpha(p.orange, if p.dark { 0.42 } else { 0.32 }),
            ),
        (Kind::Secondary, true) => b
            .fill(with_alpha(p.accent, 0.09))
            .border(1.0, with_alpha(p.accent, 0.55)),
        (Kind::Ghost, true) => b.fill(p.control).border(1.0, p.hairline()),
        (_, false) => b.fill(p.control).border(1.0, p.hairline()),
    };
    match on {
        Some(action) => b
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(p.hover)
            .press_scale(0.96)
            .on_press(move |s: &mut State, tx: &mut Tx| dispatch(s, tx, action.event())),
        None => b.disabled(true),
    }
}

fn label_of(key: &str) -> String {
    key.replace('-', " ")
}

/// What a footer button does: an event without a payload, sent again on every press.
#[derive(Clone, Copy)]
enum Action {
    Check,
    Build,
    Play,
}

impl Action {
    fn event(self) -> Event {
        match self {
            Action::Check => Event::Check,
            Action::Build => Event::Build,
            Action::Play => Event::Play,
        }
    }
}

fn spinner(color: Color) -> El {
    icon(&art::REFRESH, 14.0)
        .color(color)
        .looping(LoopSpec::rotation(0.9))
}

fn header(p: &Palette, s: &State) -> El {
    let l = &s.launcher;
    let title = col()
        .gap(2.0)
        .child(
            text("SSX 3")
                .font(style(46.0, 850.0).italic().tracking(-1.2))
                .color(p.title)
                .text_shadow(0.0, 2.0, 14.0, p.title_glow),
        )
        .child(
            text("LAUNCHER")
                .font(style(11.0, 700.0).tracking(5.0))
                .color(p.subtitle),
        );
    let (dot, label) = match (&l.latest, l.phase) {
        (_, Phase::Checking) => (None, "Checking for updates…".to_owned()),
        (Some(r), _) => match l.game_state() {
            Game::Current(_) => (Some(p.good), format!("{} · Up to date", r.tag)),
            Game::Outdated { .. } => (Some(p.orange), format!("{} available", r.tag)),
            _ => (Some(p.accent), format!("Latest {}", r.tag)),
        },
        (None, _) => (Some(p.faint), "Offline".to_owned()),
    };
    let lead = match dot {
        Some(c) => el()
            .size(8.0, 8.0)
            .radius(4.0)
            .fill(c)
            .shadow(0.0, 8.0, with_alpha(c, 0.8)),
        None => spinner(p.accent),
    };
    let pill = row()
        .key("version")
        .h(30.0)
        .px(13.0)
        .gap(8.0)
        .items_center()
        .radius(15.0)
        .fill(p.pill)
        .border(1.0, p.pill_border)
        .child(lead)
        .child(text(label).font(style(12.0, 600.0)).color(p.pill_text));
    el().h(HEADER)
        .w_full()
        .window_drag()
        .linear_gradient(PI, [(0.0, p.sky[0]), (0.55, p.sky[1]), (1.0, p.sky[2])])
        .child(el().absolute(0.0, 0.0).w_full().h_full().radial_gradient(
            [0.7, 0.7],
            [360.0, 130.0],
            [(0.0, p.glow[0]), (0.4, p.glow[1]), (1.0, p.glow[2])],
        ))
        .child(
            canvas(art::mountains(&art::Scenery::new(p.dark, p.page)))
                .absolute(0.0, 0.0)
                .w_full()
                .h_full(),
        )
        .child(
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .px(PAD)
                .pt(TITLEBAR + 2.0)
                .justify_between()
                .child(title)
                .child(pill),
        )
}

fn badge(p: &Palette, state: Tone, glyph: &'static Icon) -> El {
    let c = match state {
        Tone::Good => p.good,
        Tone::Bad => p.orange,
        Tone::Info => p.accent,
    };
    el().size(30.0, 30.0)
        .radius(15.0)
        .center()
        .fill(with_alpha(c, 0.14))
        .border(1.0, with_alpha(c, 0.5))
        .child(icon(glyph, 15.0).color(c))
}

fn step(p: &Palette, key: &str, lead: El, title: &str, detail: El, action: Option<El>) -> El {
    let mut r = row()
        .key(key)
        .h(62.0)
        .px(16.0)
        .gap(14.0)
        .items_center()
        .child(lead)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(3.0)
                .child(text(title).font(style(14.0, 650.0)).color(p.text))
                .child(detail),
        );
    if let Some(action) = action {
        r = r.child(action);
    }
    r
}

fn detail(p: &Palette, s: impl Into<String>) -> El {
    text(s.into())
        .font(style(12.0, 450.0))
        .color(p.muted)
        .truncate_middle()
        .w_full()
}

fn small(p: &Palette, key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    small_base(p, key, label, p.text)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(p.hover)
        .press_scale(0.96)
        .on_press(on)
}

/// A small button that cannot be pressed right now.
fn small_disabled(p: &Palette, key: &str, label: &str) -> El {
    small_base(p, key, label, with_alpha(p.muted, 0.5)).disabled(true)
}

fn small_base(p: &Palette, key: &str, label: &str, ink: Color) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(30.0)
        .px(13.0)
        .items_center()
        .radius(15.0)
        .fill(p.control)
        .border(1.0, with_alpha(p.line, 1.6))
        .child(text(label).font(style(12.0, 600.0)).color(ink))
}

/// The disc chooser, which a build or launcher update keeps closed.
fn disc_button(p: &Palette, busy: bool, label: &str) -> El {
    if busy {
        small_disabled(p, "choose-iso", label)
    } else {
        small(p, "choose-iso", label, choose_disc)
    }
}

fn divider(p: &Palette) -> El {
    el().h(1.0).mx(16.0).fill(p.line)
}

fn checklist(p: &Palette, s: &State) -> El {
    let l = &s.launcher;
    let checking = l.phase == Phase::Checking;
    let rust = match &l.rust {
        Rust::Unknown if checking => step(
            p,
            "rust",
            badge(p, Tone::Info, &art::WRENCH),
            "Rust toolchain",
            detail(p, "Looking for cargo and rustc…"),
            None,
        ),
        Rust::Unknown => step(
            p,
            "rust",
            badge(p, Tone::Info, &art::WRENCH),
            "Rust toolchain",
            detail(p, "Not checked yet"),
            None,
        ),
        Rust::Ready => step(
            p,
            "rust",
            badge(p, Tone::Good, &art::CHECK),
            "Rust toolchain",
            detail(p, "cargo and rustc are ready"),
            None,
        ),
        Rust::Missing(tools) => step(
            p,
            "rust",
            badge(p, Tone::Bad, &art::ALERT),
            "Rust toolchain",
            detail(
                p,
                format!(
                    "{} missing or not working. Install stable Rust, then check again.",
                    tools.join(" and ")
                ),
            ),
            Some(small(
                p,
                "get-rust",
                "Get Rust",
                |_: &mut State, tx: &mut Tx| {
                    let _ = tx.open_url("https://rustup.rs/");
                },
            )),
        ),
    };
    let disc = if l.has_disc() {
        step(
            p,
            "disc",
            badge(p, Tone::Good, &art::DISC),
            "Disc image",
            detail(p, l.iso.display().to_string()),
            Some(disc_button(p, l.busy(), "Change…")),
        )
    } else {
        step(
            p,
            "disc",
            badge(p, Tone::Bad, &art::DISC),
            "Disc image",
            detail(p, "Choose your own SSX 3 (USA) disc image"),
            Some(disc_button(p, l.busy(), "Choose ISO…")),
        )
    };
    let game = match l.game_state() {
        Game::Unknown => step(
            p,
            "game",
            badge(p, Tone::Info, &art::MOUNTAIN),
            "Game",
            detail(p, "Looking for a build…"),
            None,
        ),
        Game::NotBuilt { latest: Some(tag) } => step(
            p,
            "game",
            badge(p, Tone::Info, &art::MOUNTAIN),
            "Game",
            detail(p, format!("Not built yet. Update and build {tag} to play.")),
            None,
        ),
        Game::NotBuilt { latest: None } => step(
            p,
            "game",
            badge(p, Tone::Info, &art::MOUNTAIN),
            "Game",
            detail(p, "Not built yet"),
            None,
        ),
        Game::Current(tag) => step(
            p,
            "game",
            badge(p, Tone::Good, &art::MOUNTAIN),
            "Game",
            detail(p, format!("{tag} is built and ready to ride")),
            None,
        ),
        Game::Outdated { installed, latest } => step(
            p,
            "game",
            badge(p, Tone::Bad, &art::MOUNTAIN),
            "Game",
            detail(p, format!("{installed} is built. {latest} is out.")),
            None,
        ),
    };
    let game = if l.phase == Phase::Building {
        game.child(spinner(p.amber))
    } else {
        game
    };
    col()
        .key("checklist")
        .w_full()
        .radius(16.0)
        .fill(p.glass)
        .border_gradient(1.0, p.rim_top, p.rim_bottom)
        .shadow(10.0, 30.0, p.card_shadow)
        .child(rust)
        .child(divider(p))
        .child(disc)
        .child(divider(p))
        .child(game)
}

fn choose_disc(_: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Select your SSX 3 (USA) disc".into(),
        ..Default::default()
    }
    .filter("Disc image", &["iso"]);
    tx.open_file(options, |s: &mut State, result, tx| match result {
        Ok(Some(path)) => dispatch(s, tx, Event::DiscChosen(path)),
        Ok(None) => {}
        Err(err) => dispatch(
            s,
            tx,
            Event::Failed(format!("Cannot show the file dialog: {err}")),
        ),
    });
}

fn launcher_banner(p: &Palette, tag: &str) -> El {
    row()
        .key("launcher-update")
        .w_full()
        .h(52.0)
        .pl(16.0)
        .pr(10.0)
        .gap(12.0)
        .items_center()
        .radius(14.0)
        .linear_gradient(
            PI / 2.0,
            [
                (0.0, oklcha(0.71, 0.19, 45.0, 0.26)),
                (1.0, oklcha(0.83, 0.16, 78.0, 0.10)),
            ],
        )
        .border(1.0, oklcha(0.75, 0.17, 55.0, 0.5))
        .child(icon(&art::ROCKET, 15.0).color(if p.dark { p.amber } else { p.orange }))
        .child(
            text(format!("A new launcher, {tag}, is available."))
                .font(style(13.0, 600.0))
                .color(p.text)
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(small(
            p,
            "update-launcher",
            "Update launcher",
            send(|| Event::UpdateLauncher),
        ))
}

fn notice(p: &Palette, tone: Tone, body: &str) -> El {
    let (c, glyph) = match tone {
        Tone::Good => (p.good, &art::CHECK),
        Tone::Bad => (p.bad, &art::ALERT),
        Tone::Info => (p.accent, &art::ROCKET),
    };
    row()
        .key("notice")
        .w_full()
        .gap(10.0)
        .px(4.0)
        .child(icon(glyph, 14.0).color(c).mt(1.0))
        .child(
            text(body.to_owned())
                .font(style(12.5, 500.0))
                .color(if tone == Tone::Bad { c } else { p.muted })
                .wrap()
                .grow(1.0)
                .shrink(),
        )
}

fn progress(p: &Palette) -> El {
    el().key("progress")
        .w_full()
        .h(3.0)
        .radius(1.5)
        .fill(p.control)
        .clip_rounded(1.5)
        .child(
            el().absolute(0.0, 0.0)
                .w(160.0)
                .h(3.0)
                .linear_gradient(
                    PI / 2.0,
                    [
                        (0.0, with_alpha(p.accent, 0.0)),
                        (0.5, p.accent),
                        (1.0, p.orange),
                    ],
                )
                .looping(LoopSpec::slide(1.6, [-160.0, 0.0], [900.0, 0.0])),
        )
}

fn log_panel(p: &Palette, body: String) -> El {
    // The panel pads and clips; the column inside it scrolls, following the newest output.
    col()
        .key("log")
        .w_full()
        .grow(1.0)
        .min_h(84.0)
        .radius(12.0)
        .fill(p.log)
        .border(1.0, p.line)
        .clip_rounded(12.0)
        .child(
            col()
                .key("log-lines")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(12.0)
                .scroll(ScrollSpec { stick_bottom: true })
                .child(
                    text(body)
                        .font(style(11.5, 450.0).mono().lh(16.0))
                        .color(p.log_text)
                        .wrap()
                        .w_full()
                        .py(10.0),
                ),
        )
}

fn footnote(p: &Palette, s: &State) -> El {
    let home = &s.launcher.home;
    text(format!(
        "Your disc stays on this computer. Builds and logs live in {}.",
        home.display()
    ))
    .key("footnote")
    .font(style(11.5, 450.0))
    .color(p.faint)
    .wrap()
    .w_full()
    .px(4.0)
}

fn footer(p: &Palette, s: &State) -> El {
    let l = &s.launcher;
    let check = button(
        p,
        "check-for-updates",
        if l.phase == Phase::Checking {
            "Checking…"
        } else {
            "Check for updates"
        },
        &art::REFRESH,
        Kind::Ghost,
        (l.phase == Phase::Idle).then_some(Action::Check),
    );
    let build = button(
        p,
        "update-and-build",
        if l.phase == Phase::Building {
            "Building…"
        } else {
            "Update & build"
        },
        &art::BUILD,
        Kind::Secondary,
        l.can_build().then_some(Action::Build),
    );
    let play = button(
        p,
        "play",
        "Play",
        &art::PLAY,
        Kind::Primary,
        l.can_play().then_some(Action::Play),
    );
    row()
        .w_full()
        .px(PAD)
        .pt(14.0)
        .pb(20.0)
        .gap(10.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.line)
        .fill(p.footer)
        .child(check)
        .child(el().grow(1.0))
        .child(build)
        .child(play)
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = &Palette::new(cx.system_dark());
    let l = &s.launcher;
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(PAD)
        .pb(16.0)
        .gap(14.0)
        .mt(-18.0)
        .child(checklist(p, s));
    if let Some((tag, _)) = l.launcher_update().filter(|_| l.phase == Phase::Idle) {
        body = body.child(launcher_banner(p, tag));
    }
    if l.phase == Phase::Building || l.phase == Phase::UpdatingLauncher {
        body = body.child(progress(p));
    }
    if let Some(n) = &l.notice {
        body = body.child(notice(p, n.tone, &n.text));
    }
    match &l.log {
        Some(log) => body = body.child(log_panel(p, log.display())),
        None => body = body.child(el().grow(1.0)).child(footnote(p, s)),
    }
    col()
        .w_full()
        .h_full()
        .fill(p.page)
        .child(header(p, s))
        .child(body)
        .child(footer(p, s))
}
