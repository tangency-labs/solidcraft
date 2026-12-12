# Downloads

Every platform and package. The links point at the latest release.

- **Windows:** download and run the [installer][windows-msi].
  Also for [ARM64][windows-arm64-msi] and [32-bit][windows-x86-msi] PCs, or as a
  [portable zip][windows-portable] that runs without installing.
- **macOS:** open the disk image for [Apple silicon][macos-dmg] or [Intel][macos-intel-dmg] Macs
  and drag SolidCraft into Applications.
- **Linux:** download the [AppImage][linux-appimage], allow it to run as a program and open it.
  Or install the [.deb][linux-deb] (Ubuntu, Debian, Mint) or [.rpm][linux-rpm] (Fedora,
  openSUSE), or use [Flatpak](https://docs.solidcraft.io/guide/getting-started.html#linux-flatpak).
  On Debian and Ubuntu, the [apt repository](https://docs.solidcraft.io/guide/getting-started.html#linux-apt-repository)
  installs SolidCraft and keeps it updated with `sudo apt update && sudo apt upgrade`.
  With Snap: download the [.snap file][linux-snap] (ARM64: [.snap file][linux-arm64-snap]) and follow the
  [local installation instructions](https://docs.solidcraft.io/guide/getting-started.html#linux-snap).
  For ARM64: [AppImage][linux-arm64-appimage], [.deb][linux-arm64-deb], [.rpm][linux-arm64-rpm].
  On Arch Linux: `sudo pacman -U` the [package][linux-arch] (ARM64: [package][linux-arm64-arch]).
- **Web:** [try it in your browser][web-app], no install. This is the latest release. To try
  what is coming, there are two more builds: the [release candidate][web-rc] (the newest
  `-rc` pre-release) and the [edge build][web-edge] (the current `main`, rebuilt on every
  change). Both can break, and a design saved in them may not open in the release, so keep a copy
  of anything you care about. Each keeps its own designs and settings, apart from the release's.


## Code signing

Windows releases will be code signed through the SignPath Foundation: free code signing provided by
[SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/). This is being set up; until it's live, the note
below applies. macOS releases are signed with an Apple Developer ID and notarized by Apple (the app
and the disk image carry the notarization ticket), so they open normally.

The Windows downloads aren't signed yet. If SmartScreen warns you, choose **More info**, then
**Run anyway**.

Smart App Control on Windows 11 is different: it can block unsigned apps outright, with no
**Run anyway** and no exception for a single app. If it blocks SolidCraft, installer or portable
zip, use the [web app][web-app] until the Windows files are signed.

**On SolidCraft 0.11 to 0.14?** Its **Update now** can't install 0.15.0 or later, because the
releases moved to a new address. Download the new version once from the links above; after that,
updating from inside SolidCraft works again ([details](https://docs.solidcraft.io/guide/updates.html#updating-from-011-to-014)).

Older versions, checksums and other formats are on the [releases page](https://github.com/tangency-labs/solidcraft/releases).
Install details, upgrading from earlier builds and building from source are in

[Getting started](https://docs.solidcraft.io/guide/getting-started.html).

[windows-msi]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-windows-x64.msi
[windows-arm64-msi]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-windows-arm64.msi
[windows-x86-msi]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-windows-x86.msi
[windows-portable]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-windows-x64-portable.zip
[macos-dmg]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-macos-aarch64.dmg
[macos-intel-dmg]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-macos-x86_64.dmg
[linux-appimage]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.AppImage
[linux-deb]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.deb
[linux-rpm]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.rpm
[linux-arm64-appimage]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.AppImage
[linux-arm64-deb]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.deb
[linux-arm64-rpm]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.rpm
[linux-snap]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.snap
[linux-arch]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.pkg.tar.zst
[linux-arm64-arch]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.pkg.tar.zst
[linux-arm64-snap]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.snap
[web-app]: https://solidcraft.io/app
[web-rc]: https://docs.solidcraft.io/app-rc/
[web-edge]: https://docs.solidcraft.io/app-edge/