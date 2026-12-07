"""Standalone desktop launcher. The game and its disc never leave this machine."""

import os
import re
import subprocess
import sys
import tempfile
import threading
import tkinter as tk
from pathlib import Path
from queue import Empty, Queue
from tkinter import filedialog, messagebox, ttk

REMOTE = "https://github.com/andersfischernielsen/ssx3-decomp.git"


def data_dir():
    if sys.platform == "darwin":
        base = Path.home() / "Library/Application Support"
    elif os.name == "nt":
        base = Path(os.environ["LOCALAPPDATA"])
    else:
        base = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    return base / "ssx3-launcher"


def child_env():
    env = os.environ.copy()
    # Finder does not load shell profiles; rustup normally lives here.
    cargo = Path(env.get("CARGO_HOME", Path.home() / ".cargo")) / "bin"
    env["PATH"] = os.pathsep.join([env.get("PATH", ""), str(cargo)])
    env["GIT_TERMINAL_PROMPT"] = "0"
    # Don't pass PyInstaller's bundled libraries to the system tools or game.
    if getattr(sys, "frozen", False) and sys.platform.startswith("linux"):
        env.pop("LD_LIBRARY_PATH", None)
        if "LD_LIBRARY_PATH_ORIG" in env:
            env["LD_LIBRARY_PATH"] = env["LD_LIBRARY_PATH_ORIG"]
    return env


def run(*args, cwd=None, log=None, timeout=None):
    p = subprocess.run(
        args, cwd=cwd, env=child_env(), stdin=subprocess.DEVNULL,
        stdout=log or subprocess.PIPE, stderr=subprocess.STDOUT,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0), timeout=timeout,
    )
    output = p.stdout.decode(errors="replace").strip() if p.stdout else ""
    if p.returncode:
        raise RuntimeError(output or f"{args[0]} failed ({p.returncode}); see the build log.")
    return output


def latest(remote):
    line = run("git", "ls-remote", "--exit-code", remote, "refs/heads/main", timeout=15)
    return line.split()[0]


def installed(home):
    marker = home / "installed"
    if not marker.exists():
        return None
    slot, rev = marker.read_text().split()
    if slot not in ("0", "1") or not re.fullmatch(r"[a-f0-9]{40}", rev):
        raise ValueError(f"Invalid installation record: {marker}")
    return slot, rev


def bundle_path(directory):
    if sys.platform == "darwin":
        app = directory / "SSX3.app"
        return app if (app / "Contents/MacOS/ssx3").is_file() else None
    pattern = "ssx3-windows-*.exe" if os.name == "nt" else "ssx3-linux-*"
    return next((p for p in directory.glob(pattern) if p.is_file()), None)


def update(home, iso, notify, remote=REMOTE):
    if not iso.is_file():
        raise FileNotFoundError(f"Disc image not found: {iso}")
    repo = home / "source"
    prev = installed(home)
    slot = "1" if prev and prev[0] == "0" else "0"
    out = home / slot
    with (home / "build.log").open("w") as log:
        notify("Downloading main…")
        if not repo.exists():
            with tempfile.TemporaryDirectory(dir=home) as tmp:
                clone = Path(tmp) / "source"
                run("git", "clone", "--single-branch", "--branch", "main", remote, clone, log=log)
                clone.rename(repo)
        else:
            # Only fast-forward a clean, launcher-owned main checkout.
            if run("git", "branch", "--show-current", cwd=repo) != "main" or run(
                "git", "status", "--porcelain", cwd=repo
            ):
                raise RuntimeError(f"Checkout has local changes or is not on main: {repo}")
            run("git", "fetch", remote, "refs/heads/main", cwd=repo, log=log)
            run("git", "merge", "--ff-only", "FETCH_HEAD", cwd=repo, log=log)
            if run("git", "rev-parse", "HEAD", cwd=repo) != run("git", "rev-parse", "FETCH_HEAD", cwd=repo):
                raise RuntimeError(f"Checkout contains local commits: {repo}")
        rev = run("git", "rev-parse", "HEAD", cwd=repo)
        notify(f"Building and bundling {rev[:8]}…\nLog: {log.name}")
        run("cargo", "bundle", "--iso", iso, "--out", out, cwd=repo, log=log)
    if not bundle_path(out):
        raise RuntimeError(f"Build finished without a game bundle in {out}")
    marker = home / "installed.new"
    marker.write_text(f"{slot} {rev}\n")
    marker.replace(home / "installed")


def play(bundle, home):
    subprocess.Popen(["open", bundle] if sys.platform == "darwin" else [bundle],
                     cwd=home, env=child_env())


