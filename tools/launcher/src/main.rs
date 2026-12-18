#![cfg_attr(windows, windows_subsystem = "windows")]

mod build_log;
mod install;
mod release;
mod self_update;

use iced::widget::{button, column, row, scrollable, text};
use iced::{window, Element, Fill, Subscription, Task};
use std::path::PathBuf;

#[derive(Debug, Clone)]
enum Message {
    Check,
    Tools(Vec<&'static str>),
    GetRust,
    Latest(Result<release::Release, String>),
    UpdateLauncher,
    LauncherUpdated(Result<PathBuf, String>),
    Choose,
    Build,
    Log(Vec<u8>),
    Built(Result<(), String>),
    Play,
    Close,
}

#[derive(PartialEq)]
enum Phase {
    Idle,
    Checking,
    Building,
    UpdatingLauncher,
}

struct Launcher {
    home: PathBuf,
    iso: PathBuf,
    phase: Phase,
    tools: String,
    ready: bool,
    needs_rust: bool,
    latest: Option<release::Release>,
    current: Option<release::Version>,
    status: String,
    log: Option<build_log::BuildLog>,
    game: Option<install::Install>,
    smoke: bool,
}

impl Launcher {
    fn new(home: PathBuf, smoke: bool) -> (Self, Task<Message>) {
        let mut state = Self {
            home,
            iso: PathBuf::new(),
            phase: Phase::Idle,
            tools: "Checking Rust…".into(),
            ready: false,
            needs_rust: false,
            latest: None,
            current: self_update::current(),
            status: String::new(),
            log: None,
            game: None,
            smoke,
        };
        if smoke {
            let mut log = build_log::BuildLog::default();
            log.append(b"Build started\nCompiling\nBundling\nBuild complete");
            state.log = Some(log);
            state.latest = Some(release::Release {
                tag: "v0.1.0".into(),
                version: release::Version::parse("v0.1.0").unwrap(),
                launcher: None,
            });
            return (state, Task::none());
        }
        match install::disc(&state.home) {
            Ok(path) => state.iso = path,
            Err(err) => state.status = format!("{err:#}"),
        }
        let task = if state.status.is_empty() {
            state.update(Message::Check)
        } else {
            Task::none()
        };
        (state, task)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Check => {
                if self.phase != Phase::Idle {
                    return Task::none();
                }
                match install::installed(&self.home) {
                    Ok(game) => self.game = game.filter(|i| i.bundle.exists()),
                    Err(err) => {
                        self.status = format!("{err:#}");
                        return Task::none();
                    }
                }
                self.phase = Phase::Checking;
                self.latest = None;
                self.status = "Checking for updates…".into();
                return Task::perform(async { install::missing_tools() }, Message::Tools);
            }
            Message::Tools(missing) => {
                self.ready = missing.is_empty();
                self.needs_rust = !self.ready;
                self.tools = if self.ready {
                    "Rust ready.".into()
                } else {
                    format!(
                        "Missing or not working: {}. Install stable Rust, then check again.",
                        missing.join(", ")
                    )
                };
                return Task::perform(
                    async { release::latest().map_err(|e| format!("{e:#}")) },
                    Message::Latest,
                );
            }
            Message::GetRust => {
                if let Err(e) = webbrowser::open("https://rustup.rs/") {
                    self.status = format!("Open https://rustup.rs/ in your browser: {e}");
                }
            }
            Message::Latest(result) => {
                self.phase = Phase::Idle;
                self.status = match result {
                    Ok(release) => {
                        self.latest = Some(release);
                        String::new()
                    }
                    Err(err) => format!("Update check failed: {err}"),
                };
            }
            Message::Choose => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Select your SSX 3 (USA) disc")
                    .add_filter("Disc image", &["iso"])
                    .pick_file()
                {
                    let result = path
                        .to_str()
                        .ok_or_else(|| anyhow::anyhow!("ISO path is not UTF-8"))
                        .and_then(|s| install::save(&self.home, "disc-path", s));
                    match result {
                        Ok(()) => self.iso = path,
                        Err(err) => self.status = format!("Cannot save disc path: {err:#}"),
                    }
                }
            }
            Message::Build => {
                if self.phase != Phase::Idle || !self.ready || !self.iso.is_file() {
                    return Task::none();
                }
                let Some(tag) = self.latest.as_ref().map(|r| r.tag.clone()) else {
                    return Task::none();
                };
                self.phase = Phase::Building;
                self.log = Some(build_log::BuildLog::default());
                self.status = format!(
                    "Downloading and building {tag}…\nLog: {}",
                    self.home.join("build.log").display()
                );
                let (home, iso) = (self.home.clone(), self.iso.clone());
                let (mut sender, messages) = iced::futures::channel::mpsc::channel(16);
                std::thread::spawn(move || {
                    use iced::futures::{executor::block_on, SinkExt};
                    let result = install::update(&home, &iso, &tag, |bytes| {
                        let _ = block_on(sender.send(Message::Log(bytes.to_vec())));
                    });
                    let _ =
                        block_on(sender.send(Message::Built(result.map_err(|e| format!("{e:#}")))));
                });
                return Task::stream(messages);
            }
            Message::Log(bytes) => {
                if let Some(log) = &mut self.log {
                    log.append(&bytes);
                }
            }
            Message::Built(result) => {
                self.phase = Phase::Idle;
                self.status = match result
                    .and_then(|_| install::installed(&self.home).map_err(|e| format!("{e:#}")))
                {
                    Ok(game) => {
                        self.game = game;
                        "Build complete. Ready to play.".into()
                    }
                    Err(err) => format!(
                        "Build failed: {err}\nLog: {}",
                        self.home.join("build.log").display()
                    ),
                };
            }
            Message::UpdateLauncher => {
                let Some((tag, asset)) = self.launcher_update() else {
                    return Task::none();
                };
                if self.phase != Phase::Idle {
                    return Task::none();
                }
                let asset = asset.clone();
                self.status = format!("Updating the launcher to {tag}…");
                self.phase = Phase::UpdatingLauncher;
                return Task::perform(
                    async move { self_update::install(&asset).map_err(|e| format!("{e:#}")) },
                    Message::LauncherUpdated,
                );
            }
            Message::LauncherUpdated(result) => {
                self.phase = Phase::Idle;
                match result {
                    Ok(path) => match self_update::relaunch(&path) {
                        Ok(()) => return iced::exit(),
                        Err(err) => {
                            self.current = self.latest.as_ref().map(|r| r.version);
                            self.status = format!(
                                "Launcher updated. Restart it to use the new version.
{err:#}"
                            );
                        }
                    },
                    Err(err) => self.status = format!("Launcher update failed: {err}"),
                }
            }
            Message::Play => {
                if let Err(err) = install::play(&self.home) {
                    self.status = format!("{err:#}");
                }
            }
            Message::Close => match self.phase {
                Phase::Building => {
                    self.status = format!(
                        "Please wait for the build to finish.\nLog: {}",
                        self.home.join("build.log").display()
                    );
                }
                Phase::UpdatingLauncher => {
                    self.status = "Please wait for the launcher update to finish.".into();
                }
                _ => return iced::exit(),
            },
        }
        Task::none()
    }

