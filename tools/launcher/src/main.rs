#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod art;
mod build_log;
mod icon;
mod install;
mod release;
mod self_update;
mod ui;

use std::path::PathBuf;

use rune::{App, AppHandle, AppSpec, CloseResponse, Titlebar, Tx};

use app::{Effect, Event, Launcher};

pub struct State {
    pub launcher: Launcher,
    handle: Option<AppHandle<State>>,
}

fn message(err: impl std::fmt::Display) -> String {
    format!("{err:#}")
}

impl State {
    /// Runs `work` on its own thread and sends what it returns back as an event.
    fn background(&self, work: impl FnOnce(&AppHandle<State>) -> Event + Send + 'static) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let event = work(&handle);
            handle.update(move |s, tx| dispatch(s, tx, event));
        });
    }
}

pub fn dispatch(s: &mut State, tx: &mut Tx, event: Event) {
    let effect = s.launcher.step(event);
    run(s, tx, effect);
}

fn run(s: &mut State, tx: &mut Tx, effect: Effect) {
    let home = s.launcher.home.clone();
    match effect {
        Effect::None => {}
        Effect::Survey => s.background(move |_| Event::Surveyed {
            missing: install::missing_tools(),
            game: install::installed(&home)
                .map(|game| game.filter(|i| i.bundle.exists()))
                .map_err(message),
        }),
        Effect::FetchLatest => s.background(|_| Event::Latest(release::latest().map_err(message))),
        Effect::SaveDisc(path) => {
            let saved = path
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("The disc path is not UTF-8"))
                .and_then(|p| install::save(&home, "disc-path", p))
                .map(|()| path)
                .map_err(message);
            dispatch(s, tx, Event::DiscSaved(saved));
        }
        Effect::Build { tag } => {
            let iso = s.launcher.iso.clone();
            s.background(move |handle| {
                let built = install::update(&home, &iso, &tag, |bytes| {
                    let bytes = bytes.to_vec();
                    handle.update(move |s, tx| dispatch(s, tx, Event::Log(bytes)));
                });
                Event::Built(
                    built
                        .and_then(|()| install::installed(&home))
                        .map_err(message),
                )
            });
        }
        Effect::InstallLauncher(asset) => s.background(move |_| {
            Event::LauncherUpdated(self_update::install(&asset).map_err(message))
        }),
        Effect::Relaunch(path) => match self_update::relaunch(&path) {
            Ok(()) => tx.quit(),
            Err(err) => dispatch(s, tx, Event::RelaunchFailed(message(err))),
        },
        Effect::Play => {
            if let Err(err) = install::play(&home) {
                dispatch(s, tx, Event::Failed(message(err)));
            }
        }
        Effect::Close => tx.quit(),
    }
}

fn on_close_request(s: &mut State, _: &mut Tx) -> CloseResponse {
    match s.launcher.step(Event::CloseRequested) {
        Effect::Close => CloseResponse::Close,
        _ => CloseResponse::Defer,
    }
}

fn launcher(home: Option<PathBuf>) -> Launcher {
    let current = self_update::current();
    let Some(home) = home else {
        let mut l = Launcher::new(PathBuf::new(), PathBuf::new(), current);
        l.step(Event::Failed(
            "Cannot locate your user data directory.".into(),
        ));
        return l;
    };
    let mut iso = PathBuf::new();
    let mut failure = None;
    match install::disc(&home) {
        Ok(path) => iso = path,
        Err(err) => failure = Some(message(err)),
    }
    let mut l = Launcher::new(home, iso, current);
    if let Some(err) = failure {
        l.step(Event::Failed(err));
    }
    l
}

/// Named states for headless snapshots (`--snap out.png --scene ready` in debug builds).
mod scenes {
    use super::*;
    use crate::app::{Phase, Rust};
    use crate::install::Install;
    use crate::release::{Asset, Release, Version};

    fn release(tag: &str, launcher: bool) -> Release {
        Release {
            tag: tag.into(),
            version: Version::parse(tag).unwrap(),
            launcher: launcher.then(|| Asset {
                url: String::new(),
                sha256: [0; 32],
            }),
        }
    }

    fn disc(s: &mut State) {
        let dir = std::env::temp_dir().join("ssx3-launcher-scene");
        let iso = dir.join("SSX 3 (USA).iso");
        let _ = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&iso, b""));
        s.launcher.iso = iso;
    }

    fn game(tag: &str) -> Option<Install> {
        Some(Install {
            slot: false,
            revision: tag.into(),
            bundle: PathBuf::from("SSX3.app"),
        })
    }

    pub fn ready(s: &mut State) {
        disc(s);
        s.launcher.rust = Rust::Ready;
        s.launcher.latest = Some(release("v0.1.165", false));
        s.launcher.game = game("v0.1.165");
    }

    pub fn update(s: &mut State) {
        ready(s);
        s.launcher.latest = Some(release("v0.1.166", true));
        s.launcher.current = Version::parse("v0.1.165");
        s.launcher.game = game("v0.1.165");
    }

    pub fn first_run(s: &mut State) {
        s.launcher.rust = Rust::Missing(vec!["cargo", "rustc"]);
        s.launcher.latest = Some(release("v0.1.165", false));
        s.launcher.iso = PathBuf::from("/nowhere/SSX 3 (USA).iso");
    }

    pub fn checking(s: &mut State) {
        s.launcher.phase = Phase::Checking;
    }

    pub fn building(s: &mut State) {
        update(s);
        s.launcher.current = None;
        s.launcher.step(Event::Build);
        s.launcher.step(Event::Log(
            b"Building source release v0.1.166\n+ cargo bundle --iso SSX3.iso --out 1\n   \
              Compiling ssx3-core v0.1.0\n   Compiling ssx3-ee v0.1.0\n   Compiling ssx3-game v0.1.0\n"
                .to_vec(),
        ));
    }

    pub fn failed(s: &mut State) {
        ready(s);
        s.launcher.step(Event::Failed(
            "Update check failed: https://api.github.com/repos/…/releases/latest: Connection refused"
                .into(),
        ));
    }
}

fn main() {
    let smoke = std::env::args_os().nth(1).as_deref() == Some("--smoke-test".as_ref());
    self_update::clean_up();
    icon::install_desktop_entry();
    let spec = AppSpec::<State> {
        scenes: &[
            ("ready", scenes::ready),
            ("update", scenes::update),
            ("first-run", scenes::first_run),
            ("checking", scenes::checking),
            ("building", scenes::building),
            ("failed", scenes::failed),
        ],
        min_size: Some((560.0, 560.0)),
        ..AppSpec::new(
            "SSX 3 Launcher",
            (680.0, 600.0),
            || unreachable!(),
            ui::view,
        )
    };
    let app = App::new(spec)
        .titlebar(Titlebar::new(ui::TITLEBAR))
        .app_id(icon::APP_ID)
        .on_window(icon::on_window)
        .on_close_request(on_close_request);
    let handle = app.handle();
    let ready = handle.clone();
    app.init(move || State {
        launcher: launcher(dirs::data_local_dir().map(|d| d.join("ssx3-launcher"))),
        handle: Some(handle),
    })
    .on_ready(move |_| {
        if smoke {
            ready.quit();
        } else {
            ready.update(|s, tx| {
                if !s.launcher.home.as_os_str().is_empty() {
                    dispatch(s, tx, Event::Check);
                }
            });
        }
    })
    .run();
}
