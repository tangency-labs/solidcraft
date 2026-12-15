# Getting started

The desktop executable is `solidcraft`, the CLI is `solidcraft-cli`, and designs are saved as
`.sc` (`.solidcraft` designs from earlier releases still open, and Save keeps their name). Designs, settings and setups from builds released under the previous product name keep
working (see the [compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md)).

## Desktop

Download the installer for your system from the
[Download section of the README](https://github.com/tangency-labs/solidcraft#download) or the
[releases page](https://github.com/tangency-labs/solidcraft/releases), or build it yourself with
[rustup](https://rustup.rs/), which installs the Rust version the repository pins
(`rust-toolchain.toml`, 1.99.1) the first time you run `cargo` in it:

```sh
git clone https://github.com/tangency-labs/solidcraft && cd solidcraft
cargo run --release -p solidcraft -- --sample   # opens with a sample part
```

`solidcraft part.step` opens a STEP, IGES, 3MF, STL or OBJ file as a new design, and
`solidcraft design.sc` opens a saved design. Windows builds cross-compile from Linux with
`cargo xwin build --release --target x86_64-pc-windows-msvc -p solidcraft`.

### The start page

SolidCraft opens on the start page; the house at the top left brings it back.

<img class="dark-ui" src="../media/getting-started/start.png" alt="The start page, numbered 1 to 6">
<img class="light-ui" src="../media/getting-started/start.light.png" alt="The start page, numbered 1 to 6">

**1** A new design in millimetres (or inches, beside it) · **2** Open a saved design ·
**3** Import a STEP, IGES or mesh file as a new design · **4** Designs you opened recently ·
**5** Samples to explore · **6** The File menu: save, export, preferences, shortcuts

A sample opens as an ordinary design you can change; a click on its tile is enough.

<video src="../media/getting-started/sample.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Clicking the Sample Plate tile on the start page: the sample opens, and the view turns to look round it"></video>

From there, [A tour of the window](ui-tour.md) shows what's where, and
[Sketching step by step](sketching.md#step-by-step) starts a part of your own.

### Installing on Windows

The installer (`solidcraft-windows-x64.msi`, also for ARM64 and 32-bit PCs) asks who SolidCraft
is for:

- **Install for all users (needs admin)**, the default: into `C:\Program Files\SolidCraft`, with
  the Start menu entry, `.sc` files and `solidcraft://` links set up for everyone on the computer.
  Windows asks for an administrator's permission.
- **Install just for me**: into `%LocalAppData%\Programs\SolidCraft`, with the Start menu entry,
  `.sc` files, `solidcraft://` links and `solidcraft-cli` on the PATH set up for your account
  only. No administrator is needed.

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

### macOS

Open the release `.dmg` for your Mac (`aarch64` for Apple silicon, `x86_64` for Intel) and drag
`SolidCraft.app` onto Applications.

The release `.dmg` is signed with a Developer ID and notarized by Apple, and the app and the disk
image carry the notarization ticket, so macOS opens SolidCraft normally, even offline.

A copy you build yourself, or one from a fork that has no signing keys, is signed ad hoc and not
notarized, so macOS blocks its first launch with "SolidCraft can't be opened, because Apple can't
verify if the app is vulnerable". Open **System Settings › Privacy & Security**, scroll down to the
message about SolidCraft, click **Open Anyway** and confirm: the app opens normally from then on.
From a terminal, remove the quarantine flag instead:

```sh
xattr -dr com.apple.quarantine /Applications/SolidCraft.app
```

When updating from a build released under the previous product name, follow the
[macOS upgrade notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md#macos) so you replace it rather than install a second copy.

Tip: For command line convenience, symlink the executable to your `usr/local/bin`, or other location in your `PATH`.

```
sudo ln -s /Applications/SolidCraft.app/Contents/MacOS/SolidCraft /usr/local/bin/SolidCraft
sudo ln -s /Applications/SolidCraft.app/Contents/MacOS/solidcraft-cli /usr/local/bin/solidcraft-cli
```
`SolidCraft` and `solidcraft-cli` will now work natively in the terminal.

### Linux AppImage

The first time you open the AppImage it adds a menu entry and icons under `~/.local/share`
(`applications/io.tangencylabs.solidcraft.desktop`, `icons/hicolor`), so the desktop shows the
right name and icon. It adds nothing if [appimaged](https://github.com/probonopd/go-appimage)
already made an entry for the file, or if a launcher such as Gear Lever or AppImageLauncher
started it (and removes the entry SolidCraft added before). To
turn it off for good, create an empty file `~/.local/share/solidcraft/no-desktop-integration`, or
start the AppImage with `SOLIDCRAFT_NO_DESKTOP_INTEGRATION=1`.

If the AppImage doesn't start and prints a FUSE message followed by `execv error: No such file
or directory`, AppImageLauncher 2.x is intercepting it: it can't start AppImages built on the
static runtime, as SolidCraft's is. Update AppImageLauncher to 3.0 (so far only published as
betas; 3.0.0-beta-3 or newer works), or remove it.

### Linux apt repository

On Debian, Ubuntu, Mint, Pop!_OS and other Debian-based distributions (x86-64 and ARM64, glibc
2.35 or newer: Ubuntu 22.04, Debian 12 and later), add SolidCraft's apt repository once, and
`sudo apt update && sudo apt upgrade` brings each new release like any other package:

```sh
sudo apt install -y curl gpg
curl -fsSL https://apt.solidcraft.io/solidcraft.gpg | sudo gpg --dearmor --yes -o /usr/share/keyrings/solidcraft.gpg
echo "deb [signed-by=/usr/share/keyrings/solidcraft.gpg] https://apt.solidcraft.io stable main" | sudo tee /etc/apt/sources.list.d/solidcraft.list
sudo apt update
sudo apt install solidcraft
```

A `.deb` you installed by hand is the same package: after these steps apt updates it.

`stable` carries the releases. For the pre-releases as well, before they become a release, use
`beta` in place of `stable` in `/etc/apt/sources.list.d/solidcraft.list`; `beta` also gets every
release, so it never falls behind. Earlier versions stay in the repository:
`apt list -a solidcraft` lists them and `sudo apt install solidcraft=<version>` installs one.

The repository is signed with the key `351D F6E7 4FC0 7720 4207 6E3C FD26 3F95 FCB8 C01A`
(`gpg --show-keys /usr/share/keyrings/solidcraft.gpg` shows it). To remove the repository:
`sudo rm /etc/apt/sources.list.d/solidcraft.list /usr/share/keyrings/solidcraft.gpg`.

### Linux Flatpak

Install Flatpak using your distribution's package manager. For an installation that receives
updates, add Flathub for the required Freedesktop runtime and the SolidCraft application feed
to the same user installation:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists solidcraft https://docs.solidcraft.io/flatpak/solidcraft.flatpakrepo
flatpak install --user solidcraft io.tangencylabs.solidcraft
flatpak run io.tangencylabs.solidcraft
```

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

### Linux Snap

On Ubuntu and other distributions with snapd, download the latest release's
[Snap package for x86-64](https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.snap)
or [Snap package for ARM64](https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-aarch64.snap).
Open a terminal in the download folder and install the package for your computer.

For x86-64:

```sh
sudo snap install --dangerous ./solidcraft-linux-x86_64.snap
```

For ARM64:

```sh
sudo snap install --dangerous ./solidcraft-linux-aarch64.snap
```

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

## Web

The same app runs in the browser: [open SolidCraft on the web](../app/) (`?sample` opens the sample
part, `?webgl` forces WebGL2 where WebGPU is missing or misbehaves; the browser remembers it until
`?webgpu`, and an app installed from Chrome or Edge starts with it too). Designs are saved in the
browser's private file storage, which needs HTTPS or localhost.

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

## CLI

`solidcraft-cli` runs the same commands without a window:

```sh
cargo run --release -p solidcraft-cli -- commands                       # every command, as JSON
cargo run --release -p solidcraft-cli -- run examples/bracket.json --out bracket.step
cargo run --release -p solidcraft-cli -- eval examples/bracket.json     # volume, area, faces…
cargo run --release -p solidcraft-cli -- snapshot examples/bracket.json --out bracket.png
cargo run --release -p solidcraft-cli -- exec solid.box '{"length": 20, "width": 10, "height": 5}'
cargo run --release -p solidcraft-cli -- run mechanism.json --in arm.sc  # with a motion.export_animation step: a GIF
```

A script is a list of commands:

```json
{"commands": [
  {"command": "sketch.create", "params": {"plane": "XY"}},
  {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [40, 30]}},
  {"command": "sketch.finish", "params": {}},
  {"command": "solid.extrude", "params": {"distance": 20}},
  {"command": "solid.fillet", "params": {"edges": [[0, 0, 10]], "radius": 3}}
]}
```

![The bracket example, rendered by solidcraft-cli snapshot](../generated/bracket.png)

`snapshot` looks at the model from the iso view. `--view NAME` takes another standard view (`front`, `back`, `top`, `bottom`, `left`, `right`) or the name of a view saved in the design with `view.save`. A standard view's name comes first, in any letter case, so a view saved as `Top` is not reached by `--view Top` (`view.save` warns about such a name). `--camera JSON` takes any camera, as the MCP `screenshot` tool does (its conventions are in [the MCP page](mcp.md#camera-and-close-up-recipe)). A script that applies a view itself with `view.apply` sets the camera too. The ground grid lies on Z 0, so it cuts through a part that straddles it: `--no-grid` leaves it out of the picture, and `--no-axes` the origin's axes. `--transparent` saves the picture on a transparent background instead of the gradient. Where nothing is drawn the picture is fully transparent; the model is fully opaque, and its anti-aliased edges and see-through bodies are partly transparent. The picture is drawn twice to recover the alpha, so it takes about twice as long. The grid and the axes stay unless `--no-grid` and `--no-axes` leave them out. The picture is drawn on the GPU with the viewport's own pipelines, so it shows what the window would (a surface analysis such as `inspect.zebra` included); a machine without a GPU uses a software one (Mesa's lavapipe on Linux, WARP on Windows), and with neither (a Mac without usable Metal, a Linux box without Mesa's Vulkan) the CPU rasterizer draws it, without surface analysis colours, and the reply's `renderer` says `cpu` with a warning. `SOLIDCRAFT_GPU=auto|hardware|software|cpu` chooses (`hardware` and `software` fail rather than fall to the CPU), and `solidcraft-cli gpu` lists the adapters and the tier a snapshot would use.

```sh
solidcraft-cli snapshot part.sc --out photo.png --view Photo
solidcraft-cli snapshot part.sc --out close-up.png --no-grid --no-axes --camera '{"target": [30, -20, 0], "yaw": 0.6, "pitch": 0.25, "distance": 60}'
solidcraft-cli snapshot part.sc --out cut-out.png --transparent --no-grid --no-axes
solidcraft-cli snapshot assembly.sc --out parts.png --labels bodies --no-grid --no-axes
```

`--labels bodies` names visible bodies in the picture, or numbers them when their names do not fit. In an assembly it uses the placed part's name. The JSON reply gives `labelled` bodies with their labels and the `[x, y]` pixel each leader points to, `unlabelled` bodies that have visible pixels but no room for a label, and `hidden` bodies that are shown in the design but have no visible pixels in this view. Pixel coordinates start at the top left. Bodies turned off in the design are left out.

### Seeing what a cut or a join is about to do

A picture answers in a glance what a volume cannot: does the tool body reach through the
material, and is it where you meant it to be? `--body NAME:opacity=0.3` draws that body
see-through, so whatever is inside it shows; `--body NAME:color=#cc3333` gives it a colour.
Either key on its own keeps what the design says about the other, and the option is a shortcut
for `appearance.assign`, the command the Appearance dialog runs — the picture is the one the
window would show with the same appearance assigned.

`--tool NAME` is the common case in one option: that body solid in the tool colour, every
other body see-through around it. NAME may also be a part inserted with `parts.insert` or
`file.insert_step`, or one of its placements, named by the name that insert was given: the
bodies inside it are the ones drawn, so a build-step picture can point at "motor screw 1"
without knowing the body name inside it. `--section z=27` cuts the model at a plane so the inside
shows, as `inspect.section` does: an axis and the world coordinate to cut at, `,flip` to keep
the other side, `XY`, `XZ` or `YZ` for a plane through the origin, or the command's own JSON.

![A pin inside a translucent plate, cut by a section plane](../generated/tool-preview.png)

```sh
# The pin the cut would remove, inside the plate it stops 6 mm short of.
solidcraft-cli snapshot plate.sc --out preview.png --tool Pin
solidcraft-cli snapshot plate.sc --out cut.png --tool Pin --section z=12
solidcraft-cli snapshot plate.sc --out glass.png --body "Plate:opacity=0.25" --body "Pin:color=#1a7f4b"
```

A body drawn see-through is drawn see-through everywhere a picture is drawn, not only here:
an appearance with an opacity below 1 (`Glass - Clear` in the library, or any `opacity` you
assign) now reads as glass in `snapshot`, in MCP screenshots and in a design's thumbnail, as it
always has in the window. A face painted with a see-through look of its own still draws at its
body's opacity.

Windows PowerShell 5.1 drops the double quotes inside an argument it passes to a program: write them as `\"` there.

A command that fails stops the script. A feature can also fail later, when a parameter change
rebuilds it; `run` then exits with status 1, lists the failing features and writes none of
its `--out` and `--save` files, because the bodies lack what those features should have made.
`--allow-errors` writes them anyway. `eval` prints its report in full, with each failing
feature's `error` in `timeline`, and then exits with status 1 for the same reason and lists the
failing features on stderr; `eval --allow-errors` exits with status 0, for a design you are
inspecting because it fails.

A body the kernel cannot measure is left out of every total, so the totals are not the whole part:
with no other body they read as an empty part, and with a body that does measure they hold that
body's share alone. `run` and `eval` name those bodies on stderr and exit with status 1, as they do
for a failing feature; `eval` names a failing feature and an unmeasurable body together when a
design has both. The JSON is unchanged: `run`'s measurement report still lists them in
`unmeasured_bodies`, each with a `reason`, and each one still carries its own `error` in `bodies`;
`eval`'s report gives the bodies, so there you read that `error` on the body itself.
`--allow-errors` exits with status 0 for a design you are checking despite that. A body that is
simply open, enclosing no volume, is not one of these: it is counted in
`total.open_bodies_skipped` and the run succeeds.

A mesh `--out` that cannot mesh one body still writes the others. Each body left out is named
on its own line on stderr, with the reason, even with `--quiet`.

`--quality standard|fine|finest` sets how closely an STL, OBJ or 3MF written by `--out`
follows curved faces, as `file.export`'s `quality` does: a chord tolerance of 2e-4, 5e-5 or
1e-5 of each body's size, though never under 1 µm, so on a small body `fine` and `finest`
can come out the same. The default is `standard`.

```sh
solidcraft-cli run --in part.sc --out part.stl --quality fine
```

`--flat-faces compact` and `--curved-faces chord` make a mesh `--out` smaller, as `file.export`'s
`flat_faces` and `curved_faces` do. With `--flat-faces compact`, each flat face is meshed from its
boundary alone, so a box is 12 triangles. With `--curved-faces chord`, each curved face is refined to
the chord tolerance alone, without being shaped to a smallest angle. Both keep the mesh closed and
default to `shaped`. A `--out` in another format, such as STEP, is written as before.

```sh
solidcraft-cli run --in part.sc --out part.3mf --flat-faces compact --curved-faces chord
```

`--purpose distribution` writes an OpenUSD `--out` for a viewer rather than a CAD program, as
`file.export`'s `purpose` does: meshes only, with Y up. Use it for a `.usdz` to open in AR Quick Look
on an iPhone or iPad. A `--out` in another format is written as before.

```sh
solidcraft-cli run --in part.sc --out part.usdz --purpose distribution
```

`--param NAME=EXPR` sets a parameter of the design as `parameters.change` would, for this run
only: the file on disk is not touched. Repeat it to set several; they apply in the order given,
before the script's own commands run, so a later one can use an earlier one's value. `--params-file
FILE.json` does the same from an object such as `{"width": "30 mm", "depth": 20}` and applies before
any `--param`. The name must already be a parameter of the design (or of one of its features), or
one the script sets itself, so a typo fails the run and names the parameter, rather than adding a new
one. A parameter the script sets with `parameters.add` (or `parameters.change`) takes the value given
instead of the script's at the first step that sets it, so a plain JSON command script can be a template
whose sizes come from the command line; a later `parameters.change` in the script still changes it: `solidcraft-cli run cabinet.json --param "W=900 mm"`. A script
given as `--in` runs as it loads, before any override, so overrides are refused there. A missing `=`, an
empty name or expression, or an expression that does not evaluate fails the run with the command's own
message, and nothing is written. `eval` takes the same two options.

```sh
solidcraft-cli run part.sc --param width=30mm --param depth=width/2 --out part.step
```

`--param-check warn|strict` checks each step against its command's parameter contract, for the
commands that have one (`describe_command` in the MCP server shows them); the default, `off`,
checks nothing. A misspelt optional key, such as `operaton` for `solid.box`'s `operation`, is
otherwise ignored, and the step builds without it. `warn` runs the step and prints
``script.json: step 1: unknown key `operaton`; did you mean `operation`?`` on stderr; `strict`
stops the run at that step, and nothing is written.

`run` prints each command's result with `--results` (otherwise the measurement), and `eval`
prints the measurement, as JSON on stdout. `--json-out FILE` writes that JSON to a file
instead. The file is plain UTF-8, which is not what a redirect gives you everywhere: Windows
PowerShell's `>` re-encodes a program's output, as UTF-16 or as UTF-8 with a byte-order mark
depending on its settings, and strict JSON readers such as Python's `json.load` then refuse it.

```sh
cargo run --release -p solidcraft-cli -- run examples/bracket.json --results --json-out results.json
cargo run --release -p solidcraft-cli -- eval examples/bracket.json --json-out measures.json
```

To find the slow steps of a script, `--timings` prints how long each command took instead of
the measurement: `{"timings": [{"index", "command", "ms"}], "total_ms"}`, with `index` counted
from 0. `--profile` adds each command's `profile: {"boolean_ms", "tessellate_ms", "other_ms"}`,
its wall time in the kernel's booleans, in tessellation and in everything else, and prints the
profiler's table on stderr: where the time went, the kernel's calls to the commands
(`docs/perf.md`, "Where the time goes"); `--profile-out trace.json` also writes the spans as a
Chrome trace. `--profile` works on a design or STEP file too. With
`--results` as well, the results go in the same object as `results`; `--results` alone still
prints a plain array.

```sh
cargo run --release -p solidcraft-cli -- run examples/bracket.json --profile
```

A design's history turns into a script that rebuilds it, which makes a bug that only shows
on one design a one-file reproduction:

```sh
cargo run --release -p solidcraft-cli -- script part.sc --out repro.json
cargo run --release -p solidcraft-cli -- eval repro.json               # the same part
```

The script starts with the user parameters (`parameters.add`) and the design's units, sheet
metal and plastic rules and materials, then adds each timeline feature with `timeline.add`,
exactly as the design file holds it: same ids, names and parameter names, so later steps
still find the sketches and bodies they use, and a feature that failed in the design fails
the same way. Edit a step's values to try a change, or delete the steps after a feature to
see the design as it was there. Appearances, folders, named views and configurations are
left out (the CLI notes which), and designs with components or joints are not supported
yet. In the app and over MCP the same script comes from `timeline.export_script`.

Units are millimetres and degrees unless an expression says otherwise (`"1 in"`, `"30 deg"`),
and Z is up.

## Name and compatibility

SolidCraft was renamed from an earlier working name, and that name is gone: the `solidcraft`
and `solidcraft-cli` programs, `.sc` designs, `SOLIDCRAFT_*` environment variables, settings
folders and the `solidcraft` MCP server all use the current name. Designs saved by earlier
builds still open, whatever their file extension. Every compatibility shim is listed in the
[compatibility notes](https://github.com/tangency-labs/solidcraft/blob/main/docs/compatibility.md).

Use the SolidCraft documentation and web-app URLs. GitHub redirects links to the renamed
repository; old-name Pages and Flatpak URLs are not maintained as permanent aliases.
