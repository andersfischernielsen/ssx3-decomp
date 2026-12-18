//! What the launcher looks like: a dusk sky over a three-peaked mountain, icy glass panels and
//! hot orange for the one thing to do next.

use std::f32::consts::PI;

use rune::{
    Color, Cursor, Cx, El, FileDialogOptions, Icon, LoopSpec, ScrollSpec, TextStyle, Tx, canvas,
    col, el, icon, oklch, oklcha, row, text,
};

use crate::app::{Event, Game, Phase, Rust, Tone};
use crate::art;
use crate::{State, dispatch};

mod pal {
    use rune::{Color, oklch, oklcha};

    pub fn night() -> Color {
        oklch(0.165, 0.035, 262.0)
    }
    pub fn deep() -> Color {
        oklch(0.13, 0.03, 262.0)
    }
    pub fn snow() -> Color {
        oklch(0.97, 0.008, 240.0)
    }
    pub fn mist() -> Color {
        oklch(0.74, 0.03, 250.0)
    }
    pub fn faint() -> Color {
        oklch(0.56, 0.03, 255.0)
    }
    pub fn ice() -> Color {
        oklch(0.83, 0.11, 215.0)
    }
    pub fn orange() -> Color {
        oklch(0.71, 0.19, 45.0)
    }
    pub fn amber() -> Color {
        oklch(0.83, 0.16, 78.0)
    }
    pub fn good() -> Color {
        oklch(0.82, 0.14, 165.0)
    }
    pub fn bad() -> Color {
        oklch(0.71, 0.17, 25.0)
    }
    pub fn glass() -> Color {
        oklcha(0.32, 0.05, 255.0, 0.34)
    }
    pub fn rim_top() -> Color {
        oklcha(1.0, 0.0, 0.0, 0.16)
    }
    pub fn rim_bottom() -> Color {
        oklcha(1.0, 0.0, 0.0, 0.04)
    }
    pub fn ink() -> Color {
        oklch(0.2, 0.05, 40.0)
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

fn button(key: &str, label: &str, glyph: &'static Icon, kind: Kind, on: Option<Action>) -> El {
    let enabled = on.is_some();
    // One height for every footer button.
    let h = 40.0;
    let (px, size) = match kind {
        Kind::Primary => (26.0, 14.0),
        Kind::Secondary => (18.0, 13.0),
        Kind::Ghost => (16.0, 13.0),
    };
    let ink = match (kind, enabled) {
        (_, false) => with_alpha(pal::mist(), 0.45),
        (Kind::Primary, true) => pal::ink(),
        (Kind::Secondary, true) => pal::ice(),
        (Kind::Ghost, true) => pal::mist(),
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
            .linear_gradient(PI / 2.0, [(0.0, pal::orange()), (1.0, pal::amber())])
            .border_gradient(1.0, oklcha(1.0, 0.0, 0.0, 0.45), oklcha(1.0, 0.0, 0.0, 0.0))
            .shadow(6.0, 20.0, with_alpha(pal::orange(), 0.42)),
        (Kind::Secondary, true) => b
            .fill(oklcha(0.83, 0.11, 215.0, 0.10))
            .border(1.0, oklcha(0.83, 0.11, 215.0, 0.55)),
        (Kind::Ghost, true) => b
            .fill(oklcha(1.0, 0.0, 0.0, 0.04))
            .border(1.0, pal::rim_bottom()),
        (_, false) => b
            .fill(oklcha(1.0, 0.0, 0.0, 0.035))
            .border(1.0, pal::rim_bottom()),
    };
    match on {
        Some(action) => b
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(oklcha(1.0, 0.0, 0.0, 0.10))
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

fn header(s: &State) -> El {
    let l = &s.launcher;
    let title = col()
        .gap(2.0)
        .child(
            text("SSX 3")
                .font(style(46.0, 850.0).italic().tracking(-1.2))
                .color(pal::snow())
                .text_shadow(0.0, 2.0, 14.0, with_alpha(pal::orange(), 0.55)),
        )
        .child(
            text("LAUNCHER")
                .font(style(11.0, 700.0).tracking(5.0))
                .color(pal::ice()),
        );
    let (dot, label) = match (&l.latest, l.phase) {
        (_, Phase::Checking) => (None, "Checking for updates…".to_owned()),
        (Some(r), _) => match l.game_state() {
            Game::Current(_) => (Some(pal::good()), format!("{} · Up to date", r.tag)),
            Game::Outdated { .. } => (Some(pal::orange()), format!("{} available", r.tag)),
            _ => (Some(pal::ice()), format!("Latest {}", r.tag)),
        },
        (None, _) => (Some(pal::faint()), "Offline".to_owned()),
    };
    let lead = match dot {
        Some(c) => el()
            .size(8.0, 8.0)
            .radius(4.0)
            .fill(c)
            .shadow(0.0, 8.0, with_alpha(c, 0.8)),
        None => spinner(pal::ice()),
    };
    let pill = row()
        .key("version")
        .h(30.0)
        .px(13.0)
        .gap(8.0)
        .items_center()
        .radius(15.0)
        .fill(oklcha(0.13, 0.03, 262.0, 0.5))
        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.12))
        .child(lead)
        .child(text(label).font(style(12.0, 600.0)).color(pal::snow()));
    el().h(HEADER)
        .w_full()
        .window_drag()
        .linear_gradient(
            PI,
            [
                (0.0, oklch(0.21, 0.06, 268.0)),
                (0.55, oklch(0.31, 0.08, 292.0)),
                (1.0, oklch(0.42, 0.11, 330.0)),
            ],
        )
        .child(el().absolute(0.0, 0.0).w_full().h_full().radial_gradient(
            [0.7, 0.7],
            [360.0, 130.0],
            [
                (0.0, oklcha(0.8, 0.17, 58.0, 0.95)),
                (0.4, oklcha(0.7, 0.17, 38.0, 0.4)),
                (1.0, oklcha(0.6, 0.15, 30.0, 0.0)),
            ],
        ))
        .child(
            canvas(art::mountains(pal::night()))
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

fn badge(state: Tone, glyph: &'static Icon) -> El {
    let c = match state {
        Tone::Good => pal::good(),
        Tone::Bad => pal::orange(),
        Tone::Info => pal::ice(),
    };
    el().size(30.0, 30.0)
        .radius(15.0)
        .center()
        .fill(with_alpha(c, 0.14))
        .border(1.0, with_alpha(c, 0.5))
        .child(icon(glyph, 15.0).color(c))
}

fn step(key: &str, lead: El, title: &str, detail: El, action: Option<El>) -> El {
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
                .child(text(title).font(style(14.0, 650.0)).color(pal::snow()))
                .child(detail),
        );
    if let Some(action) = action {
        r = r.child(action);
    }
    r
}

fn detail(s: impl Into<String>) -> El {
    text(s.into())
        .font(style(12.0, 450.0))
        .color(pal::mist())
        .truncate_middle()
        .w_full()
}

fn small(key: &str, label: &str, on: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(30.0)
        .px(13.0)
        .items_center()
        .radius(15.0)
        .fill(oklcha(1.0, 0.0, 0.0, 0.06))
        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.12))
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(oklcha(1.0, 0.0, 0.0, 0.08))
        .press_scale(0.96)
        .on_press(on)
        .child(text(label).font(style(12.0, 600.0)).color(pal::snow()))
}

fn divider() -> El {
    el().h(1.0).mx(16.0).fill(oklcha(1.0, 0.0, 0.0, 0.07))
}

fn checklist(s: &State) -> El {
    let l = &s.launcher;
    let checking = l.phase == Phase::Checking;
    let rust = match &l.rust {
        Rust::Unknown if checking => step(
            "rust",
            badge(Tone::Info, &art::WRENCH),
            "Rust toolchain",
            detail("Looking for cargo and rustc…"),
            None,
        ),
        Rust::Unknown => step(
            "rust",
            badge(Tone::Info, &art::WRENCH),
            "Rust toolchain",
            detail("Not checked yet"),
            None,
        ),
        Rust::Ready => step(
            "rust",
            badge(Tone::Good, &art::CHECK),
            "Rust toolchain",
            detail("cargo and rustc are ready"),
            None,
        ),
        Rust::Missing(tools) => step(
            "rust",
            badge(Tone::Bad, &art::ALERT),
            "Rust toolchain",
            detail(format!(
                "{} missing or not working. Install stable Rust, then check again.",
                tools.join(" and ")
            )),
            Some(small(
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
            "disc",
            badge(Tone::Good, &art::DISC),
            "Disc image",
            detail(l.iso.display().to_string()),
            Some(small("choose-iso", "Change…", choose_disc)),
        )
    } else {
        step(
            "disc",
            badge(Tone::Bad, &art::DISC),
            "Disc image",
            detail("Choose your own SSX 3 (USA) disc image"),
            Some(small("choose-iso", "Choose ISO…", choose_disc)),
        )
    };
    let game = match l.game_state() {
        Game::Unknown => step(
            "game",
            badge(Tone::Info, &art::MOUNTAIN),
            "Game",
            detail("Looking for a build…"),
            None,
        ),
        Game::NotBuilt { latest: Some(tag) } => step(
            "game",
            badge(Tone::Info, &art::MOUNTAIN),
            "Game",
            detail(format!("Not built yet. Update and build {tag} to play.")),
            None,
        ),
        Game::NotBuilt { latest: None } => step(
            "game",
            badge(Tone::Info, &art::MOUNTAIN),
            "Game",
            detail("Not built yet"),
            None,
        ),
        Game::Current(tag) => step(
            "game",
            badge(Tone::Good, &art::MOUNTAIN),
            "Game",
            detail(format!("{tag} is built and ready to ride")),
            None,
        ),
        Game::Outdated { installed, latest } => step(
            "game",
            badge(Tone::Bad, &art::MOUNTAIN),
            "Game",
            detail(format!("{installed} is built; {latest} is out")),
            None,
        ),
    };
    let game = if l.phase == Phase::Building {
        game.child(spinner(pal::amber()))
    } else {
        game
    };
    col()
        .key("checklist")
        .w_full()
        .radius(16.0)
        .fill(pal::glass())
        .border_gradient(1.0, pal::rim_top(), pal::rim_bottom())
        .shadow(10.0, 30.0, oklcha(0.05, 0.02, 262.0, 0.45))
        .child(rust)
        .child(divider())
        .child(disc)
        .child(divider())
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

fn launcher_banner(tag: &str) -> El {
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
        .child(icon(&art::ROCKET, 15.0).color(pal::amber()))
        .child(
            text(format!("A new launcher, {tag}, is available."))
                .font(style(13.0, 600.0))
                .color(pal::snow())
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(small(
            "update-launcher",
            "Update launcher",
            send(|| Event::UpdateLauncher),
        ))
}

fn notice(tone: Tone, body: &str) -> El {
    let (c, glyph) = match tone {
        Tone::Good => (pal::good(), &art::CHECK),
        Tone::Bad => (pal::bad(), &art::ALERT),
        Tone::Info => (pal::ice(), &art::ROCKET),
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
                .color(if tone == Tone::Bad { c } else { pal::mist() })
                .wrap()
                .grow(1.0)
                .shrink(),
        )
}

fn progress() -> El {
    el().key("progress")
        .w_full()
        .h(3.0)
        .radius(1.5)
        .fill(oklcha(1.0, 0.0, 0.0, 0.06))
        .clip_rounded(1.5)
        .child(
            el().absolute(0.0, 0.0)
                .w(160.0)
                .h(3.0)
                .linear_gradient(
                    PI / 2.0,
                    [
                        (0.0, oklcha(0.83, 0.11, 215.0, 0.0)),
                        (0.5, pal::ice()),
                        (1.0, pal::orange()),
                    ],
                )
                .looping(LoopSpec::slide(1.6, [-160.0, 0.0], [900.0, 0.0])),
        )
}

fn log_panel(body: String) -> El {
    col()
        .key("log")
        .w_full()
        .grow(1.0)
        .min_h(84.0)
        .radius(12.0)
        .fill(oklcha(0.09, 0.02, 262.0, 0.7))
        .border(1.0, oklcha(1.0, 0.0, 0.0, 0.07))
        .padding(12.0)
        .clip_rounded(12.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .child(
            text(body)
                .font(style(11.5, 450.0).mono().lh(16.0))
                .color(oklch(0.78, 0.03, 240.0))
                .wrap()
                .w_full(),
        )
}

fn footnote(s: &State) -> El {
    let home = &s.launcher.home;
    text(format!(
        "Your disc stays on this computer. Builds and logs live in {}.",
        home.display()
    ))
    .key("footnote")
    .font(style(11.5, 450.0))
    .color(pal::faint())
    .wrap()
    .w_full()
    .px(4.0)
}

fn footer(s: &State) -> El {
    let l = &s.launcher;
    let check = button(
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
        .border_sides([1.0, 0.0, 0.0, 0.0], oklcha(1.0, 0.0, 0.0, 0.06))
        .fill(pal::deep())
        .child(check)
        .child(el().grow(1.0))
        .child(build)
        .child(play)
}

pub fn view(s: &State, _: &mut Cx<State>) -> El {
    let l = &s.launcher;
    let mut body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(PAD)
        .pb(16.0)
        .gap(14.0)
        .mt(-18.0)
        .child(checklist(s));
    if let Some((tag, _)) = l.launcher_update().filter(|_| l.phase == Phase::Idle) {
        body = body.child(launcher_banner(tag));
    }
    if l.phase == Phase::Building || l.phase == Phase::UpdatingLauncher {
        body = body.child(progress());
    }
    if let Some(n) = &l.notice {
        body = body.child(notice(n.tone, &n.text));
    }
    match &l.log {
        Some(log) => body = body.child(log_panel(log.display())),
        None => body = body.child(el().grow(1.0)).child(footnote(s)),
    }
    col()
        .w_full()
        .h_full()
        .fill(pal::night())
        .child(header(s))
        .child(body)
        .child(footer(s))
}
