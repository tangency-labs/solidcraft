# Updates and privacy

SolidCraft tells you when a newer release is out. It never updates itself without asking, and
the check sends nothing about you or your designs.

## What you see

When a newer stable release exists, a small accent-coloured pill reading **Update to 0.14.0**
(the new version) appears in the title bar next to **Report a bug**. Nothing pops up by itself:
clicking the pill opens a small window with the new version, its release notes and three
choices. In a narrower window the pill shortens to **Update** so the document tabs keep their
room, then to its icon alone.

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

## Choosing a version

**Help ▸ Versions…** lists the published releases, newest first: each version, the day it came
out and the first line of its notes, with **Latest** and **This version** marked. Release
candidates, nightlies and other pre-releases appear only with **Show pre-releases** on, and
**Show older releases** reads further back. Pick a release to see what switching to it does;
nothing changes until you press **Switch to …**.

- **AppImage, Windows installer or portable copy, macOS:** SolidCraft downloads that version's
  package, verifies it against that release's `SHA256SUMS.txt` exactly as **Update now** does,
  and installs it the same way (restart, installer, or the disk image after you quit). Windows
  Installer won't put an older `.msi` over a newer one, so going back on Windows removes the
  installed SolidCraft first and then installs the older version into the same folder. Your
  designs and settings live elsewhere and stay.
- **Flatpak, Snap, `.deb`, `.rpm`:** your package manager owns the copy, so the window shows the
  commands, with Copy: `sudo apt install --allow-downgrades ./…deb`, `sudo dnf downgrade ./…rpm`,
  `sudo snap install --dangerous ./…snap` (the Snap Store has only the newest release; going
  back to it is `sudo snap refresh --amend solidcraft`), or
  `flatpak install --reinstall ./…flatpak` with `flatpak mask io.tangencylabs.solidcraft`. From
  SolidCraft's apt repository, going back also holds the package (`sudo apt-mark hold solidcraft`)
  so `apt upgrade` doesn't undo it. The
  Flatpak has no network access, so it can't list releases: download the `.flatpak` from the
  release page.
- **`.tar.gz`:** download the version's archive and unpack it over your copy.
- **Browser app:** it always runs the newest build of its channel, and there are no copies of
  older versions; the window links the stable, release-candidate and edge channels.
- A copy that a launcher manages, or whose organization sets `UpdateFeedUrl`, lists the releases
  but leaves the switch to the launcher or the organization.

Going back to an older version checks your open designs and the most recent ones. A design saved
in a newer design format than that version reads is named before you switch: the older version
opens it with a warning and leaves out what it doesn't know, and saving it there can lose that.
The warning never stops the switch.

After a switch to anything but the newest release, SolidCraft remembers it: while you run that
version no update is offered, and the Versions window says so, until you choose **Use latest**.
Versions older than this window don't know this, so a switch to one of them also marks the newest
release as skipped (as **Skip this version** does); an even newer release is offered again.

Like the update check, the list is one request to GitHub
(`https://api.github.com/repos/tangency-labs/solidcraft/releases?per_page=30&page=1`), made when
you open the window, with the same User-Agent and nothing else about you.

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

**Update now** then downloads `SHA256SUMS.txt` (and its signature) and the one package from the
release's own `github.com/tangency-labs/solidcraft/releases/download/…` links, with the same
User-Agent. That's all: no version number, no machine or user identifier, no usage data, no cookies. GitHub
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

Builds you compile yourself, the Flatpak and the browser app never check, and Preferences shows
no check controls for them. The browser app updates itself: reload the page to get the latest
version. When the network is unavailable, or the update can't finish downloading in time, the
saved version opens instead, and the download continues for the next reload.

## Managed by a launcher

When a launcher such as the ArtCraft Launcher installed SolidCraft, it also updates it. SolidCraft
notices this in two ways:

- the environment variable `SOLIDCRAFT_MANAGED_BY` is set; its value is the launcher's name, for
  example `ArtCraft Launcher`, and
- the ArtCraft Launcher's `installed.json` (in its per-user data folder, read-only) lists this
  SolidCraft: its recorded path is this executable, this AppImage or `.app`, or the folder this
  executable was unpacked into.

SolidCraft then still checks for a newer release, and the pill and **Check now** work as before, but
the window says **Update available: update SolidCraft in ArtCraft Launcher** and offers only
**Skip this version** and **Remind me later**. There is no **Update now**, **Download** or
AppImage replacement, so the launcher's record of what is installed stays right. Without the
variable or a record, nothing changes. Setting `SOLIDCRAFT_UPDATE_CHECK=0` still turns the checks
off.

## Which file Download gets

Releases attach the main packages under fixed names (see [releasing](https://github.com/tangency-labs/solidcraft/blob/main/docs/releasing.md)),
and SolidCraft picks the one matching how it was installed:

| Installed as | Detected by | Download | How to update |
|---|---|---|---|
| AppImage | `APPIMAGE` is set | `solidcraft-linux-<arch>.AppImage` | Replace the old AppImage with the new one |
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
