//! The windowed game's console output, kept in one file for the latest run:
//! `ssx3.log` beside the memory card (`SSX3_LOG` names another file), emptied
//! at each launch. Started from the launcher there is no terminal to read the
//! output in, so the log is what a bug report attaches. A panic writes its
//! backtrace there too. Started from a terminal on macOS or Linux, the output
//! shows there as well (the Windows game has no console).

use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

/// Where this run's log goes.
pub fn log_path() -> PathBuf {
    ssx3_core::platform_paths::save_file("SSX3_LOG", "ssx3.log", PathBuf::from("saves/ssx3.log"))
}

/// Empty the log and send stdout and stderr to it for the rest of the
/// process. Call it before anything prints: on Windows the first write
/// fixes the handle a standard stream uses. On an error the output stays
/// where it was.
pub fn keep_in_log() -> io::Result<PathBuf> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let file = File::create(&path)?;
    io::stdout().flush()?;
    #[cfg(unix)]
    let started = match std::io::IsTerminal::is_terminal(&io::stderr()) {
        true => tee::start(file),
        false => redirect(file),
    };
    #[cfg(not(unix))]
    let started = redirect(file);
    started?;
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let backtrace = std::backtrace::Backtrace::force_capture();
        eprintln!(
            "{}",
            panic_report(thread.name().unwrap_or("<unnamed>"), info, &backtrace)
        );
        #[cfg(unix)]
        tee::finish();
    }));
    Ok(path)
}

/// What a panic leaves in the log: the standard report, always with the
/// backtrace (players do not set `RUST_BACKTRACE`).
fn panic_report(thread: &str, info: &dyn Display, backtrace: &dyn Display) -> String {
    format!("thread '{thread}' {info}\nstack backtrace:\n{backtrace}")
}

/// The `plugins` commands print to the terminal they were started from: the
/// Windows game has no console of its own.
pub fn attach_terminal() {
    #[cfg(windows)]
    // SAFETY: no arguments to check; without a parent console this fails and changes nothing.
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }
}

/// Point stdout and stderr at `file`. Writes reach it before they return, so
/// a crash loses nothing that was printed.
#[cfg(unix)]
fn redirect(file: File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        // SAFETY: both descriptors are open; dup2 replaces `fd` in one step.
        if unsafe { libc::dup2(file.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Point stdout and stderr at `file`; Rust's standard streams look their
/// handle up on every write. The handle stays open until the process ends.
#[cfg(windows)]
fn redirect(file: File) -> io::Result<()> {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let handle = file.into_raw_handle();
    for id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: `handle` is an open file handle that is never closed.
        if unsafe { SetStdHandle(id, handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// From a terminal: stdout and stderr go into pipes, and one thread per
/// stream copies what arrives to the terminal and the log. The copies are
/// complete when the process exits or panics; an abort without a panic (a
/// stack overflow, a crash in native code) can leave the end out of the log,
/// not out of the terminal.
#[cfg(unix)]
mod tee {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};

    struct Stream {
        fd: RawFd,
        terminal: OwnedFd,
        copier: JoinHandle<()>,
    }

    static STREAMS: Mutex<Vec<Stream>> = Mutex::new(Vec::new());

    fn dup2(from: RawFd, to: RawFd) -> io::Result<()> {
        // SAFETY: both descriptors are open; dup2 replaces `to` in one step.
        match unsafe { libc::dup2(from, to) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }

    pub(super) fn start(file: File) -> io::Result<()> {
        let log = Arc::new(Mutex::new(file));
        let mut streams = STREAMS.lock().unwrap_or_else(PoisonError::into_inner);
        for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            // SAFETY: `fd` is open; a new descriptor that only this value owns.
            let terminal = match unsafe { libc::dup(fd) } {
                -1 => return Err(io::Error::last_os_error()),
                d => unsafe { OwnedFd::from_raw_fd(d) },
            };
            let (reader, writer) = io::pipe()?;
            let out = File::from(terminal.try_clone()?);
            let log = Arc::clone(&log);
            let copier = thread::Builder::new()
                .name("console log".into())
                .spawn(move || copy(reader, out, &log))?;
            // `fd` is now the pipe's only writer: its end closes the pipe.
            dup2(writer.as_raw_fd(), fd)?;
            streams.push(Stream {
                fd,
                terminal,
                copier,
            });
        }
        drop(streams);
        // `exit` (the end of `main`, `std::process::exit`) runs it before the process ends.
        // SAFETY: `at_exit` is a plain function that does not unwind.
        if unsafe { libc::atexit(at_exit) } != 0 {
            return Err(io::Error::other("atexit"));
        }
        Ok(())
    }

    extern "C" fn at_exit() {
        finish();
    }

    /// Point the streams back at the terminal, which closes the pipes, and
    /// wait until the threads have copied the rest.
    pub(super) fn finish() {
        let _ = io::stdout().flush();
        let streams = std::mem::take(&mut *STREAMS.lock().unwrap_or_else(PoisonError::into_inner));
        for s in &streams {
            let _ = dup2(s.terminal.as_raw_fd(), s.fd);
        }
        for s in streams {
            let _ = s.copier.join();
        }
    }

    /// Copy `from` to `terminal` and `log` until it ends; a failed write to
    /// one does not stop the other.
    pub(super) fn copy(mut from: impl Read, mut terminal: impl Write, log: &Mutex<impl Write>) {
        let mut buf = [0; 8192];
        loop {
            let n = match from.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let _ = terminal.write_all(&buf[..n]);
            let _ = log
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .write_all(&buf[..n]);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("closed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        #[test]
        fn copies_to_terminal_and_log() {
            let text = vec![7u8; 20_000];
            let mut terminal = Vec::new();
            let log = Mutex::new(Vec::new());
            copy(&text[..], &mut terminal, &log);
            assert_eq!(terminal, text);
            assert_eq!(log.into_inner().unwrap(), text);
        }

        #[test]
        fn a_closed_terminal_still_fills_the_log() {
            let log = Mutex::new(Vec::new());
            copy(&b"halted"[..], Broken, &log);
            assert_eq!(log.into_inner().unwrap(), b"halted");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_report_names_the_thread_and_keeps_the_backtrace() {
        let report = panic_report(
            "main",
            &"panicked at src/race.rs:7:9:\nno winner",
            &"   0: ssx3::race::finish",
        );
        assert_eq!(
            report,
            "thread 'main' panicked at src/race.rs:7:9:\nno winner\nstack backtrace:\n   0: ssx3::race::finish"
        );
    }
}
