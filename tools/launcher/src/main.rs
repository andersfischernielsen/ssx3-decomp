#![cfg_attr(windows, windows_subsystem = "windows")]

mod install;

use iced::widget::{button, column, row, scrollable, text};
use iced::{window, Element, Subscription, Task};
use std::path::PathBuf;

#[derive(Debug, Clone)]
enum Message {
    Check,
    Tools(Vec<&'static str>),
    Latest(Result<String, String>),
    Choose,
    Build,
    Built(Result<(), String>),
    Play,
    Close,
}

#[derive(PartialEq)]
enum Phase {
    Idle,
    Checking,
    Building,
}

struct Launcher {
    home: PathBuf,
    iso: PathBuf,
    phase: Phase,
    tools: String,
    ready: bool,
    status: String,
    game: Option<install::Install>,
    smoke: bool,
}

impl Launcher {
    fn new(home: PathBuf, smoke: bool) -> (Self, Task<Message>) {
        let mut state = Self {
            home,
            iso: PathBuf::new(),
            phase: Phase::Idle,
            tools: "Checking Git and Rust…".into(),
            ready: false,
            status: String::new(),
            game: None,
            smoke,
        };
        if smoke {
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
                self.status = "Checking for updates…".into();
                return Task::perform(async { install::missing_tools() }, Message::Tools);
            }
            Message::Tools(missing) => {
                self.ready = missing.is_empty();
                self.tools = if self.ready {
                    "Git and Rust ready.".into()
                } else {
                    format!("Missing or not working: {}. Install Git and stable Rust (rustup.rs), then check again.", missing.join(", "))
                };
                if !missing.contains(&"git") {
                    return Task::perform(
                        async {
                            install::latest(install::REMOTE.as_ref()).map_err(|e| format!("{e:#}"))
                        },
                        Message::Latest,
                    );
                }
                self.phase = Phase::Idle;
                self.status = "Cannot check for updates without Git.".into();
            }
            Message::Latest(result) => {
                self.phase = Phase::Idle;
                self.status = match result {
                    Ok(rev) => {
                        let label = if self.game.as_ref().is_some_and(|i| i.revision == rev) {
                            "Up to date"
                        } else {
                            "Available to build"
                        };
                        format!("{label}: main {}", &rev[..8])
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
                self.phase = Phase::Building;
                self.status = format!(
                    "Updating and building…\nLog: {}",
                    self.home.join("build.log").display()
                );
                let (home, iso) = (self.home.clone(), self.iso.clone());
                return Task::perform(
                    async move { install::update(&home, &iso).map_err(|e| format!("{e:#}")) },
                    Message::Built,
                );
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
            Message::Play => {
                if let Err(err) = install::play(&self.home) {
                    self.status = format!("{err:#}");
                }
            }
            Message::Close => {
                if self.phase != Phase::Building {
                    return iced::exit();
                }
                self.status = format!(
                    "Please wait for the build to finish.\nLog: {}",
                    self.home.join("build.log").display()
                );
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let idle = self.phase == Phase::Idle;
        let building = self.phase == Phase::Building;
        let disc = if self.iso.is_file() {
            format!("Disc: {}", self.iso.display())
        } else {
            "Choose your SSX 3 (USA) disc image.".into()
        };
        scrollable(
            column![
                text("SSX 3 Launcher").size(28),
                text(&self.tools),
                text(disc),
                row![
                    button("Choose ISO…").on_press_maybe((!building).then_some(Message::Choose)),
                    button("Check again").on_press_maybe(idle.then_some(Message::Check))
                ]
                .spacing(8),
                text(&self.status),
                row![
                    button("Update and build").on_press_maybe(
                        (idle && self.ready && self.iso.is_file()).then_some(Message::Build)
                    ),
                    button("Play").on_press_maybe(
                        (!building && self.game.is_some()).then_some(Message::Play)
                    )
                ]
                .spacing(8),
            ]
            .spacing(12)
            .padding(20),
        )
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
    iced::application(
        move || Launcher::new(home.join("ssx3-launcher"), smoke),
        Launcher::update,
        Launcher::view,
    )
    .title("SSX 3 Launcher")
    .window_size((540., 340.))
    .exit_on_close_request(false)
    .subscription(Launcher::subscription)
    .run()
}
