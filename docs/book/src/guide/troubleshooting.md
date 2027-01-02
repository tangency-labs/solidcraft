# Troubleshooting: SolidCraft won't start

## 0.10.0 closes a few seconds after it starts (Windows)

SolidCraft 0.10.0 crashes at startup on Windows PCs that draw with Direct3D 12 and the system
shader compiler. That covers older Intel graphics, PCs without a graphics driver (the
"Microsoft Basic Display Adapter"), virtual machines and Remote Desktop sessions. **Install
0.10.1 or later**, which fixes it. Versions before 0.10.0 don't have this problem.

## Start in safe mode

Safe mode starts with default settings (your own settings stay as they are, for the next normal
start), skips the "Recover unsaved design?" offer and draws with the software renderer, without
anti-aliasing: the software renderer draws every sample on the processor. It still autosaves, and
the next normal start offers what it kept.

- Windows: run `solidcraft.exe --safe-mode` from a terminal in the install folder, or add
  ` --safe-mode` to the end of a shortcut's *Target*.
- macOS: `open -a SolidCraft --args --safe-mode`
- Linux: `solidcraft --safe-mode` (Flatpak: `flatpak run io.tangencylabs.solidcraft --safe-mode`)

Setting `SOLIDCRAFT_SAFE_MODE=1` does the same. From 0.10.2, if two launches in a row stop
before the window opens, the next one starts in safe mode by itself. A launch that is still
loading when you start SolidCraft again is not counted, unless it has been loading for more than
30 seconds. `SOLIDCRAFT_RENDERER=cpu` uses only the software renderer and keeps your settings.

## Safe graphics mode

If a launch stops before it is up, or the graphics device is lost (the driver was reset), the
next launch starts in safe graphics mode: your graphics card and settings, but drawn the plain way
early versions did. The graphics API is the one wgpu picks by itself (no Direct3D 12 first, no
retries), with no anti-aliasing, ambient occlusion, blur behind panels, studio shading or GPU
path tracer. The view says "Started in safe graphics mode"; **Try full graphics** goes back to
full graphics at the next start and offers a restart.

The launch after a single failure tries full graphics again. If two full-graphics launches in a
row fail, safe graphics mode stays on until you click **Try full graphics**, or until SolidCraft or
a graphics driver is updated: a new version or driver tries full graphics again. The log says
why a launch is in safe graphics mode. A full-graphics
launch that runs a minute without losing its device clears the failures. To try it yourself, tick
Preferences › Graphics › **Start in safe graphics mode**; it applies to the next launch only.

## "Using software rendering because the graphics driver failed a start-up test"

Before the window opens, SolidCraft tests the graphics driver in a separate, hidden process: it
makes the same graphics device the window would use, draws a small picture and reads it back. If
that process crashes, hangs for a few seconds or draws the wrong colour, the driver could have
taken SolidCraft down with it, so this launch opens on the software renderer instead and says so
over the view. **Try again** tests the driver again and restarts. A test that only ran out of
time is tried again at the next launch; a second one in a row is kept like a crash.

The result is kept (in `gpu-probe.json` beside your settings) until SolidCraft or a graphics
driver is updated, or a launch fails, so later launches don't wait for the test. The test uses
your chosen graphics API. It doesn't run when there is nothing to test or it can't test what the
window gets: in safe mode, with the software renderer chosen, with OpenGL chosen on Linux, and
when `WGPU_BACKEND` names the API (that API is used as it is). `SOLIDCRAFT_GPU_PROBE=off` skips
it and `SOLIDCRAFT_GPU_PROBE=always` runs it every launch.

The test has 6 seconds. Some drivers, often a laptop's discrete GPU waking up, are slower than that
to start but work: the log then says the driver "did not finish its start-up test in 6 s". Give it
longer with `SOLIDCRAFT_GPU_PROBE_TIMEOUT_MS`, in milliseconds from 500 to 60000 (on Windows,
`setx SOLIDCRAFT_GPU_PROBE_TIMEOUT_MS 20000`, then start SolidCraft again), and press **Try again**
so the kept result is tested again.

## A design won't open or hangs while opening

