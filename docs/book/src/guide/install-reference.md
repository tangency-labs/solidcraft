# Installing and hosting reference

This page holds the details left out of [Getting started](getting-started.md): installer options,
upgrade notes for each system, the web app's builds and links, self-hosting and browser quirks.

## Windows

An update keeps the choice: the installer, and SolidCraft's own **Install** button, update an
install for all users for all users and an install just for you just for you. Both can be on one
computer; each is updated and uninstalled on its own, and while both are there your own
`.sc` files and `solidcraft://` links open the copy installed just for you.

Silent installs, for scripts and deployment tools:

```bat
:: For all users (run as administrator), as before
msiexec /i solidcraft-windows-x64.msi /qn
:: Just for me, no administrator
msiexec /i solidcraft-windows-x64.msi ALLUSERS=2 MSIINSTALLPERUSER=1 /qn
:: Uninstall an install just for me
msiexec /x solidcraft-windows-x64.msi ALLUSERS=2 MSIINSTALLPERUSER=1 /qn
```

A silent update of an install just for you needs the same two properties. Without them a silent
install is for all users, as it always was. One version can be installed only one way for a
given person: to switch, uninstall it first, or install a newer version the other way. Windows
Server lets only administrators run installers unless the `DisableMsi` policy allows it, so there
"just for me" needs that policy set to 0.

## macOS

From a terminal, remove the quarantine flag from a copy macOS blocks, instead of using
**Open Anyway**:

```sh
xattr -dr com.apple.quarantine /Applications/SolidCraft.app
```

