//! The launcher's state and how events change it. `Launcher::step` is pure: whatever it needs
//! done outside (a download, a build, a dialog) comes back as an `Effect` for `main` to run.

use std::path::PathBuf;

use crate::build_log::BuildLog;
use crate::install::Install;
use crate::release::{Asset, Release, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    Building,
    UpdatingLauncher,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rust {
    Unknown,
    Ready,
    Missing(Vec<&'static str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Good,
    Bad,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub tone: Tone,
    pub text: String,
}

impl Notice {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            tone,
            text: text.into(),
        }
    }
}

pub struct Launcher {
    pub home: PathBuf,
    pub iso: PathBuf,
    pub phase: Phase,
    pub rust: Rust,
    pub latest: Option<Release>,
    /// The release this launcher was built for; `None` in builds from source.
    pub current: Option<Version>,
    pub notice: Option<Notice>,
    pub log: Option<BuildLog>,
    pub game: Option<Install>,
}

#[derive(Debug)]
pub enum Event {
    /// The window is up: check, unless starting up already failed (the check would hide why).
    Start,
    Check,
    /// What `Effect::Survey` found: the tools that do not run, and the installed game.
    Surveyed {
        missing: Vec<&'static str>,
        game: Result<Option<Install>, String>,
    },
    Latest(Result<Release, String>),
    DiscChosen(PathBuf),
    DiscSaved(Result<PathBuf, String>),
    Build,
    Log(Vec<u8>),
    Built(Result<Option<Install>, String>),
    UpdateLauncher,
    LauncherUpdated(Result<PathBuf, String>),
    RelaunchFailed(String),
    Play,
    Failed(String),
    CloseRequested,
}

#[derive(Debug, PartialEq)]
pub enum Effect {
    None,
    Survey,
    FetchLatest,
    SaveDisc(PathBuf),
    Build { tag: String },
    InstallLauncher(Asset),
    Relaunch(PathBuf),
    Play,
    Close,
}