- **A design that stopped the app while it was being reopened is skipped once.** If SolidCraft
  crashes or hangs while reopening the designs from the last session, the next start does not
  reopen them: it says which design the last session stopped on and opens the start page
  instead, so the app stays usable. Open the design yourself if you want it; the skip clears
  itself either way.
- **Open the previous save.** Every save keeps the version it replaced next to it as
  `<file>.bak` (see [Files](files.md)). Copy it to a new name ending in `.sc`, for
  example `bracket-previous.sc`, and open that. Work saved after the previous save is
  not in it. A save over an empty or cut-short `.sc` leaves a good `<file>.bak` as it is.
- **Check the crash reports.** If SolidCraft crashed while the design was open, the newest report
  in the `crashes` folder (see the table below) usually holds a `design.sc` with the
  design as it was. `solidcraft-cli crashes` lists the reports.
- **Unsaved designs** are in the `recovery` folder, not next to the file.
- **Report it.** GitHub doesn't accept `.sc` (or `.solidcraft`) attachments, so zip the file
  (`design.sc.zip`) and attach it to an issue, with the crash report if there is one.

## After an update, a large design rebuilds its features

A saved design usually holds the finished model next to its history, so it opens without
rebuilding. Another version of SolidCraft has to rebuild the features in that history
(fillets, joins and so on). Each feature takes its own time, which can add up to minutes in
a design with hundreds of bodies.

- **Open it in the app and save it once.** The file then holds this version's model, and the
  next open in the same version can use it. A very large model may not fit in the file; the
  design is then saved without it, and may have to be rebuilt again.
- **From 0.61.0, the app usually lets you work while it rebuilds.** It opens the model the
  other version saved and rebuilds it in the background once the app is idle. If a body comes
  out differently, SolidCraft keeps the saved one and tells you; Undo shows the rebuilt one.
  If a feature failed when the design was saved and every feature works now, SolidCraft shows
  the bodies that lacked it as rebuilt and tells you; Undo shows them as they were saved.
  A body you changed before the rebuild ended isn't kept: you see your edit, and SolidCraft
  says so. To see it as it was saved, open the file again before you save over it. Later edits
  of earlier features don't change a kept body, and SolidCraft says so, also when you delete or
  suppress a step it couldn't rebuild, and each time you open the design again. To see them, click
  **Use Rebuilt Body** in the message,
  or right-click the feature named after the body (**Body1 Saved Model**) in the History.
  If it can't keep a body's saved shape, it shows that body as rebuilt and warns you.
  A body of a linked component is shown as rebuilt, so it still follows its file. If it shows a
  step that failed when the design was saved and works now, such as a Combine, the other bodies
  that step changes or uses up are shown as rebuilt too, and SolidCraft says so. One that later
  steps had worked on stays as it was saved.
  When it can't work from the saved model, it shows it view only until the rebuild is done.
  If there is no saved model it can read, you have to wait for the rebuild.
- **`solidcraft-cli` and scripts wait for the rebuild.** Save the design with the new version
  before you use it in a script.
- **A signed design** doesn't open from a saved model: SolidCraft rebuilds it from its history.

## Reset the settings