    /// The latest release's launcher, when it is newer than this one.
    fn launcher_update(&self) -> Option<(&str, &release::Asset)> {
        let latest = self.latest.as_ref()?;
        let asset = latest.launcher.as_ref()?;
        (latest.version > self.current?).then_some((latest.tag.as_str(), asset))
    }

    fn version_label(&self) -> Option<String> {
        let tag = &self.latest.as_ref()?.tag;
        let label = if self.game.as_ref().is_some_and(|i| &i.revision == tag) {
            "Up to date"
        } else {
            "New version available"
        };
        Some(format!("{label}: {tag}"))
    }

    fn view(&self) -> Element<'_, Message> {
        let idle = self.phase == Phase::Idle;
        let building = matches!(self.phase, Phase::Building | Phase::UpdatingLauncher);
        let disc = if self.iso.is_file() {
            format!("Disc: {}", self.iso.display())
        } else {
            "Choose your SSX 3 (USA) disc image.".into()
        };
        let mut tools = column![text(&self.tools)];
        if self.needs_rust {
            tools = tools.push(button("Get Rust (rustup.rs)").on_press(Message::GetRust));
        }
        let mut content = column![
            text("SSX 3 Launcher").size(28),
            tools,
            text(disc),
            row![
                button("Choose ISO…").on_press_maybe((!building).then_some(Message::Choose)),
                button("Check for updates").on_press_maybe(idle.then_some(Message::Check))
            ]
            .spacing(8),
        ];
        if let Some((tag, _)) = self.launcher_update().filter(|_| idle) {
            content = content.push(
                row![
                    text(format!("Launcher {tag} is available.")),
                    button("Update launcher").on_press(Message::UpdateLauncher)
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        if !self.status.is_empty() {
            content = content.push(text(&self.status));
        }
        if let Some(log) = &self.log {
            content = content.push(log.view());
        }
        let mut update = column![].width(Fill).spacing(4);
        if idle {
            if let Some(label) = self.version_label() {
                update = update.push(text(label).size(14).width(Fill).center());
            }
        }
        let actions = row![
            update.push(
                button(text("Update and build").width(Fill).center())
                    .width(Fill)
                    .on_press_maybe(
                        (idle && self.ready && self.latest.is_some() && self.iso.is_file())
                            .then_some(Message::Build)
                    )
            ),
            button(text("Play").width(Fill).center())
                .width(Fill)
                .on_press_maybe((!building && self.game.is_some()).then_some(Message::Play))
        ]
        .spacing(8)
        .align_y(iced::Alignment::End);
        column![scrollable(content.spacing(12)).height(Fill), actions]
            .width(Fill)
            .height(Fill)
            .spacing(12)
            .padding(20)
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.smoke {
            window::open_events().map(|_| Message::Close)
        } else {
            window::close_requests().map(|_| Message::Close)
        }
    }
}

fn main() -> iced::Result {
    let Some(home) = dirs::data_local_dir() else {
        rfd::MessageDialog::new()
            .set_title("SSX 3 Launcher")
            .set_description("Cannot locate your user data directory.")
            .show();
        return Ok(());
    };
    let smoke = std::env::args_os().nth(1).as_deref() == Some("--smoke-test".as_ref());
    self_update::clean_up();
    iced::application(
        move || Launcher::new(home.join("ssx3-launcher"), smoke),
        Launcher::update,
        Launcher::view,
    )
    .title("SSX 3 Launcher")
    .window_size((540., 400.))
    .exit_on_close_request(false)
    .subscription(Launcher::subscription)
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, launcher: Option<release::Asset>) -> release::Release {
        release::Release {
            tag: tag.into(),
            version: release::Version::parse(tag).unwrap(),
            launcher,
        }
    }

    #[test]
    fn offers_only_a_newer_launcher_to_a_released_build() {
        let asset = release::Asset {
            url: "https://example.com/launcher".into(),
            sha256: [0; 32],
        };
        let (mut launcher, _) = Launcher::new(PathBuf::new(), true);
        launcher.current = None;
        let _ = launcher.update(Message::Latest(Ok(release("v0.1.9", Some(asset.clone())))));
        assert!(launcher.launcher_update().is_none(), "local build");
        for (current, offered) in [("v0.1.8", true), ("v0.1.9", false), ("v0.1.10", false)] {
            launcher.current = release::Version::parse(current);
            assert_eq!(launcher.launcher_update().is_some(), offered, "{current}");
        }
        launcher.current = release::Version::parse("v0.1.8");
        let _ = launcher.update(Message::Latest(Ok(release("v0.1.9", None))));
        assert!(launcher.launcher_update().is_none(), "no asset");
    }

    #[test]
    fn shows_and_selects_the_advertised_release() {
        let (mut launcher, _) = Launcher::new(PathBuf::new(), true);
        let tag = "v0.1.137";
        let _ = launcher.update(Message::Latest(Ok(release(tag, None))));
        assert_eq!(
            launcher.version_label().as_deref(),
            Some("New version available: v0.1.137")
        );
        assert_eq!(launcher.latest.as_ref().map(|r| r.tag.as_str()), Some(tag));
        let _ = launcher.update(Message::Check);
        let _ = launcher.update(Message::Latest(Err("offline".into())));
        assert!(launcher.latest.is_none());
        assert!(launcher.version_label().is_none());
    }
}