/// The game's state as the build row shows it.
#[derive(Debug, PartialEq)]
pub enum Game<'a> {
    Unknown,
    NotBuilt { latest: Option<&'a str> },
    Current(&'a str),
    Outdated { installed: &'a str, latest: &'a str },
}

impl Launcher {
    pub fn new(home: PathBuf, iso: PathBuf, current: Option<Version>) -> Self {
        Self {
            home,
            iso,
            phase: Phase::Idle,
            rust: Rust::Unknown,
            latest: None,
            current,
            notice: None,
            log: None,
            game: None,
        }
    }

    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Building | Phase::UpdatingLauncher)
    }

    pub fn has_disc(&self) -> bool {
        self.iso.is_file()
    }

    pub fn can_build(&self) -> bool {
        self.phase == Phase::Idle
            && self.rust == Rust::Ready
            && self.latest.is_some()
            && self.has_disc()
    }

    pub fn can_play(&self) -> bool {
        !self.busy() && self.game.is_some()
    }

    /// The latest release's launcher, when it is newer than this one.
    pub fn launcher_update(&self) -> Option<(&str, &Asset)> {
        let latest = self.latest.as_ref()?;
        let asset = latest.launcher.as_ref()?;
        (latest.version > self.current?).then_some((latest.tag.as_str(), asset))
    }

    pub fn game_state(&self) -> Game<'_> {
        let latest = self.latest.as_ref().map(|r| r.tag.as_str());
        match (&self.game, latest) {
            (None, _) if self.phase == Phase::Checking => Game::Unknown,
            (None, latest) => Game::NotBuilt { latest },
            (Some(game), Some(latest)) if game.revision != latest => Game::Outdated {
                installed: &game.revision,
                latest,
            },
            (Some(game), _) => Game::Current(&game.revision),
        }
    }

    fn fail(&mut self, text: impl Into<String>) -> Effect {
        self.notice = Some(Notice::new(Tone::Bad, text));
        Effect::None
    }

    pub fn step(&mut self, event: Event) -> Effect {
        match event {
            Event::Start if self.notice.is_some() => Effect::None,
            Event::Start => self.step(Event::Check),
            Event::Check => {
                if self.phase != Phase::Idle {
                    return Effect::None;
                }
                self.phase = Phase::Checking;
                self.latest = None;
                self.notice = None;
                Effect::Survey
            }
            Event::Surveyed { missing, game } => {
                self.rust = if missing.is_empty() {
                    Rust::Ready
                } else {
                    Rust::Missing(missing)
                };
                match game {
                    Ok(game) => self.game = game,
                    Err(err) => {
                        self.phase = Phase::Idle;
                        return self.fail(err);
                    }
                }
                Effect::FetchLatest
            }
            Event::Latest(result) => {
                self.phase = Phase::Idle;
                match result {
                    Ok(release) => self.latest = Some(release),
                    Err(err) => return self.fail(format!("Update check failed: {err}")),
                }
                Effect::None
            }
            // A build or update keeps the disc it started with.
            Event::DiscChosen(_) if self.busy() => Effect::None,
            Event::DiscChosen(path) => Effect::SaveDisc(path),
            Event::DiscSaved(Ok(path)) => {
                self.iso = path;
                self.notice = None;
                Effect::None
            }
            Event::DiscSaved(Err(err)) => self.fail(format!("Cannot save the disc path: {err}")),
            Event::Build => {
                if !self.can_build() {
                    return Effect::None;
                }
                let Some(tag) = self.latest.as_ref().map(|r| r.tag.clone()) else {
                    return Effect::None;
                };
                self.phase = Phase::Building;
                self.log = Some(BuildLog::default());
                self.notice = Some(Notice::new(
                    Tone::Info,
                    format!("Building {tag}. This takes a while."),
                ));
                Effect::Build { tag }
            }
            Event::Log(bytes) => {
                if let Some(log) = &mut self.log {
                    log.append(&bytes);
                }
                Effect::None
            }
            Event::Built(result) => {
                self.phase = Phase::Idle;
                match result {
                    Ok(game) => {
                        self.game = game;
                        self.notice =
                            Some(Notice::new(Tone::Good, "Build complete. Ready to play."));
                        Effect::None
                    }
                    Err(err) => self.fail(format!(
                        "Build failed: {err}\nFull log: {}",
                        self.home.join("build.log").display()
                    )),
                }
            }
            Event::UpdateLauncher => {
                if self.phase != Phase::Idle {
                    return Effect::None;
                }
                let Some((tag, asset)) = self.launcher_update() else {
                    return Effect::None;
                };
                let (tag, asset) = (tag.to_owned(), asset.clone());
                self.phase = Phase::UpdatingLauncher;
                self.notice = Some(Notice::new(
                    Tone::Info,
                    format!("Updating the launcher to {tag}…"),
                ));
                Effect::InstallLauncher(asset)
            }
            Event::LauncherUpdated(result) => {
                self.phase = Phase::Idle;
                match result {
                    Ok(path) => Effect::Relaunch(path),
                    Err(err) => self.fail(format!("Launcher update failed: {err}")),
                }
            }
            Event::RelaunchFailed(err) => {
                self.current = self.latest.as_ref().map(|r| r.version);
                self.fail(format!(
                    "Launcher updated. Restart it to use the new version.\n{err}"
                ))
            }
            Event::Play => {
                if self.can_play() {
                    Effect::Play
                } else {
                    Effect::None
                }
            }
            Event::Failed(err) => self.fail(err),
            Event::CloseRequested => match self.phase {
                Phase::Building => {
                    self.notice = Some(Notice::new(
                        Tone::Info,
                        "Please wait for the build to finish.",
                    ));
                    Effect::None
                }
                Phase::UpdatingLauncher => {
                    self.notice = Some(Notice::new(
                        Tone::Info,
                        "Please wait for the launcher update to finish.",
                    ));
                    Effect::None
                }
                Phase::Idle | Phase::Checking => Effect::Close,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn release(tag: &str, launcher: Option<Asset>) -> Release {
        Release {
            tag: tag.into(),
            version: Version::parse(tag).unwrap(),
            launcher,
        }
    }

    fn asset() -> Asset {
        Asset {
            url: "https://example.com/launcher".into(),
            sha256: [0; 32],
        }
    }

    fn checked(launcher: &mut Launcher, latest: Result<Release, String>) {
        assert_eq!(launcher.step(Event::Check), Effect::Survey);
        // The survey finds whatever game is installed.
        let found = Event::Surveyed {
            missing: vec![],
            game: Ok(launcher.game.clone()),
        };
        assert_eq!(launcher.step(found), Effect::FetchLatest);
        assert_eq!(launcher.step(Event::Latest(latest)), Effect::None);
    }

    #[test]
    fn starting_checks_unless_starting_up_failed() {
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::new(), None);
        assert_eq!(launcher.step(Event::Start), Effect::Survey);
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::new(), None);
        launcher.step(Event::Failed("Cannot read the saved disc path".into()));
        assert_eq!(launcher.step(Event::Start), Effect::None);
        assert_eq!(launcher.phase, Phase::Idle);
        assert_eq!(launcher.notice.as_ref().unwrap().tone, Tone::Bad);
    }

    #[test]
    fn a_build_or_update_keeps_its_disc() {
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::from("old.iso"), None);
        let chosen = || Event::DiscChosen(PathBuf::from("new.iso"));
        for phase in [Phase::Building, Phase::UpdatingLauncher] {
            launcher.phase = phase;
            assert_eq!(launcher.step(chosen()), Effect::None, "{phase:?}");
        }
        launcher.phase = Phase::Idle;
        assert_eq!(
            launcher.step(chosen()),
            Effect::SaveDisc(PathBuf::from("new.iso"))
        );
    }

    #[test]
    fn a_check_finds_the_tools_then_the_latest_release() {
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::new(), None);
        checked(&mut launcher, Ok(release("v0.1.137", None)));
        assert_eq!(launcher.rust, Rust::Ready);
        assert_eq!(
            launcher.game_state(),
            Game::NotBuilt {
                latest: Some("v0.1.137")
            }
        );
        checked(&mut launcher, Err("offline".into()));
        assert!(launcher.latest.is_none());
        assert_eq!(launcher.notice.as_ref().unwrap().tone, Tone::Bad);
    }

    #[test]
    fn offers_only_a_newer_launcher_to_a_released_build() {
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::new(), None);
        checked(&mut launcher, Ok(release("v0.1.9", Some(asset()))));
        assert!(launcher.launcher_update().is_none(), "local build");
        for (current, offered) in [("v0.1.8", true), ("v0.1.9", false), ("v0.1.10", false)] {
            launcher.current = Version::parse(current);
            assert_eq!(launcher.launcher_update().is_some(), offered, "{current}");
        }
        launcher.current = Version::parse("v0.1.8");
        assert_eq!(
            launcher.step(Event::UpdateLauncher),
            Effect::InstallLauncher(asset())
        );
        assert_eq!(launcher.step(Event::CloseRequested), Effect::None);
        let target = PathBuf::from("/x/launcher");
        assert_eq!(
            launcher.step(Event::LauncherUpdated(Ok(target.clone()))),
            Effect::Relaunch(target)
        );
        launcher.step(Event::RelaunchFailed("no".into()));
        assert!(launcher.launcher_update().is_none(), "already replaced");
        checked(&mut launcher, Ok(release("v0.1.9", None)));
        assert!(launcher.launcher_update().is_none(), "no asset");
    }

    #[test]
    fn a_build_needs_rust_a_release_and_the_disc_and_blocks_closing() -> anyhow::Result<()> {
        let disc = tempfile::NamedTempFile::new()?;
        let mut launcher = Launcher::new(PathBuf::new(), PathBuf::from("/missing.iso"), None);
        checked(&mut launcher, Ok(release("v0.1.2", None)));
        assert_eq!(launcher.step(Event::Build), Effect::None, "no disc");
        launcher.step(Event::DiscSaved(Ok(disc.path().to_owned())));
        assert_eq!(
            launcher.step(Event::Build),
            Effect::Build {
                tag: "v0.1.2".into()
            }
        );
        assert_eq!(
            launcher.step(Event::Build),
            Effect::None,
            "already building"
        );
        assert_eq!(launcher.step(Event::CloseRequested), Effect::None);
        assert!(!launcher.can_play());
        launcher.step(Event::Log(b"Compiling\n".to_vec()));
        assert_eq!(launcher.log.as_ref().unwrap().display(), "Compiling");
        let game = Install {
            slot: false,
            revision: "v0.1.2".into(),
            bundle: PathBuf::from("/x/SSX3"),
        };
        launcher.step(Event::Built(Ok(Some(game))));
        assert_eq!(launcher.game_state(), Game::Current("v0.1.2"));
        assert!(launcher.can_play());
        assert_eq!(launcher.step(Event::Play), Effect::Play);
        assert_eq!(launcher.step(Event::CloseRequested), Effect::Close);
        checked(&mut launcher, Ok(release("v0.1.3", None)));
        assert_eq!(
            launcher.game_state(),
            Game::Outdated {
                installed: "v0.1.2",
                latest: "v0.1.3"
            }
        );
        Ok(())
    }
}