SolidCraft keeps its settings and its data in the folders below. All installed versions share
them. No version changes anything outside them: no system settings, drivers or registry
entries. Quit SolidCraft, then **rename** (don't delete) the folders. SolidCraft starts with
defaults and makes new ones. Rename them back to restore your settings, or send them to us
with a bug report.

| System | Settings (`app.ron`, `graphics.json`) | Data (`recovery`, `crashes`, `control`, thumbnails) |
|---|---|---|
| Windows | `%APPDATA%\SolidCraft` | `%LOCALAPPDATA%\SolidCraft` |
| macOS | `~/Library/Application Support/SolidCraft` | (the same folder) |
| Linux | `~/.local/share/solidcraft` | (the same folder); thumbnails in `$XDG_CACHE_HOME/SolidCraft` or `/tmp/SolidCraft` |
| Linux (Flatpak) | `~/.var/app/io.tangencylabs.solidcraft/data/solidcraft` | (the same folder) |

On Windows, paste `%APPDATA%` or `%LOCALAPPDATA%` into the Explorer address bar to open the
folder.

- The **`recovery`** folder holds autosaves of designs that were never saved. Rename the data
  folder rather than deleting it, so you can still open those autosaves (`.sc` files, or `.solidcraft` from earlier releases)
  with File > Open.
- The **`crashes`** folder holds crash reports. Please attach the newest one to a bug report.

From 0.10.2, SolidCraft also checks the settings files at start. A file it can't read is renamed
to `app.ron.bad-<time>` or `graphics.json.bad-<time>`, and SolidCraft starts with defaults
instead.

## "No graphics adapter" or nothing happens at all

SolidCraft needs Direct3D 12 or Vulkan on Windows, Metal on macOS, and Vulkan or OpenGL on
Linux. Without a graphics driver it falls back to the system's software renderer (WARP on
Windows, llvmpipe or lavapipe on Linux), which is slow but works. From 0.10.2, if no window can
be opened at all, SolidCraft tries the software renderer once and otherwise shows a message
saying what failed (earlier versions closed without a word).

The 32-bit Windows app can't draw with Direct3D 12 on current Windows, so it starts on OpenGL
instead. It runs the start-up test in safe mode and with the software renderer too. If OpenGL
doesn't work either, a message says so and, on 64-bit Windows, links the 64-bit download, which
is the one to install there.

On Windows, if the graphics API cannot create the window's renderer, SolidCraft tries the
remaining APIs in order: Vulkan → Direct3D 12 → OpenGL, then software rendering. The status
message and **Preferences › Graphics** say which API failed and why. The saved graphics
preference stays unchanged. With an explicit `WGPU_BACKEND`, a failed start shows the error
and exits without switching; change or remove that variable to try another API.

Things to try:

- Install the graphics driver from the GPU maker (Intel, AMD, NVIDIA) rather than Windows Update.
- In a virtual machine, turn on 3D acceleration. Over Remote Desktop, try it on the machine itself.
- Run `solidcraft --crash-log` to list recent crash reports, and attach the newest one to an
  issue.
- On an Intel Mac, "Parent device is lost" at start can come from the Metal compiler failing on
  wgpu's indirect-call validation shader (reported with Intel Iris graphics on macOS 12, and Intel
  HD Graphics 5000 on macOS 11). SolidCraft 0.51 turned that validation off on Intel Macs by itself;
  0.52.0 and later don't, so turn it off yourself by starting SolidCraft from Terminal:

  ```sh
  WGPU_VALIDATION_INDIRECT_CALL=0 SOLIDCRAFT_GPU_PROBE=always /Applications/SolidCraft.app/Contents/MacOS/SolidCraft
  ```

  `SOLIDCRAFT_GPU_PROBE=always` tests the graphics driver again instead of using a failed result
  kept from an earlier launch. Opening SolidCraft from Finder or the Dock doesn't pass these
  settings on, so use the command each time. If SolidCraft is installed somewhere else, such as
  `~/Applications`, change the path in the command to match.

## "There was no valid format for the surface at all" on a 10-bit Linux display

Some Linux displays set to 10-bit colour offer Vulkan only one surface format,
`A2R10G10B10_UNORM_PACK32`. wgpu 30, the graphics library SolidCraft uses, knows the other
10-bit order (`A2B10G10R10`) but not this one, so it finds no format to draw in and SolidCraft
can't open its window.

This has not been tested yet. Setting the display to 8-bit colour may let SolidCraft start; try
it at your own risk. To check which formats your display offers, run `vulkaninfo` and look for the
`SurfaceFormat` entries.

## The desktop stutters or freezes while SolidCraft builds bodies

Some graphics drivers hang on the shader SolidCraft uses to build bodies on the GPU, and the
system then resets the GPU. SolidCraft already builds bodies on the CPU on the AMD FirePro
D300/D500/D700 (Mac Pro 2013). On another GPU that does this, start SolidCraft with
`SOLIDCRAFT_CPU_TESS=1` set to build bodies on the CPU, and open an issue with the GPU's name.