When updating from a build released under the previous product name, follow the
[macOS upgrade notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md#package-ids) for in-place replacement and permission prompts.

Tip: For command line convenience, symlink the executable to your `usr/local/bin`, or other location in your `PATH`.

```
sudo ln -s /Applications/SolidCraft.app/Contents/MacOS/SolidCraft /usr/local/bin/SolidCraft
sudo ln -s /Applications/SolidCraft.app/Contents/MacOS/solidcraft-cli /usr/local/bin/solidcraft-cli
```
`SolidCraft` and `solidcraft-cli` will now work natively in the terminal.

## Linux AppImage

The first time you open the AppImage it adds a menu entry and icons under `~/.local/share`
(`applications/io.tangencylabs.solidcraft.desktop`, `icons/hicolor`), so the desktop shows the
right name and icon. It adds nothing if [appimaged](https://github.com/probonopd/go-appimage)
already made an entry for the file, or if a launcher such as Gear Lever or AppImageLauncher
started it (and removes the entry SolidCraft added before). To
turn it off for good, create an empty file `~/.local/share/solidcraft/no-desktop-integration`, or
start the AppImage with `SOLIDCRAFT_NO_DESKTOP_INTEGRATION=1`.

It also tells the desktop how to get a design's [preview picture](#previews-of-designs-in-linux-file-managers)
(`mime/packages/io.tangencylabs.solidcraft.xml` and `thumbnailers/io.tangencylabs.solidcraft.thumbnailer`
in the same folder).

If the AppImage doesn't start and prints a FUSE message followed by `execv error: No such file
or directory`, AppImageLauncher 2.x is intercepting it: it can't start AppImages built on the
static runtime, as SolidCraft's is. Update AppImageLauncher to 3.0 (so far only published as
betas; 3.0.0-beta-3 or newer works), or remove it.

If Open, Import and Save As show no file window and the status line says that none can open, install
`zenity`, or `xdg-desktop-portal` with the part for your desktop (such as `xdg-desktop-portal-gtk`).

## Previews of designs in Linux file managers

File managers show the picture a save keeps in a `.sc`, `.scprt` or `.scasm` design. The `.deb` and
`.rpm` packages set this up for GNOME, KDE Plasma 6 and Xfce, and the AppImage sets it up when you first
open it. Restart the file manager if it was open during the install.

- In KDE's Dolphin, previews must be on (`F12`). If you have changed the list under Configure Dolphin ›
  Interface › Previews before, tick "SolidCraft design" there.
- GNOME makes previews in a sandbox that can't reach an AppImage: install the `.deb` or `.rpm` package.
- The Flatpak and Snap packages can't add previews to the desktop.

## Linux apt repository

A `.deb` you installed by hand is the same package: after these steps apt updates it.

`stable` carries the releases. For the pre-releases as well, before they become a release, use
`beta` in place of `stable` in `/etc/apt/sources.list.d/solidcraft.list`; `beta` also gets every
release, so it never falls behind. Earlier versions stay in the repository:
`apt list -a solidcraft` lists them and `sudo apt install solidcraft=<version>` installs one.

The repository is signed with the key `351D F6E7 4FC0 7720 4207 6E3C FD26 3F95 FCB8 C01A`
(`gpg --show-keys /usr/share/keyrings/solidcraft.gpg` shows it). To remove the repository:
`sudo rm /etc/apt/sources.list.d/solidcraft.list /usr/share/keyrings/solidcraft.gpg`.

## Linux Flatpak

A SolidCraft remote added before the project moved to `docs.solidcraft.io` (from
`bherbruck.github.io`) no longer finds updates. Point it at the new address, then update:
`flatpak remote-modify --user --url=https://docs.solidcraft.io/flatpak/repo/ solidcraft` and
`flatpak update --user`.

Earlier releases used the application ID `ai.storyteller.solidcraft`. If you installed that from the SolidCraft remote,
`flatpak update --user` reports it as end-of-life and offers to replace it with
`io.tangencylabs.solidcraft`; accept, and your settings and autosaves move with it. If you
installed a `.flatpak` bundle, install the new bundle, launch it once (it copies your settings),
then run `flatpak uninstall --user ai.storyteller.solidcraft` (see the
[compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md#linux-app-id)).

Alternatively, download the release's `.flatpak` file for your architecture and run
`flatpak install --user ./solidcraft-VERSION-linux-ARCH.flatpak`. The bundle supplies the
Flathub runtime repository address; installation still needs internet access to fetch any
missing runtime. Launch with `flatpak run io.tangencylabs.solidcraft`, rather than looking for
a host `solidcraft` binary. Files chosen through Open/Save use the desktop file-chooser portal;
command-line paths outside Documents may need a specific additional filesystem permission.

## Linux Snap

`--dangerous` is required for a local package without a Snap Store signature. These installs
do not update automatically. Check the [releases page](https://github.com/tangency-labs/solidcraft/releases)
for newer packages.

After installation:

```sh
solidcraft                # or open SolidCraft from the app menu
solidcraft.cli --version  # the CLI, for scripts and `solidcraft.cli mcp`
```

The snap can open designs in your home folder (not hidden folders) and, through the file
chooser, anywhere else. For USB drives and other mounted disks, run
`sudo snap connect solidcraft:removable-media` once.

## Web app

`?sample` opens the sample part, and `?webgl` forces WebGL2 where WebGPU is missing or misbehaves;
the browser remembers it until `?webgpu`, and an app installed from Chrome or Edge starts with it
too. Designs are saved in the browser's private file storage, which needs HTTPS or localhost.

The web app at `/app/` is always the latest release. Two more builds are there to try early:
the [release candidate](../app-rc/) (the newest `-rc` pre-release; a page saying so appears
until the first one is out) and the [edge build](../app-edge/) (the current `main`, rebuilt on
every change). **Both can break, and a design saved in them may not open in the release.** Each
keeps its designs, settings and recovery copies apart from the release's, so trying one never
changes what the release sees, and nothing is copied between them: to move a design, save it to
a file in one and open the file in the other. Search engines are told to skip both.

After the first visit the web app works offline: the browser keeps a copy of it. Online, each
launch gets the latest published build (the browser downloads it once when it changes); offline,
when the network doesn't answer within a few seconds, or when a new build can't be downloaded
whole, the kept copy starts (and the download carries on for the next launch).

Browsers that can install web apps add **Install app…** to the File menu: it installs SolidCraft
as an app with its own window and launcher icon, working offline like the page. In Chrome, Edge
and other Chromium browsers it shows the browser's install prompt, and once SolidCraft is
installed the item is gone. Safari has no such prompt, so the item shows its steps instead:
Share › Add to Home Screen on iPhone and iPad, File › Add to Dock on a Mac (Safari 17 or later).

To build it yourself:

```sh
rustup target add wasm32-unknown-unknown
cd apps/solidcraft-web && trunk serve --release --no-autoreload
```

Offline use needs `--no-autoreload`: Trunk's live reload changes the page as it serves it, so it
no longer matches the build the browser would keep. Debug builds (`trunk serve`) never keep a copy.

### Design links and embeds

Use `?open=<encoded HTTPS URL>` to open a hosted `.sc` design as an unsaved
copy, including its history, constraints, and joints. Encode the URL with
`encodeURIComponent` when it contains query parameters. The host must allow CORS
requests from the app's origin. Downloads, including redirected URLs, must use HTTPS
or stay on the app's own origin, and fit within the File > Open design size limit.
Failed downloads and invalid designs show an error and leave the empty design.

For self-hosting, `?open=/dutchman/jobs/abc/part.sc` resolves against the
page's origin, using its scheme and port, including plain HTTP on a LAN. A full URL
on that same origin is also accepted; other absolute URLs still require HTTPS.
For example, expose a reverse-proxy service in Compose, routing `/` to
`solidcraft:8080` and `/dutchman/` to a converter service. The converter can link to
`/?open=/dutchman/jobs/abc/part.sc` without a separate origin or CORS setup.
Paths must start with one `/`; protocol-relative paths (`//`), backslashes, control
characters, and decoded `..` segments are refused. Redirects must end at HTTPS or
the page's own origin. Embed mode and **Open in SolidCraft** preserve the path.

Add `embed` to show the viewport, timeline, browser tree, and joint controls without
the ribbon, file menus, or start page:

```html
<iframe src="https://docs.solidcraft.io/app/?embed&open=https://example.org/arm.sc"
        width="960" height="540" title="Arm design"></iframe>
```

Click into the frame and the viewing shortcuts work as in the full app: V shows or hides
what is selected, and the view, zoom, fit, selection, and Measure keys and Esc do their usual
job. Keys that change the design, open or save files, or open Preferences do nothing.

Embedded designs do not save designs, preferences, or recovery copies to browser
storage and do not ask before unloading. **Open in SolidCraft** opens the same link
in the full app in a new tab. `?embed` without `open` keeps the normal app layout.

Use `embed=editor` instead for a page that keeps the designs itself and has people model in
the frame. It needs no `open`:

```html
<iframe src="https://docs.solidcraft.io/app/?embed=editor"
        width="1280" height="800" title="Modelling"></iframe>
```

The ribbon, browser tree, timeline and properties stay; the application bar and start page
do not. Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+W and Ctrl+, do nothing there, because those belong to
the page; Ctrl+Z and Ctrl+Y still undo and redo. As with `embed`, nothing is kept in browser
storage: the page moves the design in and out with the `document.export` and
`document.import` control methods.

### Self-hosting with Docker

The web app is also a container image, `ghcr.io/tangency-labs/solidcraft-web`, for Linux on x86_64
and ARM64: `latest` is the latest release, `0.14.0` or `0.14` a release, `edge` the newest `main`.
It serves the app with nginx on port 8080 and keeps nothing on the server: designs stay in each
visitor's browser.

```sh
docker run -d --name solidcraft -p 8080:8080 --restart unless-stopped ghcr.io/tangency-labs/solidcraft-web:latest
```

Or with Docker Compose, using
[`packaging/docker/compose.yaml`](https://github.com/tangency-labs/solidcraft/blob/main/packaging/docker/compose.yaml)
(`SOLIDCRAFT_PORT` picks another port):

```sh
docker compose -f packaging/docker/compose.yaml up -d      # start
docker compose -f packaging/docker/compose.yaml pull && docker compose -f packaging/docker/compose.yaml up -d   # update
docker compose -f packaging/docker/compose.yaml up -d --build   # build the image from your checkout instead
```

Then open `http://localhost:8080/`. On another machine the browser only saves designs over HTTPS,
so put a reverse proxy with a certificate in front (Caddy, Traefik, nginx); the app works under
any URL path, such as `https://example.com/cad/`. To build the image without Compose, from the
repository root: `docker build -f packaging/docker/Dockerfile -t solidcraft-web .`

### 3D mouse in the browser

The web app reads a 3Dconnexion SpaceMouse or SpaceNavigator through the browser's Gamepad API,
with the same switch and speed in Preferences › Navigation as the desktop app. Edge and Chrome
read the device as it is. A browser shows a gamepad to a page only once it has been moved there,
so if nothing happens at first, push the cap firmly once. 3DxWare also turns the cap into
mouse-wheel zoom in browsers; while the cap moves, the web app ignores the wheel and reads the
cap itself. Before the browser shows the cap to the page, that zoom still gets through, so the
first push after opening the page may zoom a little.

Firefox doesn't list 3D mice ([Mozilla bug 1226575](https://bugzilla.mozilla.org/show_bug.cgi?id=1226575)).
On Windows it does list 3DxWare's virtual joystick, which can carry the cap instead. Save this
as `%APPDATA%\3Dconnexion\3DxWare\Cfg\Firefox.xml`, then restart Firefox (and 3DxWare, if the cap
still only zooms). It changes Firefox only: there 3DxWare sends the cap's six axes to the
joystick instead of the mouse wheel. Delete the file to undo it.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<AppCfg Default="false" xmlns="" CfgFormatVersion="1.3" ThisFileVersion="1.1">
  <AppInfo>
    <Signature>
      <Name>STR_FIREFOX</Name>
      <ExecutableName>FIREFOX.EXE</ExecutableName>
      <Transport>KMJ</Transport>
    </Signature>
    <Options/>
  </AppInfo>
  <CfgProperties>
    <ID>ID_STR_FIREFOX</ID>
    <Name>STR_FIREFOX</Name>
    <InheritsFromID>ID_STR_FIREFOX</InheritsFromID>
  </CfgProperties>
  <Devices>
    <Device>
      <ID>ID_Standard_3D_Mouse</ID>
      <AxisBank>
        <Name>STR_DEFAULT_BANK</Name>
        <ID>Default</ID>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_X</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_X</ActionID></Output></Axis>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Y</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_Y</ActionID></Output></Axis>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Z</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_Z</ActionID></Output></Axis>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rx</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_Rx</ActionID></Output></Axis>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Ry</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_Ry</ActionID></Output></Axis>
        <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rz</ActionID><Min>-512</Min><Max>511</Max><Deadband>0</Deadband></Input><Output><ActionID>HIDJoystick_Rz</ActionID></Output></Axis>
      </AxisBank>
    </Device>
  </Devices>
</AppCfg>
```

### Shift+right-click in Firefox

In Firefox, holding Shift while you right-click opens Firefox's own menu (Save Image As…,
Inspect and so on), and a web page can't stop it. SolidCraft opens no menu of its own under
Firefox's, and says on the status line that the browser took the click. On Linux, SolidCraft
doesn't see the click at all: the face isn't selected either. Chrome, Edge and the desktop app
aren't affected.

The gestures this blocks in Firefox, and what to use instead:

- **Shift+right drag** to snap to the nearest standard or diagonal view (every preset): click an
  axis on the axis view, or drag the axis view with Shift held, which snaps the same way.
- **Shift+right drag** to pan with **Tinkercad (Right orbit, Shift pan)**: middle drag pans too.
- **Shift+right drag** to zoom with **OpenSCAD (Left-drag orbit)**: Shift+middle drag or the wheel zooms too.
- **Shift+Alt+right drag** to zoom with **Alias (Shift+Alt mouse navigation)**: the wheel zooms too.

To have Firefox pass Shift+right-click to the page, open `about:config`, search for
`dom.event.contextmenu.shift_suppresses_event` and set it to `false`. It takes effect at once,
without a restart. It applies to every website, though: Shift+right-click will no longer get
past pages that block right-click. Firefox Sync doesn't copy it, so set it on each computer.
Setting it back to `true` undoes it.

## Name and compatibility

The desktop executable is `solidcraft`, the CLI is `solidcraft-cli`, and designs are saved as
`.sc` (`.solidcraft` designs from earlier releases still open, and Save keeps their name). Designs, settings and setups from builds released under the previous product name keep
working (see the [compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md)).

SolidCraft was renamed from an earlier working name, and that name is gone: the `solidcraft`
and `solidcraft-cli` programs, `.sc` designs, `SOLIDCRAFT_*` environment variables, settings
folders and the `solidcraft` MCP server all use the current name. Designs saved by earlier
builds still open, whatever their file extension. Every compatibility shim is listed in the
[compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md).

Use the SolidCraft documentation and web-app URLs. GitHub redirects links to the renamed
repository; old-name Pages and Flatpak URLs are not maintained as permanent aliases.
