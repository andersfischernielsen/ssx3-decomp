import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import launcher


class UpdateTest(unittest.TestCase):
    def test_clone_update_failure_and_offline_play(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp) / "player data"
            remote = Path(tmp) / "upstream"
            home.mkdir()
            remote.mkdir()
            git = lambda *args: launcher.run("git", *args, cwd=remote)
            git("init", "-b", "main")
            git("config", "user.name", "Test")
            git("config", "user.email", "test@example.invalid")
            git("config", "commit.gpgsign", "false")
            git("commit", "--allow-empty", "-m", "first")
            first = launcher.latest(str(remote))
            self.assertFalse((home / "source").exists())
            iso = home / "my disc.iso"
            with self.assertRaises(FileNotFoundError):
                launcher.update(home, iso, self.fail, remote)
            iso.touch()

            run = launcher.run
            fail_build = False

            def fake_bundle(*args, **kwargs):
                if args[0] != "cargo":
                    return run(*args, **kwargs)
                self.assertEqual(args[:5], ("cargo", "bundle", "--iso", iso, "--out"))
                self.assertEqual(kwargs["cwd"], home / "source")
                out = args[5]
                exe = out / ("SSX3.app/Contents/MacOS/ssx3" if sys.platform == "darwin"
                             else "ssx3-windows-x86_64.exe" if sys.platform == "win32"
                             else "ssx3-linux-x86_64")
                exe.parent.mkdir(parents=True, exist_ok=True)
                exe.touch()
                if fail_build:
                    raise RuntimeError("bundle failed")

            with patch.object(launcher, "run", fake_bundle):
                launcher.update(home, iso, lambda _: None, remote)
                self.assertEqual(launcher.installed(home), ("0", first))
                git("commit", "--allow-empty", "-m", "second")
                fail_build = True
                with self.assertRaisesRegex(RuntimeError, "bundle failed"):
                    launcher.update(home, iso, lambda _: None, remote)
                self.assertEqual(launcher.installed(home), ("0", first))
                fail_build = False
                launcher.update(home, iso, lambda _: None, remote)
                self.assertEqual(launcher.installed(home), ("1", git("rev-parse", "HEAD")))

            iso.unlink()
            bundle = launcher.bundle_path(home / "1")
            self.assertIsNotNone(bundle)
            with patch.object(subprocess, "Popen") as popen:
                launcher.play(bundle, home)
                cmd = popen.call_args.args[0]
                self.assertEqual(cmd, ["open", bundle] if sys.platform == "darwin" else [bundle])
