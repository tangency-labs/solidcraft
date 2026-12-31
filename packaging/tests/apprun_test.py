"""AppRun puts a `solidcraft-cli` wrapper on PATH (~/.local/bin), the wrapper runs the bundled
CLI, and the desktop entry it writes is marked so a user-edited entry is never overwritten."""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class AppRunCli(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.appdir = self.tmp / "app" / "AppDir"
        (self.appdir / "usr/bin").mkdir(parents=True)
        (self.appdir / "usr/share/applications").mkdir(parents=True)
        shutil.copy(ROOT / "packaging/linux/AppRun", self.appdir / "AppRun")
        (self.appdir / "usr/share/applications/io.tangencylabs.solidcraft.desktop").write_text("[Desktop Entry]\nExec=solidcraft\n")
        for name in ("solidcraft", "solidcraft-cli"):
            p = self.appdir / "usr/bin" / name
            p.write_text(f"#!/bin/sh\necho {name} \"$@\"\n")
            p.chmod(0o755)
        # The AppImage file: running it runs AppRun, as the runtime does.
        self.image = self.tmp / "My App" / "SolidCraft.AppImage"
        self.image.parent.mkdir()
        self.image.write_text(f'#!/bin/sh\nexec "{self.appdir}/AppRun" "$@"\n')
        self.image.chmod(0o755)
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "APPIMAGE": str(self.image)}
        self.wrapper = self.home / ".local/bin/solidcraft-cli"

    def run_apprun(self, *args, **extra):
        env = {**self.env, **extra}
        return subprocess.run([str(self.appdir / "AppRun"), *args], env=env, capture_output=True, text=True, check=True).stdout.strip()

    def test_wrapper_runs_the_bundled_cli(self):
        self.assertEqual(self.run_apprun("a"), "solidcraft a")
        self.assertTrue(self.wrapper.is_file())
        out = subprocess.run([str(self.wrapper), "mcp", "setup"], env=self.env, capture_output=True, text=True, check=True).stdout.strip()
        self.assertEqual(out, "solidcraft-cli mcp setup")

    def test_wrapper_follows_a_moved_appimage(self):
        self.run_apprun()
        moved = self.tmp / "moved.AppImage"
        shutil.move(self.image, moved)
        self.env["APPIMAGE"] = str(moved)
        self.run_apprun()
        self.assertIn(str(moved), self.wrapper.read_text())
        out = subprocess.run([str(self.wrapper), "mcp"], env=self.env, capture_output=True, text=True, check=True).stdout.strip()
        self.assertEqual(out, "solidcraft-cli mcp")

    def test_wrapper_of_a_removed_appimage_says_so_in_one_line(self):
        self.run_apprun()
        self.image.unlink()
        r = subprocess.run([str(self.wrapper), "--version"], env=self.env, capture_output=True, text=True, check=False)
        self.assertEqual(r.returncode, 127)
        self.assertEqual(r.stdout, "")
        lines = r.stderr.strip().splitlines()
        self.assertEqual(len(lines), 1, r.stderr)
        self.assertIn(f"no longer at {self.image}", lines[0])
        self.assertIn("open SolidCraft once from where it is now", lines[0])

    def test_a_file_that_is_not_ours_is_left_alone(self):
        self.wrapper.parent.mkdir(parents=True)
        self.wrapper.write_text("#!/bin/sh\necho mine\n")
        self.run_apprun()
        self.assertEqual(self.wrapper.read_text(), "#!/bin/sh\necho mine\n")
        other = self.home / ".local/bin/solidcraft-cli"
        other.unlink()
        other.symlink_to("/bin/true")
        self.run_apprun()
        self.assertTrue(other.is_symlink())

    def test_entries_under_earlier_app_ids_are_replaced(self):
        apps = self.home / ".local/share/applications"
        apps.mkdir(parents=True)
        icons = self.home / ".local/share/icons/hicolor/256x256/apps"
        icons.mkdir(parents=True)
        for old in ("ai.storyteller.solidcraft",):
            (apps / f"{old}.desktop").write_text(f'[Desktop Entry]\nExec="/old/SolidCraft.AppImage" %F\nIcon={old}\n')
            (icons / f"{old}.png").write_text("png")
        # An entry this script did not write (a package's, Exec on PATH) is left alone.
        (apps / "ai.storyteller.other.desktop").write_text("[Desktop Entry]\nExec=other\nIcon=ai.storyteller.other\n")
        self.run_apprun()
        self.assertTrue((apps / "io.tangencylabs.solidcraft.desktop").is_file())
        for old in ("ai.storyteller.solidcraft",):
            self.assertFalse((apps / f"{old}.desktop").exists())
            self.assertFalse((icons / f"{old}.png").exists())
        self.assertTrue((apps / "ai.storyteller.other.desktop").is_file())

    def test_opt_out_installs_nothing(self):
        self.run_apprun(SOLIDCRAFT_NO_DESKTOP_INTEGRATION="1")
        self.assertFalse(self.wrapper.exists())

    def test_desktop_entry_icon_is_an_absolute_png_path(self):
        # Ship a hicolor mark so AppRun can copy it and point Icon= at the install (#10673).
        src = self.appdir / "usr/share/icons/hicolor/256x256/apps"
        src.mkdir(parents=True)
        (src / "io.tangencylabs.solidcraft.png").write_bytes(b"\x89PNG\r\n\x1a\n")
        (self.appdir / "usr/share/applications/io.tangencylabs.solidcraft.desktop").write_text(
            "[Desktop Entry]\nExec=solidcraft\nIcon=io.tangencylabs.solidcraft\n"
        )
        self.run_apprun()
        desk = (self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop").read_text()
        installed = self.home / ".local/share/icons/hicolor/256x256/apps/io.tangencylabs.solidcraft.png"
        self.assertTrue(installed.is_file())
        self.assertIn(f"Icon={installed}", desk)
        self.assertNotIn("Icon=io.tangencylabs.solidcraft\n", desk)

    def test_generated_entry_carries_the_marker(self):
        self.run_apprun()
        entry = (self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop").read_text()
        self.assertIn("X-SolidCraft-Generated=true", entry)
        self.assertIn(f'Exec="{self.image}" %F', entry)

    def test_workshop_links_get_a_hidden_entry_of_their_own(self):
        # The shipped entries: the visible one opens files as it always has (%f, no scheme), and
        # solidcraft:// links have a hidden entry that passes the link after --open-url.
        linux = ROOT / "assets/platforms/linux"
        shipped = (linux / "io.tangencylabs.solidcraft.desktop").read_text()
        handler = (linux / "io.tangencylabs.solidcraft.workshop-links.desktop").read_text()
        self.assertIn("Exec=solidcraft %f\n", shipped)
        self.assertNotIn("x-scheme-handler", shipped)
        self.assertIn("Exec=solidcraft --open-url %u\n", handler)
        self.assertIn("NoDisplay=true\n", handler)
        self.assertIn("StartupWMClass=io.tangencylabs.solidcraft\n", shipped)
        self.assertNotIn("StartupWMClass=", handler)
        self.assertIn("MimeType=x-scheme-handler/solidcraft;\n", handler)
        apps = self.appdir / "usr/share/applications"
        (apps / "io.tangencylabs.solidcraft.desktop").write_text(shipped)
        (apps / "io.tangencylabs.solidcraft.workshop-links.desktop").write_text(handler)
        self.run_apprun()
        installed = self.home / ".local/share/applications"
        entry = (installed / "io.tangencylabs.solidcraft.desktop").read_text()
        self.assertIn(f'Exec="{self.image}" %F\n', entry)
        self.assertNotIn("x-scheme-handler", entry)
        links = (installed / "io.tangencylabs.solidcraft.workshop-links.desktop").read_text()
        self.assertIn(f'Exec="{self.image}" --open-url %u\n', links)
        self.assertIn("x-scheme-handler/solidcraft;", links)
        self.assertIn("X-SolidCraft-Generated=true", links)
        self.assertNotIn("TryExec", links)
        self.assertIn("StartupWMClass=io.tangencylabs.solidcraft\n", entry)
        self.assertNotIn("StartupWMClass=", links)
        # A launcher that manages AppImages owns the integration: both entries this script wrote go.
        self.run_apprun(DESKTOPINTEGRATION="1")
        self.assertFalse((installed / "io.tangencylabs.solidcraft.desktop").exists())
        self.assertFalse((installed / "io.tangencylabs.solidcraft.workshop-links.desktop").exists())

    def test_unmarked_entry_is_never_rewritten(self):
        # A user-edited entry (no marker) survives untouched, even when the AppImage
        # moves: rewriting it mid-launch makes GNOME lose the window (#9679).
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop"
        entry.parent.mkdir(parents=True)
        edited = '[Desktop Entry]\nExec="/home/you/Applications/solidcraft.AppImage" %F\nStartupNotify=false\n'
        entry.write_text(edited)
        self.run_apprun()
        self.assertEqual(entry.read_text(), edited)
        moved = self.tmp / "moved.AppImage"
        shutil.move(self.image, moved)
        self.env["APPIMAGE"] = str(moved)
        self.run_apprun()
        self.assertEqual(entry.read_text(), edited)

    def test_options_added_to_a_marked_entry_stay(self):
        # What the user adds before or after the AppImage's path is kept, at each start and when
        # the AppImage moves (#45867). The file is not even written again while it stays put.
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop"
        self.run_apprun()
        plain = entry.read_text()
        here = f'"{self.image}"'
        moved = self.tmp / "moved & new.AppImage"
        for before, after in (("", " --new-instance %F"), ("env GDK_BACKEND=x11 ", " %F"), ("env A=b|c&d ", " --new-instance %F --x")):
            with self.subTest(before=before, after=after):
                self.env["APPIMAGE"] = str(self.image)
                edited = plain.replace(f"Exec={here} %F\n", f"Exec={before}{here}{after}\n")
                self.assertNotEqual(edited, plain)
                entry.write_text(edited)
                written = entry.stat().st_ino
                self.run_apprun()
                self.assertEqual(entry.read_text(), edited)
                self.assertEqual(entry.stat().st_ino, written)
                shutil.copy(self.image, moved)
                self.env["APPIMAGE"] = str(moved)
                self.run_apprun()
                self.assertEqual(entry.read_text(), edited.replace(here, f'"{moved}"'))

    def test_options_added_to_the_link_entry_stay(self):
        shipped = "[Desktop Entry]\nExec=solidcraft --open-url %u\nNoDisplay=true\n"
        (self.appdir / "usr/share/applications/io.tangencylabs.solidcraft.workshop-links.desktop").write_text(shipped)
        self.run_apprun()
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.workshop-links.desktop"
        edited = entry.read_text().replace("--open-url", "--new-instance --open-url")
        entry.write_text(edited)
        self.run_apprun()
        self.assertIn(f'Exec="{self.image}" --new-instance --open-url %u\n', edited)
        self.assertEqual(entry.read_text(), edited)

    def test_a_launcher_that_owns_the_entry_replaces_an_edited_one_too(self):
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop"
        self.run_apprun()
        entry.write_text(entry.read_text().replace("Exec=", "Exec=env GDK_BACKEND=x11 "))
        self.run_apprun(DESKTOPINTEGRATION="1")
        self.assertFalse(entry.exists())

    def test_an_exec_line_that_cannot_be_kept_is_written_anew(self):
        # An earlier release's arguments, a line that no longer opens files, and one for another
        # path in which that path can't be told from the other words.
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop"
        self.run_apprun()
        plain = entry.read_text()
        here = f'Exec="{self.image}" %F\n'
        lines = (
            f'Exec="{self.image}" %U\n',
            f'Exec="{self.image}"\n',
            'Exec=env A="b c" "/old/S.AppImage" %F\n',
            'Exec=env A="/b" /old/S.AppImage %F\n',
            'Exec=/old/S.AppImage --theme-file "/home/me/t.json" %F\n',
            f'Exec="/usr/bin/firejail" {self.image} %F\n',
            'Exec=solidcraft --theme-file "/home/me/t.json" --new-instance %F\n',
            'Exec=env A=b solidcraft --theme-file "/home/me/t.json" %F\n',
            'Exec=solidcraft "/home/me/part.sc" %F\n',
            'Exec=env A=b solidcraft "/home/me/part.sc" %F\n',
            "Exec=\n",
        )
        for line in lines:
            with self.subTest(line=line):
                edited = plain.replace(here, line)
                self.assertNotEqual(edited, plain)
                entry.write_text(edited)
                self.run_apprun()
                self.assertEqual(entry.read_text(), plain)

    def test_marked_entry_follows_a_moved_appimage(self):
        entry = self.home / ".local/share/applications/io.tangencylabs.solidcraft.desktop"
        self.run_apprun()
        moved = self.tmp / "moved.AppImage"
        shutil.move(self.image, moved)
        self.env["APPIMAGE"] = str(moved)
        self.run_apprun()
        after = entry.read_text()
        self.assertIn(str(moved), after)
        self.assertNotIn(str(self.image), after)
        self.assertIn("X-SolidCraft-Generated=true", after)


if __name__ == "__main__":
    unittest.main()
