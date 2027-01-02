# 3D mouse

On Windows, macOS and Linux, SolidCraft detects a connected 3D mouse through its HID multi-axis
controller interface: a 3Dconnexion SpaceNavigator or SpaceMouse, or a homemade device that
declares itself one. Move the cap to pan and zoom, and tilt or twist it to rotate the 3D view.
By default, zoom can pass through the model and orbit turns around the view's centre, as in earlier
versions. Two preferences opt into holding the model:

- Preferences › Navigation › **Stop zoom at the model** (`zoom_stop_at_model`, off by default)
  makes the cap and navigation bridge zoom toward the surface in the middle of the view and stop
  there. Drag-zoom holds the model point where the drag began. The wheel and pinch keep their
  separate **Zoom to the cursor** preference; neither setting changes the other.
- Preferences › Input › 3D mouse › **Orbit** defaults to **Classic**. Choose **Traced**
  (`space_mouse_model_pivot: true`) to turn around the model point in the middle of the view when
  the turn begins. A faint ball marks that point until the cap is back at rest. Over empty space,
  the pivot is the middle of the bodies in view. Device apps use the same preference, and keep
  the point until rest as the cap does.
- With **Classic** (the default), the cap turns around what **Orbit around** names, as a drag does:
  the view's centre, the world origin, or the model point under the pointer when the turn begins
  (#10452). The same faint ball marks a grabbed point; the view's centre is unmarked, as before.
  The view's centre also has a depth, which pans and zooms in a parallel view don't change. When
  earlier turns left it far in front of the model or behind it, the next turn first brings it back to
  the model in view, which moves nothing on screen (#20257). That happens only as the cap leaves
  rest: during a turn the centre stays where it was, so a part swinging across the middle of the
  view goes on round instead of stopping there (#32316).

Preferences › Input › 3D mouse › **Orbit style** says how the cap turns the view. **Same as mouse**
(the default, as in earlier versions) follows **Orbit** on the Navigation page. **Free**
(`space_mouse_orbit_style: "free"`) turns about the screen's axes and goes on through the top and
bottom views, and **Turntable** (`"turntable"`) stops at them, whatever the mouse does. The mouse
keeps its own setting. Device apps follow the 3D mouse's.

Preferences › Input › 3D mouse › **Motion model** says what the cap moves. **Object** (the
default, as in earlier versions) moves the model the way you push, tilt or twist the cap. **Target
camera** (`space_mouse_motion: "target_camera"`) moves the camera that way instead, around the
point the view turns about, so the model moves the other way along every axis. Each axis's
**Invert** still reverses that axis in either model. Every device app's motion follows the motion
model as the cap does.

While editing a sketch, the cap pans and zooms without changing the sketch's initial view. After you
adjust the view with the view navigator, the cap can rotate it too. Turn on **Turn sketches with
the 3D mouse** (`space_mouse_sketch_orbit: true`) to let the cap rotate a sketch seen square on as
well, as the mouse can. Turn on **Keep the horizon level with the 3D mouse**
(`space_mouse_horizon_lock: true`) and the view never rolls: Tilt turns it up and down, Roll and
Spin turn it about the world's up axis, and a view that is already rolled is eased level. When the
3D mouse orbits freely as well, the tilt goes on over the poles and the horizon stays level. The Navigation
page in Preferences has an on/off switch, a speed control and, for each of the cap's six axes, an
invert switch and a speed for the 3D mouse. The cap's zoom direction comes from its own invert
switch; **Reverse zoom direction** under Wheel and trackpad reverses the wheel only (#8993). The web app reads
it too, through the browser; Firefox needs a 3DxWare setting first (see
[Getting started › 3D mouse in the browser](book/src/guide/install-reference.md#3d-mouse-in-the-browser)).

With 3DxWare on Windows, SolidCraft follows 3DxWare's profile for it when there is one, and
3DxWare's object mode (tilt to roll, twist to spin) until there is. The mouse-wheel turns that
3DxWare makes from the cap's motion are ignored, so the view doesn't zoom in steps as the cap tilts.

On Linux SolidCraft reads the 3D mouse through `spacenavd` when that daemon runs (its socket
`/var/run/spnav.sock`), so what you set in `spnavcfg` (swapped or inverted axes, sensitivity, dead
zones) applies as it does in other programs, and no udev rule is needed. With nothing set there,
the motion is the same as without the daemon. Without `spacenavd`, SolidCraft reads `/dev/hidrawN`
directly, so the logged-in user needs access to the device. A udev rule that adds the `uaccess`
tag does that, for example
`/etc/udev/rules.d/70-3d-mouse.rules` for USB devices with 3Dconnexion's vendor id, and for its
Bluetooth ones (where `idVendor` isn't set, so the HID id is matched instead):

```
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="256f", TAG+="uaccess"
SUBSYSTEM=="hidraw", KERNELS=="0005:256F:*", TAG+="uaccess"
```

When [`smed`](https://github.com/thomschlie/smed), the SpaceMouse Enterprise driver daemon, runs (its socket
`$XDG_RUNTIME_DIR/smed/api.sock`), Automatic reads the 3D mouse through it before anything else;
**Driver** under Advanced can pick it, spacenavd or the device itself. A smed that does not answer
within a second is left as one that refused, and asked again later. smed reports every
key by 3Dconnexion's id, beyond the 32 a HID bitmask holds (the Enterprise's Tab and Space are 175
and 176), and tells a short press from one held past the device's long-press threshold. The Buttons
section then shows two jobs in each key's row, under **Press** and **Held**; a key whose held job
is **As a short press** does its short job when held, and one that holds Shift, Ctrl or Alt has no
held job, since the modifier stays held for as long as the key is down. On the devices we have
measured (SpaceMouse Pro and SpaceMouse Enterprise) each row is named by the key printed on it
(**T**, its held job **T, held**), and every key is listed from the start, also one without a job,
in the order the keys are printed in groups (views, V1–V3, 1–12, keyboard keys, the lock key);
others show **Button N** once it is pressed. The SpaceMouse Enterprise starts with
the jobs printed on its keys, and T, R and F held give the bottom, left and back views. Its keys
1–12 start with SolidCraft's commands: Create Sketch, Line, Rectangle, Circle, Dimension and
Finish Sketch on 1–6, Extrude, Revolve, Fillet and Hole on 7–10, Undo and Redo on 11 and 12. Read
without smed, its keys start with no job, as before. Jobs saved before stay as they are; the
Buttons section's reset gives these. The first time a device is read through smed,
it takes over the calibration and button jobs saved for it read directly (smed passes its axes on
unchanged and numbers its keys the same way), where it has none of its own; long jobs start from
the defaults, and the direct settings stay for when it is read directly again. smed keeps the
rotation lock: its Lock key or **Rotation lock** in the Buttons section switches it, the key's LED
shows it, and the view then only pans and zooms.

With smed 0.2 or later, the SpaceMouse Enterprise's display shows what keys 1–12 do on a press,
with the command's icon where it has one, while SolidCraft's window has the focus; a change in the
Buttons section shows there straight away. When the window loses the focus, smed shows its own page
again. The display only shows the jobs: the keys run them as before. While the keys do nothing
(Preferences, a dialog, a menu or a text field is open), its header reads "Buttons · paused".
A key with a held job of its own shows that job's icon small in its tile's corner (a dot when the
job has none), and a command its key would not run now, such as a sketch tool with no sketch open,
is greyed out; nothing is greyed while the keys are paused.

Older SpaceNavigators use Logitech's vendor id `046d`, so add a rule with their product id (see
`lsusb`) instead of matching every Logitech device. A homemade device needs a rule with its own
vendor and product id. Reload with `sudo udevadm control --reload && sudo udevadm trigger`, then
replug the device. The Flatpak sandbox does not expose hidraw devices, so the 3D mouse only works
with native builds there for now.

With more than one 3D mouse connected, SolidCraft reads the one in use (on Linux, when it reads
`/dev/hidrawN` itself; a device it may not open is left out, and one plugged in later is picked up).
For example, a 3Dconnexion Universal Receiver with nothing paired may sit next to a SpaceMouse
on a cable. The first device found is read until another one moves, and then that one is. The
Navigation page names the device being read, and its calibration applies.

SolidCraft finds the axes from the device's report descriptor, so it doesn't matter how a device
lays them out: translation and rotation in separate reports (3Dconnexion's wired devices), all six
in one (its wireless ones and most homemade devices), after the buttons, or narrower than 16 bits.
Each axis is scaled from the range the descriptor declares.

On macOS SolidCraft talks to the 3Dconnexion driver (3DxWare) when it is installed, through the
driver's client API (`crates/threedx-client`; the framework is loaded at run time, never bundled).
The driver keeps the device to itself, and sends it only to a program it can identify: SolidCraft
as an `.app` (the packaged app). Without the driver, or with its helper not running, SolidCraft reads the device through IOKit like on Windows.

SolidCraft does not follow 3DxWare's profile on macOS. Its default is 3DxWare's object mode.

## How the cap's reading becomes motion

All six axes move the view together, as in other CAD programs:

- **Dead zone.** A calibrated device has only the dead zone its calibration measured (plus the
  calibration's own **Dead zone** setting), taken off each axis on its own, and the motion eases in
  from its edge; nothing more is taken after it. A device that is not calibrated has a dead zone of
  20 raw units (of 350 at full deflection), and that one is round: it is taken off the length of the
  push and of the turn as a whole, so a push a little off one axis moves in its own direction from
  the start instead of snapping to the axis.
- **Resting hand.** On a calibrated cap, a reading that stays put close to rest on *every* axis for a
  quarter of a second counts as rest, so a hand leaning on the cap or a cap that sprang back slightly
  off its rest doesn't creep the view. While any axis is in use, nothing is cut: a gentle pan held
  through a turn keeps panning. A brief, slight drift once the hand is off is the price of that.
  A lean that counts as rest doesn't hold the mouse wheel either, or keep the web app's page awake.
- **Frames.** Each frame moves the view by the mean of what the device reported since the last
  frame, and while the cap moves the view is drawn at the display's rate.
- **spacenavd** sends nothing once the cap is back at rest, only the last small leftover. When the
  records fall quickly towards rest (the cap let go), the leftover counts as rest after 0.1 s. A
  reading that just stops changing is a steady hold and is kept for a second before it counts as
  rest.

## Device apps: the navigation bridge

Some homemade input devices come with a program of their own that reads the device and turns its
knobs, rings and buttons into navigation (profiles, sensitivity, button actions). Such a program can
move SolidCraft's view directly instead of emulating mouse drags, so the mouse pointer stays the
user's and both can be used at once. Turn on **Navigate with a device app on this computer** in
Preferences › Input › 3D mouse (off by default) and set the port the program listens on
(8765 unless the program says otherwise). The desktop app then connects to `127.0.0.1:<port>`,
retries every second while nothing answers, and shows **Connected** with the program's name once it
is. Only the window with focus moves, and not on the start page or while a file dialog is open.

Every device app goes through the same 3D mouse settings as a 3D mouse on USB: whatever a program
sends, over this bridge or over OpenAxis (below), reaches the view as a 3D mouse's reading, so the
Motion model, Orbit (Classic or Traced), Orbit style, each axis's assignment, Invert and speed, the overall
speed, Keep the horizon level, Turn sketches with the 3D mouse and **Navigate with the 3D mouse**
apply to it, and its standard views are the ones a 3D mouse key shows.

The program is the server; SolidCraft connects and first sends one line,
`{"t":"hello","app":"solidcraft","version":"<version>"}`. Then the program sends one JSON object per
line (UTF-8, `\n`-terminated, at most 4096 bytes); anything else, and any message SolidCraft doesn't
know, is ignored:

| Message | Meaning |
|---|---|
| `{"t":"hello","server":"MAKMOUSE","device":"MAKMOUSE"}` | The program's name (shown in Preferences) and, optionally, a name in the device's USB manufacturer or product string. A 3D mouse with that name is then left to the program, so its motion doesn't reach the view twice. |
| `{"t":"axis","x":4.0,"y":-2.5}` | Motion since the last message, in points: it orbits as a drag of that many points would (the model follows), or pans or zooms in the current mode. Where the view can't turn (a sketch being edited and seen square on, unless **Turn sketches with the 3D mouse** is on; a flat page) an orbit does nothing, as a cap's tilt does. |
| `{"t":"zoom","d":1.0}` | Zoom steps (8 % of the distance each); positive zooms in, as a wheel turned forward. Stops at the model only when **Stop zoom at the model** is on. |
| `{"t":"roll","d":12.0}` | Turns the view about the line of sight, in points of a drag round the middle of the view; positive turns the model clockwise on the screen. Ignored where the view can't turn; with **Keep the horizon level with the 3D mouse** on it spins the view about the up axis instead, as a cap's roll does. |
| `{"t":"mode","mode":"pan","on":true}` | What `axis` drives: `orbit` (the default), `pan` or `zoom` (up zooms in, 8 points a step). `"on":false` goes back to orbit. |
| `{"t":"view","name":"iso"}` | A standard view: `front`, `back`, `left`, `right`, `top`, `bottom`, `iso`, or `fit` to frame everything. |

Values that aren't finite numbers count as none, and each is limited to ±10 000 per message. The
protocol is the one the MAKMOUSE driver app uses for its add-ins.

`axis`, `zoom` and `roll` are distances, not a cap's deflection. SolidCraft turns each into the
time a cap held at full deflection on one of its axes takes to move the view as far (at 1× speed,
with the axis's speed at 1 and the Object motion model), and hands that on as the cap's reading, a
frame at a time. A move larger than the cap covers in one frame carries over to the next frames,
so the view goes as far as the program said but no faster than a cap can move it; at most a second
of full deflection waits per axis, and the rest of a flood is dropped. The device then reads as a 3D
mouse named `bridge <name>` while it moves, and **Invert** and the speed of the axis it rides on
apply to it:

| Message | Cap axis | Full deflection for one second moves |
|---|---|---|
| `axis` `x`, orbit mode | `rz`, reversed | 250 points of orbit drag (2 radians) |
| `axis` `y`, orbit mode | `rx` | 250 points of orbit drag (2 radians) |
| `axis` `x`, pan mode | `tx` | 0.6 of the view's height |
| `axis` `y`, pan mode | `tz` | 0.6 of the view's height |
| `axis` `y`, zoom mode | `ty`, as `-y / 8` zoom steps | e^1.5, about 18.75 steps of 8 % |
| `zoom` `d` | `ty` | e^1.5, about 18.75 steps of 8 % |
| `roll` `d` | `ry`, reversed | 2 radians, 250 points of roll |

`rz` and `ry` are reversed so that, once the object mode swaps and reverses them (below), the view
turns the way the message says. Reverse zoom direction is a wheel
setting and no longer applies to `zoom`; invert the `ty` axis instead.

### A device app as a 3D mouse

A device app can also send what a 3D mouse sends: the six axes of its cap, and its keys. These go
through the same steps as a 3D mouse read over HID, so every 3D mouse preference applies: Motion
model, Orbit (Classic or Traced), each axis's assignment, Invert and speed, the overall speed, Keep
the horizon level, Turn sketches with the 3D mouse, calibration and the Buttons section.

| Message | Meaning |
|---|---|
| `{"t":"motion","tx":0.0,"ty":0.0,"tz":0.0,"rx":0.25,"ry":0.0,"rz":-0.1}` | The cap's deflection on its six axes, each a share of full deflection from -1 to 1. An axis left out counts as 0. The values hold until the next `motion` or `rest`, so send one each time they change, or one per report of the device. |
| `{"t":"rest"}` | The cap is back at rest, as a `motion` of all zeros. A Traced turn lets go of its point. |
| `{"t":"button","key":1,"down":true}` | Key 1 to 255 went down (`"down":true`) or up (`"down":false`). It runs the job set for that key in the Buttons section, as a 3D mouse's key does. |

The axes are a 3Dconnexion cap's, read without a driver profile: `tx` right, `ty` towards the user
and `tz` down, then `rx`, `ry` and `rz` the turns about those axes (right-handed). As for a cap read
directly, 3DxWare's object mode applies: `rx` tilts the view, `ry` rolls it and `rz` spins it.
**Invert** in the 3D mouse settings reverses any axis that goes the wrong way for the device.

The shares of each group (`tx`, `ty`, `tz`, and `rx`, `ry`, `rz`) become a raw reading along the
same direction, placed past the round dead zone of 20 on a cap whose full deflection reads 350: a
push `s` of length `|s|` becomes `s × (330 + 20 / |s|)`, rounded (one axis alone, `sign(s) × (20 +
330 × |s|)`), so the cap reads back the shares that were sent. A push shorter than about 0.0015
rounds to rest, and shares past ±1 count as ±1. At 1× speed with the
axis's speed at 1, a share of 1 turns the view 2 radians per second, pans 0.6 view heights per
second and zooms by a factor of e^1.5 per second. A device that measures how fast it turns, such
as a trackball reading its ball's rotation in radians per second (`ω`), sends `ω / 2` on each turn
axis and the view turns as fast as the ball.

A `motion` older than 0.5 s counts as rest, so a device app that stops sending without a `rest`
does not leave the view turning; while the device moves, send at least every 0.5 s. Losing the
connection is rest too.

From the first `motion` or `button` on a connection, the app's device is the 3D mouse that
SolidCraft reads. Preferences › Input › 3D mouse shows it as `bridge <name>`, with the name the
app gave for its device in `hello` (else its own name), and its calibration and key jobs are saved
under that name. A 3D mouse read through HID, spacenavd or smed waits until the device app
disconnects or the bridge is switched off. No calibration is offered for the device app's device,
since the app sends calibrated motion; **Calibrate** still works on it.

### What SolidCraft tells a device app

A device app with a display can show a different screen for each place in SolidCraft (a sketch,
a ribbon tab, a workspace) and grey the keys whose command would do nothing now. It asks for this
with `"state":1` in its `hello`, for example
`{"t":"hello","server":"MAKMOUSE","device":"MAKMOUSE","state":1}`. Without it SolidCraft sends
nothing after its own hello. With it, SolidCraft says where the user is after the hellos, and
again whenever that changes. To hear which commands would not start, the app names the commands
on its keys:

| The device app sends | Meaning |
|---|---|
| `{"t":"watch","commands":["sketch.line","solid.extrude"]}` | The command ids on its keys. It replaces the list sent before; send it again whenever the keys change. Ids that are not strings of a command id's shape (`^[a-z][a-z0-9._-]{0,63}$`) are passed over, and so are ids past the first ones that an `unavailable` line naming them all can carry in 4096 bytes. |

| SolidCraft sends | Meaning |
|---|---|
| `{"t":"context","ids":["sketch","sheetmetal","design"]}` | Where the user is, most specific first: `sketch3d` and then `sketch` while a 3D sketch is being edited, `sketch` alone while a 2D sketch is; then the ribbon tab shown (in a plugin workspace, the tab of its own ribbon), then the tab a sketch or Assemble mode goes back to; then the workspace. Show the screen of the first id you have one for. |
| `{"t":"unavailable","commands":["sketch.line"]}` | Of the commands in the last `watch`, the ones that would not start now, as the toolbar greys them (for example the sketch tools while no sketch is open). A command SolidCraft does not know, or one that is planned but not there yet, never starts, so it is listed too. It replaces the list sent before; an empty list means all of them can start. It goes after each `watch` whose answer differs from the last, and whenever the answer changes; never before the first `watch`. |

The place ids are part of the protocol and stay when a tab is renamed or translated:

| Place | Id |
|---|---|
| Editing a sketch | `sketch`, with `sketch3d` before it in a 3D sketch |
| Ribbon tabs | `model`, `surface`, `assemble`, `insert`, `inspect`, `annotate`, `manage`, `view`, `sheetmetal`, `weldments` |
| Tabs a mode opens | `assemblemode` (Assemble mode), `form` (a form) |
| Drawing tabs | `drawinglayout`, `drawingannotate`, `drawingparts`, `drawingreview` |
| Render | `render` (the workspace and its tab) |
| Workspaces | `design`, `drawing`, `render` |

A plugin's own tabs and workspaces get ids made from the names the plugin gives them, so they
change only when the plugin changes them: spaces are dropped, `:` and `/` become `.` and `_`
becomes `-` (the workspace `plugin:maker/cam` is `plugin.maker.cam`). Every id is lowercase and
matches `^[a-z][a-z0-9.-]{0,39}$`. A `context` line names at most 8 places.

`watch` is meant for a device app that keeps its own key assignment and starts commands another
way, for example with their keyboard shortcuts. Keys sent as `button` run the jobs set in the
Buttons section, which SolidCraft does not report: an app that uses them can name those jobs'
commands in its `watch`.

The `unavailable` list is sorted and names each command once. Each kind of line goes at most ten
times a second, and the last state always goes. Every line is shorter than 4096 bytes, newline
included. When a line waits two seconds for a device app that does not read, SolidCraft closes the
connection, and connects again a second later.

## Rotatrix

SolidCraft supports OpenAxis input from Rotatrix. Rotatrix's desktop app reads the ball and serves
its axes to programs on the same computer over OpenAxis at `ws://localhost:6607`. Nothing else needs
to be installed.

1. Start Rotatrix's app.
2. In Preferences › Input › 3D mouse, turn on **Navigate with a device app on this computer**. The
   Port field is for the navigation bridge above; OpenAxis always uses 6607.

The desktop app then connects to `localhost:6607` (and tries again every second while nothing
answers), and Preferences shows **Connected** with the name Rotatrix's app gives. If a navigation
bridge app is connected too, Preferences names that one.

SolidCraft asks only for the six axis rates (`tx`, `ty`, `tz`, `rx`, `ry`, `rz`, in radians per
second) and the ball's buttons, and moves the view with its own 3D mouse navigation. Each rate times
the time since the last frame is the ball's turn, and the view turns as far as the ball: 1 radian
per second is half of a 3D mouse's full deflection (see the share rule above). Every 3D mouse
preference applies, as for a device app's `motion`: Motion model, Orbit (Classic or Traced), each
axis's assignment, Invert and speed, the overall speed, Keep the horizon level, Turn sketches with
the 3D mouse and the Buttons section. Preferences lists the ball as `openaxis <name>`, and its key
jobs are saved under that name. Button 1 is the lowest bit of Rotatrix's button mask.

The window with focus tells Rotatrix's app so, and only that window moves. While the ball turns or a
button changes, and for a second after, the ball is the 3D mouse that SolidCraft reads; a 3D mouse
on USB works again once the ball rests. Turning the setting off closes the connection.

SolidCraft's OpenAxis client is its own code, written from the list of OpenAxis messages.
