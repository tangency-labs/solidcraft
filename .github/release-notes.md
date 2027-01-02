SolidCraft is open-source parametric 3D CAD in Rust: sketch, constrain, extrude, and change a
parameter to watch the timeline rebuild. [Documentation](https://docs.solidcraft.io/)
· [try it in the browser](https://solidcraft.io/app) ·
[contributing](https://github.com/tangency-labs/solidcraft/blob/main/CONTRIBUTING.md) ·
[issues](https://github.com/tangency-labs/solidcraft/issues). AI agents can model with it over MCP:
`solidcraft-cli mcp` ([how](https://docs.solidcraft.io/guide/mcp.html)).

**What's new** in SolidCraft {version} is listed below, and the
[roadmap detail](https://github.com/tangency-labs/solidcraft/blob/main/docs/roadmap-detail.md#known-limitations) lists
the known limitations. Designs from every earlier version open in this one.

<details>
<summary>Download and installation, compatibility and migration</summary>

**New app ID.** The app ID is now `io.tangencylabs.solidcraft` (it was `ai.storyteller.solidcraft`): `flatpak update` offers to replace the old app, the
`.deb`, `.rpm` and AppImage remove the old menu entry, and settings stay. On macOS the bundle ID
changed too, so macOS asks once more for the permissions it had granted.

**Old names.** The zip container is the default save format. Want plain JSON? Use
**File ▸ Save As JSON…** or `--save design.json`. Designs saved by earlier versions, including
`.solvecraft` files, still open; the `solvecraft-cli` command, `SOLVECRAFT_*` variables and the
`.solvecraft` file association are gone. Details:
[compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md).

Documentation, the browser app and the Flatpak feed use the SolidCraft project Pages URLs.

**Which file?**
- **Windows:** install the `.msi`, or unzip the `-portable.zip` and run `solidcraft.exe`
  (x64, x86 and arm64). IT admins: `solidcraft-{version}-windows-policy-templates.zip`
  holds the Intune and Group Policy templates ([Managing SolidCraft in an organization](https://github.com/tangency-labs/solidcraft/blob/main/docs/book/src/guide/managed-deployment.md)).
- **macOS 11+**: open the `.dmg` for your Mac (`-macos-aarch64` for Apple silicon, `-macos-x86_64` for
  Intel) and drag `SolidCraft.app` onto Applications. The CLI is in `solidcraft-cli-{version}-macos-<arch>.zip`.
  `-macos-universal.dmg` runs on both and is there for SolidCraft 0.56 and older to update from.
- **Linux** (x86_64 and aarch64, glibc 2.35+): the `.AppImage` (`chmod +x`, then run it), the
  `.deb` or `.rpm`, the `.flatpak` (`flatpak install --user <file>`), or the `.tar.gz`.
  For Snap, download `solidcraft-{version}-linux-x86_64.snap` or `solidcraft-{version}-linux-aarch64.snap`
  and run `sudo snap install --dangerous ./<file>` with that filename. Local Snap installs do not
  update automatically ([installation instructions](https://docs.solidcraft.io/guide/getting-started.html#linux-snap)).
- **FreeBSD:** `tar -xzf solidcraft-{version}-freebsd-x86_64.tar.gz --strip-components 1 -C /usr/local`.
- **Web:** `solidcraft-web-{version}.zip` is a static site to host yourself.
- `SHA256SUMS.txt`: `sha256sum -c SHA256SUMS.txt --ignore-missing`.
- Files without a version in the name (`solidcraft-windows-x64.msi`, `solidcraft-linux-x86_64.AppImage`, …)
  are the same packages under fixed names, for download links that always fetch the latest release.

For Flatpak feed installation and updates, add Flathub for the required runtime before
installing SolidCraft; keep both remotes in the same user installation:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists solidcraft https://docs.solidcraft.io/flatpak/solidcraft.flatpakrepo
flatpak install --user solidcraft io.tangencylabs.solidcraft
flatpak run io.tangencylabs.solidcraft
```

A remote added from the old `bherbruck.github.io` address no longer finds updates: run
`flatpak remote-modify --user --url=https://docs.solidcraft.io/flatpak/repo/ solidcraft`, then
`flatpak update --user`.

Flatpak installs under the old ID `ai.storyteller.solidcraft`: `flatpak update --user` offers to replace it with `io.tangencylabs.solidcraft`, and settings move along.

Single-file `.flatpak` bundles include the runtime repository address; missing runtimes
still need an internet connection. [Linux installation details](https://docs.solidcraft.io/guide/getting-started.html#linux-flatpak).

The builds aren't signed yet. On macOS, right-click `SolidCraft.app` in Applications and choose
**Open** the first time (or run `xattr -dr com.apple.quarantine /Applications/SolidCraft.app`).
On Windows, SmartScreen may say "Windows protected your PC": **More info**, then **Run anyway**.
Windows 11's Smart App Control has no **Run anyway**: if it blocks SolidCraft, use the
[web app](https://solidcraft.io/app).
Licences are built in (Help ▸ About ▸ Licences, `solidcraft-cli licences`); the packages also
install `THIRD-PARTY-LICENSES.txt`.

</details>