## Section Analysis freezes an Intel Mac with an AMD graphics card

On some Intel Macs with an AMD Radeon graphics card, showing a cut with **Section Analysis** can
freeze SolidCraft or the whole Mac. macOS may then go back to the login window or restart, and
unsaved work in every open app is lost. It has been reported with the Radeon Pro 455, 560 and 580,
also with a design that is only a box. The cause isn't known yet.

On such a Mac, save your work in every app before you use Section Analysis, or don't use it until
this is fixed. To see every graphics card a Mac has, hold Option, choose Apple menu › System
Information, then Graphics/Displays: a MacBook Pro can have two, and About This Mac may show only the
one in use.

The reports are [#36939](https://github.com/tangency-labs/solidcraft/issues/36939) and
[#33869](https://github.com/tangency-labs/solidcraft/issues/33869). If it happens on your Mac, add
the graphics card, the macOS version and the SolidCraft version there.

## The interface looks blurry on Linux with display scaling

On Linux, SolidCraft runs through XWayland whenever an X display is available, because file
drag and drop from a file manager only works there (niri and Hyprland stay on native Wayland
when Automatic is selected). A compositor that doesn't let X11 apps scale themselves draws an
XWayland window at 100 % and stretches it to the monitor's scale, so text and icons look soft.
That happens with fractional scaling (125 %, 140 %), and on GNOME 47 (RHEL and Rocky Linux 10)
at any scale, 200 % included. The diagnostics in a bug report show it as about 1 physical pixel
per point at a scale of 200 %. On Hyprland with `force_zero_scaling` and `GDK_SCALE` set, an
XWayland UI can instead look ~2.5× oversized relative to the desktop (#10480).

Run SolidCraft on native Wayland instead: Preferences › Graphics › **Window system** ›
Wayland, which applies at the next start (Automatic already picks Wayland on niri and Hyprland).
Versions without that setting (0.21.0 and earlier) take `SOLIDCRAFT_WAYLAND=1` in the
environment:

```
SOLIDCRAFT_WAYLAND=1 solidcraft
```

On native Wayland, dropping files onto the window doesn't work; use File > Open or pass the file
on the command line.
[Wayland, XWayland, niri and Hyprland](https://github.com/tangency-labs/solidcraft/blob/main/docs/nix.md#wayland-xwayland-niri-and-hyprland)
has the details.

## Trackpad pinch does nothing on Linux

A Wayland compositor reports touchpad gestures only to native Wayland windows. Through
XWayland there is no gesture protocol, so a pinch never reaches SolidCraft at all (two-finger
scrolling still works there, because X11 reports it as a wheel). Run SolidCraft on native
Wayland (see above) and pinch zooms the view at the cursor, as it already did on macOS and
the browser.

## SolidCraft closes right away on Windows

A graphics driver can crash the app while it starts, before SolidCraft can show anything (an
old Intel Vulkan driver, `igvk64.dll`, did). Windows' Event Viewer names the driver under
*Windows Logs › Application* ("Faulting module name").

SolidCraft lets wgpu, its graphics library, choose the graphics card. On Windows it starts
Direct3D 12 alone, as Firefox does with the same library, so the Vulkan and OpenGL drivers are
not loaded unless you choose them; on macOS it uses Metal, on Linux Vulkan, then OpenGL.
Choosing the API in **Preferences > Graphics > Graphics API**, or setting `WGPU_BACKEND`,
starts only that one.

If the window can't open, SolidCraft starts once more on the software renderer, which doesn't
depend on the graphics driver. After a launch that failed to come up or lost its graphics device,
the next one starts in safe graphics mode on the software renderer.

Choose **Preferences > Graphics > Graphics API** to select an API for the next start.
The page shows the current API separately from the saved choice. **Automatic** is
Direct3D 12 on Windows. **Vulkan** enables GPU path tracing when the graphics device
supports it. **Direct3D 12** and **OpenGL** remain available for compatibility.

Use **Restart now** to apply the saved choice. SolidCraft asks about unsaved designs
before it closes and reopens saved designs after restarting. Canceling that save prompt
keeps the app open; the selected API remains saved for the next start. Canceling
Preferences restores the setting from when the dialog opened.

A newly selected API gets one guarded startup attempt. If the app stops before its first
frame is presented, the next normal launch restores the previous choice. A handled
startup failure restores it before retrying. A failure to save the guard uses software
rendering for that launch. The guard does not detect a blank image or a hang after the
first frame; on Windows the hang check above handles a hang, and device-loss recovery
still applies.

Safe mode uses the software renderer without consuming a pending API choice. An explicit
launch override still takes precedence and is shown in Graphics. Changing the API in
Preferences does not require commands, environment variables or editing settings files.

## GPU path tracing is unavailable in a Direct3D 12 session

On Windows, GPU path tracing needs a Vulkan session. SolidCraft does not load Vulkan
behind a Direct3D 12 window, because initializing another installed driver can crash
the process.

In Render, select **GPU path tracing**, then **Restart with Vulkan** in the backend
message. Alternatively, choose **Vulkan** in **Preferences > Graphics > Graphics API**
and use **Restart now**. Both use the saved setting and the startup recovery described
above. CPU image methods remain available.

A successful Vulkan window does not guarantee that every GPU supports the path tracer.
If shader setup or a device capability still fails, Render reports that reason.
The API switch does not reduce shader compiler memory use.

With OpenGL on Windows, SolidCraft presents the OpenGL surface inside a borderless child window
so the application bar stays the window's title bar without older Intel drivers shifting the
picture down by a system title bar's height. If the child surface cannot be created, the window
falls back to the Windows title bar above SolidCraft's application bar.

## SolidCraft restarted, saying the graphics device was reset

When the graphics driver stops responding, the system resets it (on Windows, "Display driver
stopped responding and has recovered"), and the graphics device SolidCraft draws with is gone
for good: the window can't draw anything more. On Linux that is when the driver reports the
device lost (Vulkan's `VK_ERROR_DEVICE_LOST`), as after a GPU reset or, with some drivers, after
waking from sleep. SolidCraft then closes, writes the unsaved changes of every open design for
recovery, and starts again; the new window says what happened, with what the graphics driver
reported, and offers the changes back. A design whose changes couldn't be written (no recovery
folder, or the write failed) is named there instead. The old window
closes on its own; SolidCraft doesn't wait for the driver to release it. If the device is reset
again within ten minutes of that restart, the next start uses software rendering, which doesn't
depend on the graphics driver. Updating the graphics driver from the GPU maker usually stops the
resets. Laptops that lose the device on waking from sleep (often with an NVIDIA GPU that doesn't
drive the screen) can keep SolidCraft on the integrated GPU instead: Preferences › Graphics.

## SolidCraft closed while the GPU path tracer was being set up

Choosing **GPU path tracing** in the Render workspace first has the graphics driver compile the
path tracer, which can take minutes. A few drivers crash while compiling it, and the crash takes
SolidCraft with it; nothing inside SolidCraft can catch a crash inside the driver. SolidCraft
remembers that setup (`gpu-path-setup.json` in the settings folder) and doesn't run it again by
itself on that graphics adapter and driver: the Render workspace says what happened and offers
**Try again**. CPU ray tracing still works. A driver update also tries the setup again, and so
does deleting that file.

## A design saved by 0.10 won't open in an older version

Designs saved by a newer SolidCraft use a newer file format. Older versions may refuse them with
"this design was saved by a newer SolidCraft" and don't change the file: open them with the current
version. Recent versions open them with a notice, and a feature they can't read shows an error
on the timeline; update to build it.

## Save As says the file can't be found (Windows)

If saving into *Documents* (or *Pictures*, *Desktop* and other protected folders) fails with a
"File not found" message from the Windows save dialog and nothing is saved, Windows Security's
*Controlled folder access* is probably blocking SolidCraft. Windows usually also shows an
"Unauthorized changes blocked" notification. Either save to a folder that isn't protected, or
allow SolidCraft: *Windows Security › Virus & threat protection › Ransomware protection ›
Controlled folder access › Allow an app through Controlled folder access*, then add
`solidcraft.exe`.