def window(root, home):
    root.title("SSX 3 Launcher")
    panel = ttk.Frame(root, padding=16)
    panel.pack(fill="both", expand=True)
    iso_file = home / "disc-path"
    iso = Path(iso_file.read_text(encoding="utf-8") if iso_file.exists() else
               os.environ.get("SSX3_ISO") or home / "SSX 3 (USA).iso").expanduser().absolute()
    tools = tk.StringVar(value="Checking tools…")
    disc = tk.StringVar()
    status = tk.StringVar()
    for text in (tools, disc, status):
        ttk.Label(panel, textvariable=text, wraplength=460).pack(anchor="w", pady=4)
    buttons = ttk.Frame(panel)
    buttons.pack(anchor="w", pady=6)
    events = Queue()
    ready = False
    busy = False
    building = False
    bundle = None

    def refresh():
        nonlocal bundle
        record = installed(home)
        bundle = bundle_path(home / record[0]) if record else None
        disc.set(f"Disc: {iso}" if iso.is_file() else "Disc: choose your SSX 3 (USA) ISO.")
        build.config(state="normal" if ready and iso.is_file() and not busy else "disabled")
        launch.config(state="normal" if bundle and not building else "disabled")
        check.config(state="disabled" if busy else "normal")
        choose.config(state="disabled" if building else "normal")

    def browse():
        nonlocal iso
        selected = filedialog.askopenfilename(title="Select your SSX 3 (USA) disc",
                                              filetypes=[("Disc images", "*.iso"), ("All files", "*")])
        if selected:
            iso = Path(selected)
            iso_file.write_text(str(iso), encoding="utf-8")
            refresh()

    def worker(do_build, image):
        try:
            if do_build:
                update(home, image, lambda msg: events.put(("status", msg)))
                events.put(("status", "Build complete. Ready to play."))
            else:
                missing = []
                for tool in ("git", "cargo", "rustc"):
                    try:
                        run(tool, "--version", timeout=10)
                    except (OSError, RuntimeError, subprocess.TimeoutExpired):
                        missing.append(tool)
                events.put(("tools", missing))
                rev = latest(REMOTE)
                record = installed(home)
                current = record and record[1] == rev and bundle_path(home / record[0])
                events.put(("status", f"{'Up to date' if current else 'Available to build'}: main {rev[:8]}"))
        except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as err:
            detail = f"Build failed: {err}\nLog: {home / 'build.log'}" if do_build else f"Check failed: {err}"
            events.put(("status", detail))
        finally:
            events.put(("done", None))

    def start(do_build):
        nonlocal busy, building
        busy, building = True, do_build
        status.set("Starting build…" if do_build else "Checking for updates…")
        refresh()
        threading.Thread(target=worker, args=(do_build, iso), daemon=True).start()

    def poll():
        nonlocal busy, building, ready
        try:
            while True:
                kind, value = events.get_nowait()
                if kind == "tools":
                    ready = not value
                    tools.set("Git and Rust ready." if ready else
                              "Not working: " + ", ".join(value) + ". Install Git and stable Rust (rustup.rs), then check again.")
                elif kind == "status":
                    status.set(value)
                else:
                    busy = building = False
                    refresh()
        except Empty:
            pass
        root.after(100, poll)

    def close():
        if building:
            messagebox.showinfo("SSX 3 Launcher", "A build is running. Please wait for it to finish.")
        else:
            root.destroy()

    choose = ttk.Button(buttons, text="Choose ISO…", command=browse)
    check = ttk.Button(buttons, text="Check again", command=lambda: start(False))
    build = ttk.Button(buttons, text="Update and build", command=lambda: start(True))
    launch = ttk.Button(buttons, text="Play", command=lambda: play(bundle, home))
    for button in (choose, check, build, launch):
        button.pack(side="left", padx=2)
    root.protocol("WM_DELETE_WINDOW", close)
    start(False)
    poll()


def main():
    root = tk.Tk()
    if sys.argv[1:] == ["--smoke-test"]:
        ttk.Button(root, text="Play").pack()
        root.update()
        root.destroy()
        return
    # Also show filesystem and launch errors in windowed builds (no console).
    root.report_callback_exception = lambda typ, err, tb: messagebox.showerror("SSX 3 Launcher", str(err))
    home = data_dir()
    try:
        home.mkdir(parents=True, exist_ok=True)
        with (home / "launcher.lock").open("a+b") as lock:
            try:
                if os.name == "nt":
                    import msvcrt
                    lock.seek(0)
                    msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
                else:
                    import fcntl
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError as err:
                raise RuntimeError(f"Cannot lock {home}. Is the launcher already open?") from err
            if os.name == "nt" and getattr(sys, "frozen", False):
                import ctypes
                ctypes.windll.kernel32.SetDllDirectoryW(None)
            window(root, home)
            root.mainloop()
    except (OSError, RuntimeError, ValueError) as err:
        messagebox.showerror("SSX 3 Launcher", str(err))


if __name__ == "__main__":
    main()
