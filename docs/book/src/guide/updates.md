# Updates and privacy

SolidCraft tells you when a newer release is out. It never updates itself without asking, and
the check sends nothing about you or your designs.

## What you see

When a newer stable release exists, a small accent-coloured pill reading **Update to 0.14.0**
(the new version) appears in the title bar next to **Report a bug**. Nothing pops up by itself:
clicking the pill opens a small window with the new version, its release notes and three
choices. In a narrower window the pill shortens to **Update** so the document tabs keep their
room, then to its icon alone.

The release notes are written in English. When SolidCraft shows another language and the
release has notes in that language (a release file named `release-notes.<language>.md`, for
example `release-notes.de.md` or `release-notes.pt-BR.md`, then `release-notes.pt.md`), the
window shows those notes instead. The check downloads that file only when the release has it.
Otherwise the window shows the English notes, with a line saying that they are only available
in English.

- **Download** opens the file that fits your installation (see the table below) in your
  browser, or the release page when there isn't one.
- **Skip this version** hides the pill until an even newer release comes out.
- **Remind me later** hides it for three days.

SolidCraft checks every time it starts, so a release that came out since you last opened it shows
up straight away, and again once a day while it stays open.

**Preferences ▸ General ▸ Updates** has **Check for updates automatically** (on by default) and
**Check now**, which checks right away and shows the window even for a version you skipped.

**Help ▸ Check for updates** runs the same check, including from the macOS menu bar. The window
shows progress, offers the installation or download when a newer version exists, or says
**SolidCraft is up to date.** If the check fails, it shows the error instead. Manual checks work
even when automatic checks are turned off; builds that cannot check explain that in the window.

## Updating in one click

Where SolidCraft can replace itself safely, the window also has **Update now**:

| Installed as | Update now does |
|---|---|
| AppImage | Downloads the new AppImage next to the old one, verifies it, renames it over the old file and offers **Restart now**; a file named like a release (`solidcraft-<version>-linux-<arch>.AppImage`) takes the new release's name, so tools such as Gearlever keep finding its update data, and any other name is kept |
| Windows installer (`.msi`) | **Install (closes SolidCraft)**: downloads and verifies the `.msi`, closes SolidCraft (asking about unsaved designs first) and starts the installer |
| Windows portable `.zip` or `.exe` | Downloads and verifies the package, swaps in the new `solidcraft.exe` (and `solidcraft-cli.exe`) and offers **Restart now**; the old file is removed at the next start |
| macOS | **Download and open**: downloads and verifies the `.dmg` and opens it; quit SolidCraft, then drag the new SolidCraft to Applications to replace the old copy (macOS won't replace an app that is running) |
| Flatpak, Snap, `.deb`, `.rpm`, `.tar.gz` | Nothing: your package manager updates these (the window shows the command), or you unpack the new archive |

Every download is verified before anything changes: its SHA-256 must match the release's
`SHA256SUMS.txt`, fetched over HTTPS from the same release, and, once the project signs its
releases, that list must carry a valid signature by SolidCraft's release key that names the
release (see [releasing](https://github.com/tangency-labs/solidcraft/blob/main/docs/releasing.md#update-signing)).
A download that doesn't verify is deleted and the installed copy is left as it was; **Download**
still gets the package for a manual install. On macOS SolidCraft opens the disk image rather than
replacing the app itself: you drag the new app to Applications, as you did the first time. The
app and the disk image are signed with a Developer ID and notarized by Apple, so macOS opens the
new copy without a warning.

Update now needs write access to the installed file: an AppImage in a folder you can't write to
fails with a message, and **Download** is the way to update it.

### Programs that keep running after SolidCraft closes

Some SolidCraft programs don't belong to the window: the MCP server an AI app keeps running
(`solidcraft-cli mcp`), a command-line run (`solidcraft-cli run`, `exec`, ...) and, on macOS, the
Quick Look extensions Finder uses for design icons and previews. While one of them runs from the
installation, an updater can't replace it: SolidCraft's own, the ArtCraft Launcher, or a new app
dragged from the disk image.

So when you quit the last SolidCraft window:

- the Quick Look extensions are ended. They hold nothing, and macOS starts them again the next
  time Finder needs one;
- when an update is waiting (SolidCraft has found a newer version, including for a copy the
  ArtCraft Launcher manages, or one is ready to install), the MCP servers waiting for their next
  call are asked to stop, and each one stops only if it still has nothing to lose. AI apps start
  them again when they next need them. A program at work is never stopped without asking: an MCP
  server answering a call, or holding a design it hasn't saved or a render still running; a
  command-line run; or an MCP server serving over `--http`, which no AI app starts again. The
  window asks whether to **End them and quit** or **Leave them running**;
- without a known update, the MCP servers are left to the AI apps that use them.

Nothing is ended while another SolidCraft window is open, when the system shuts down, or for a
copy that its package manager or an AppImage updates. With **Check for updates automatically**
turned off, SolidCraft doesn't know of an update until you check, so only the Quick Look
extensions are ended. Before the update, the one-click update also closes these programs; one
at work is listed in the Update window, and **Close them and update** ends it.

### Windows: the installer fails with error 1603

Error 1603 is Windows Installer's general failure code, so it has several possible causes. One of
them is an AI app that uses SolidCraft over [MCP](https://github.com/tangency-labs/solidcraft/blob/main/docs/mcp.md):
it keeps `solidcraft-cli.exe mcp` running, one for each open session. Windows Installer can't
overwrite a program that is running, so the update fails and the old version stays installed
([#30745](https://github.com/tangency-labs/solidcraft/issues/30745)).

1. Save your designs, including any an AI app is working on without a SolidCraft window: ask it
   to save them. A headless MCP session loses its design when its process ends.
2. Quit every AI app that has SolidCraft's MCP server open.
3. Open Task Manager's **Details** tab and end any `solidcraft-cli.exe` that is still there. To
   find the `solidcraft.exe` processes it started, right-click a column heading, choose
   **Select columns**, turn on **Command line**, and end those whose command line has `--cli`.
4. Install the update: run **Update now** again from SolidCraft, or run the downloaded `.msi`.
5. Open the AI app again.

If it still fails, run the downloaded `.msi` from a terminal with a log, for example
`msiexec /i solidcraft-windows-x64.msi /l*v install.log`, and attach `install.log` to a bug
report.

## Updating from 0.11 to 0.14

SolidCraft 0.11.0 to 0.14.0 only accept packages from the project's old GitHub address. Since
the repository moved to `github.com/tangency-labs/solidcraft`, every release names the new address,
so these versions see that a newer release is out but find no package in it: **Update now** can't
install it, and **Download** opens the release page.

Download 0.15.0 or later once yourself, from the release page or the
[download links](https://github.com/tangency-labs/solidcraft#download), and install it over the old
version as you first installed it. From 0.15.0 on, SolidCraft accepts either address, and
**Update now** works again. Package managers (Flatpak, Snap, WinGet, `.deb`, `.rpm`) aren't
affected.

## What is sent

One HTTPS request each time SolidCraft starts, and once a day while it stays open:

```text
GET https://api.github.com/repos/tangency-labs/solidcraft/releases/latest
User-Agent: SolidCraft-update-check
Accept: application/vnd.github+json
X-GitHub-Api-Version: 2022-11-28
```

When SolidCraft shows a language other than English and the release has notes in that language,
the check also downloads that one notes file from the release's own
`github.com/tangency-labs/solidcraft/releases/download/…` link, with the same User-Agent. The
name of that file shows GitHub which language the notes are in. **Update now** then downloads
`SHA256SUMS.txt` (and its signature) and the one package from the same kind of link, with the
same User-Agent. That's all: no version number, no machine or user identifier, no usage data, no cookies. GitHub
sees the request like any other visit to the API (your IP address, the time); see
[GitHub's privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).
SolidCraft compares the answer with its own version on your computer.

- Offline, or GitHub doesn't answer within 15 seconds: nothing is shown, and the check is tried
  again an hour later (or at the next start, whichever comes first).
- GitHub's rate limit for anonymous requests (60 an hour per address) is respected: when GitHub
  says to wait, SolidCraft waits that long, Check now and the check at start included.
- Update checks and downloads use environment proxies such as `HTTPS_PROXY` and `NO_PROXY` first.
  Windows also reads the HKCU system proxy, and macOS reads the system HTTP/HTTPS proxy; the proxy
  address is never logged. Linux users, and anyone using SOCKS or a PAC/WPAD script, should set
  the proxy in the environment.
- An administrator can set the hours between checks while SolidCraft stays open with the policy
  `UpdateCheckInterval`, 1 to 168 ([Managed deployment](managed-deployment.md)). The check at
  start stays. SolidCraft 0.54 or later.
- Turning off **Check for updates automatically** stops the checks; only **Check now** asks.
- Setting the environment variable `SOLIDCRAFT_UPDATE_CHECK=0` turns all checks off, for
  example on managed machines.
- On Windows an organization can turn the checks off, or keep them on, for everyone with a
  policy: see [Managing SolidCraft in an organization](managed-deployment.md).
- An organization can also point the checks, and the packages **Update now** downloads, at its
  own server with the policy `UpdateFeedUrl` (SolidCraft 0.54 or later): an https address that
  answers in the shape of GitHub's `releases/latest` (the minimal JSON is in
  [Your own update feed](managed-deployment.md#your-own-update-feed)). Then the request above
  goes to that address instead of GitHub, with the same `User-Agent`. Packages are still
  verified against the `SHA256SUMS.txt` of the same answer. When the feed fails, that check fails
  (the log says so) and tries again at the next check; GitHub is never asked.

Plugins that name a GitHub repository are checked on their own timer, at start and once a day: one
request for each such plugin, 20 at most, asking GitHub for that repository's latest release
(see [Plugins](https://github.com/tangency-labs/solidcraft/blob/main/docs/plugins.md)). The policy
`UpdateCheckInterval` does not change it: with 168 the app's checks are weekly and the plugin
checks stay daily. The switches above turn these checks off too. The browser app and the Mac App
Store build skip them; builds you compile yourself and the Flatpak can still run them.

For SolidCraft itself, builds you compile yourself, the Flatpak and the browser app never check,
and Preferences shows no check controls for them. The browser app updates itself: reload the page to get the latest
version. When the network is unavailable, or the update can't finish downloading in time, the
saved version opens instead, and the download continues for the next reload.

## Managed by a launcher

When a launcher such as the ArtCraft Launcher installed SolidCraft, it also updates it. SolidCraft
notices this in two ways:

- the environment variable `SOLIDCRAFT_MANAGED_BY` is set; its value is the launcher's name, for
  example `ArtCraft Launcher`, and
- the ArtCraft Launcher's `installed.json` (in its per-user data folder) lists this
  SolidCraft: its recorded path is this executable, this AppImage or `.app`, or the folder this
  executable was unpacked into.

SolidCraft then still checks for a newer release, and the pill and **Check now** work as before.
For a copy the launcher installed as a Windows installer, a `.app`, or an unpacked tarball, the
window says **Update available: update SolidCraft in ArtCraft Launcher** and offers only
**Skip this version** and **Remind me later**: the launcher does the update.

An AppImage the launcher installed is updated from the window like any other AppImage
(**Update now**). The launcher's record follows the update: SolidCraft's entry takes the new
version and the new file name, and the desktop entry's `Exec=` line is pointed at the new file. Only
SolidCraft's entry and those lines change; the rest of the record is kept. The launcher can still
update SolidCraft too. Without the variable or a record, nothing changes. Setting
`SOLIDCRAFT_UPDATE_CHECK=0` still turns the checks off.

## Which file Download gets

Releases attach the main packages under fixed names (see [releasing](https://github.com/tangency-labs/solidcraft/blob/main/docs/releasing.md)),
and SolidCraft picks the one matching how it was installed:

| Installed as | Detected by | Download | How to update |
|---|---|---|---|
| AppImage | `APPIMAGE` is set | `solidcraft-linux-<arch>.AppImage` | Replace the old AppImage with the new one (**Update now**) |
| Flatpak | `FLATPAK_ID` is set | doesn't check (see below) | `flatpak update io.tangencylabs.solidcraft` |
| Snap from the Snap Store | `SNAP` is set | release page | `sudo snap refresh solidcraft` (snapd also refreshes by itself) |
| Snap from a downloaded file | `SNAP_REVISION` starts with `x` | `solidcraft-linux-<arch>.snap` | `sudo snap install --dangerous ./solidcraft-linux-<arch>.snap` |
| `.deb` from the [apt repository](getting-started.md#linux-apt-repository) | under `/usr`, dpkg knows `solidcraft`, and `/etc/apt/sources.list.d/solidcraft.list` (or `solidcraft.sources`) exists | release page | `sudo apt update && sudo apt upgrade` |
| `.deb` | under `/usr`, dpkg knows `solidcraft` | `solidcraft-linux-<arch>.deb` | `sudo apt install ./solidcraft-linux-<arch>.deb` |
| `.rpm` | under `/usr`, an rpm database exists | `solidcraft-linux-<arch>.rpm` | `sudo dnf install ./solidcraft-linux-<arch>.rpm` |
| `.tar.gz` | anywhere else on Linux | `solidcraft-<version>-linux-<arch>.tar.gz` | Unpack over the old copy |
| Windows installer | under Program Files, or in the folder the installer recorded (an install just for you is updated just for you, with no administrator) | `solidcraft-windows-<arch>.msi` | Run the installer |
| Windows portable | `solidcraft-cli.exe` beside it | `solidcraft-windows-<arch>-portable.zip` | Unzip over the old copy |
| Windows `.exe` | anywhere else on Windows | `solidcraft-windows-<arch>-portable.zip` (its `solidcraft.exe`; `SolidCraft-<version>-windows-x64.exe` for releases without the zip) | Replace the old `.exe` with the zip's `solidcraft.exe` |
| macOS | inside `SolidCraft.app` | `solidcraft-macos-<arch>.dmg` | Quit SolidCraft, then drag the new app to Applications |

On macOS, SolidCraft 0.56 and older update from `solidcraft-macos-universal.dmg`, which runs on
both kinds of Mac. Releases still publish it beside the two new disk images for now, so those
versions keep updating in one click.

Releases from 0.58.0 on no longer attach the raw `SolidCraft-<version>-windows-x64.exe`. A
standalone `.exe` of SolidCraft 0.53 or older looks only for that file, so its Download button
opens the release page: download the `.msi` or the portable zip once by hand, and later versions
update themselves.

The window shows the command for Snap, `.deb` and `.rpm` installations, with a Copy button.
With SolidCraft's [apt repository](getting-started.md#linux-apt-repository) added, a `.deb`
installation also updates with `sudo apt update && sudo apt upgrade`. The
Flatpak has no network permission and Flatpak itself (or your software center) offers its
updates, so it never checks. Release builds compare versions as [semver](https://semver.org): a nightly build counts
as the release it was built after, so it's offered only a newer stable release, and release
candidates are offered their final release.
