# Embedding protocol

**Status:** draft, open for review. This document is version 2 of the protocol of `craft-embed`,
the crate that shows one Craft app live inside another app's window: the design. The code speaks
version 1, the prototype, which already has most of version 2;
[Version 1](#version-1-the-prototype) says which parts, so a reader can tell what is built from
what is designed. Version 2 replaces version 1 once all of it is built.

## Revisions

The document's own changes, newest first; each commit is on SolidCraft's `embed` branch.

| Date | Commit | Change |
|---|---|---|
| 2026-12-13 | `4eae65ceff` | Look: the host's colours by name and `LookTaken`, as built |
| 2026-12-13 | `fa335d55b7` | What it looks like (screenshots) and Examples (host code, guest code, a session on the wire, checked by a test) |
| 2026-12-13 | `d060a67899` | Shared view: the grid's `bounds`, and line widths in pixels |
| 2026-12-13 | `72568a8f9c` | Popups: the part's room, `PopupsShown`, `Surface::Popups`, as built |
| 2026-12-13 | `cd0bfd238c` | Size: `Resize` carries `clear`, the part of the panel the host's controls leave uncovered |
| 2026-12-13 | `c5bb73ba49` | Shared view built: `View` and `ViewChanged` in version 1 |
| 2026-12-13 | `14096bbd1c` | Shared view: one camera, projection, style and grid in both apps |
| 2026-12-13 | `e1ac48bf3a` | Commands the host owns, by role |
| 2026-12-13 | `f04e2e57b6` | Tool sets: several shown as one workspace, their tabs in one row |
| 2026-12-13 | `580e0782a4` | Preferences: the expertise level |
| 2026-12-13 | `a7adf55247` | Settings: the guest's own settings in the host's settings window |
| 2026-12-13 | `42b104fb97` | One app to the user: shared look, preferences and notices |
| 2026-12-13 | `0b3cc2b355` | 3D layer: lock-step with the host's camera |
| 2026-12-11 | `1765cbf907` | 3D layer: the camera's `clear`, where the guest may annotate |
| 2026-12-11 | `d14d185d82` | Commands the host owns: the guest leaves out the tools the host provides |
| 2026-12-11 | `b35e20e757` | Design link and 3D layer built in version 1 |
| 2026-12-11 | `5a28003622` | Surfaces, tool sets and commands built; FieldCraft's ribbon in SolidCraft's |
| 2026-12-11 | `e51bc68049` | Surfaces, the 3D layer, document and design |
| 2026-12-11 | `ae86cd7fae` | Frames name the part of the texture they fill |
| 2026-12-11 | `a97f5f556e` | First version: transport, handshake, textures, frames, input, ending |

How version 2 differs from version 1 on the wire is under
[Version 1, the prototype](#version-1-the-prototype).

## What it is for

A FieldCraft user opens SolidCraft inside a FieldCraft panel to change the geometry, and a
SolidCraft user opens FieldCraft from SolidCraft's Workspace menu to set up a simulation of the
design and see its results on it. The app inside
(the **guest**) is a separate process that runs its own code and draws its own interface. The app
outside (the **host**) shows the guest's frames in a panel and sends it the mouse and the keyboard.

Five rules shape the protocol:

1. **Pixels never travel through the channel.** The guest draws into GPU textures that both
   processes open. The channel only says which texture holds a finished frame.
2. **The channel is private to the two processes.** The host starts the guest and hands it one end
   of a channel. There is no port, no name to discover and no token.
3. **Design data does not travel through this protocol.** Geometry and models stay in the apps' own
   files: the protocol names a file ([Design](#design)), never its contents. Live design updates use
   SolidCraft's control channel ([control protocol](control-protocol.md)).
4. **One app, as far as the user can tell.** Inside the host the guest looks and behaves like the
   host: the host's theme, language, units and navigation, and its messages where the host shows
   its own ([Shared look and preferences](#shared-look-and-preferences)).
5. **The host decides what it shows of the guest.** The guest offers its surfaces and tool sets;
   the host places the ones it wants and keeps its own menu, workspace switcher and way back. The
   guest never takes the host's controls into its own interface.

The model is Wayland's: the host plays the compositor and the guest plays the client. The
protocol keeps Wayland's rules (textures as separate objects, a frame is one atomic commit, a
texture goes back to the guest only when the host's GPU is done with it, frames are drawn when the
host asks for them, a resize is answered by a frame that names it, features have their own
versions). It does not speak Wayland itself. Wayland's libraries are Unix-only, and its
texture-sharing extensions carry Linux buffers only, so each platform would need private
extensions anyway. Each section names the Wayland interface it follows, for readers who know it.

## What it looks like

SolidCraft hosting FieldCraft, as version 1 runs it ([Version 1](#version-1-the-prototype)). The
user designs a bracket in SolidCraft's Design workspace and picks Simulation from the Workspace
menu.

![SolidCraft's Design workspace: a bracket, 120 mm long, with a bolt hole and a rounded end, shaded with edges on the workspace grid, under SolidCraft's floating ribbon.](embedding-protocol/1-design.png)

The Simulation workspace is FieldCraft, running in its own process. SolidCraft keeps its app bar,
its menu and its workspace switcher; FieldCraft's tabs and buttons sit in SolidCraft's ribbon card
(the `Ribbon` part, [Surfaces](#surfaces)), and the rest of FieldCraft (its browser, its viewport,
its stages bar) fills the panel under it. FieldCraft has opened SolidCraft's design as its geometry
([Design](#design)) and meshed it.

![The Simulation workspace: SolidCraft's app bar and workspace switcher, FieldCraft's Geometry, Mesh, Materials and other tabs in SolidCraft's ribbon card, and below it FieldCraft's browser, view, Study card and stages bar, showing the bracket meshed in 9,406 tetrahedra from the same camera.](embedding-protocol/2-simulation.png)

Back in Design, FieldCraft's results lie on SolidCraft's own view of the design: FieldCraft draws
them from SolidCraft's camera into the `Layer3d` part ([3D layer](#3d-layer)) and SolidCraft
composites it over its view, so they turn with the design as the user orbits.

![SolidCraft's Design workspace again, the bracket coloured by FieldCraft's von Mises stress results, highest at the bolt hole, with FieldCraft's legend in the corner SolidCraft's controls leave free.](embedding-protocol/3-results-on-the-design.png)

Both workspaces show one view of the design ([Shared view](#shared-view)): the same camera,
projection, style and grid, and the same area of the window, so switching between them changes the
tools and not the picture.

![The same wireframe view of the bracket twice, side by side: on the left in SolidCraft's Design workspace, on the right in the Simulation workspace drawn by FieldCraft, with the same camera, the same grid and the bracket at the same place and size.](embedding-protocol/4-one-view.png)

## Transport

| Platform | Channel | How the guest finds it |
|---|---|---|
| Linux, macOS | a Unix socket pair; the guest inherits one end | `CRAFT_EMBED_CHANNEL=<descriptor number>` |
| Windows | the guest's standard input and standard output | `CRAFT_EMBED_CHANNEL=stdio` |

The presence of `CRAFT_EMBED_CHANNEL` is what makes an app start as a guest. A guest on Windows
never writes to standard output: logs go to standard error.

Either side closing the channel, including by crashing, is seen by the other as end of stream.
For the host this means the guest is gone. For the guest it means the same as `Close`.

## Messages

Each message is a 4-byte little-endian length followed by that many bytes of the message, encoded
with [postcard](https://docs.rs/postcard). There is one enum per direction, `GuestToHost` and
`HostToGuest`; the enum variant is the message kind. A message longer than 4 MiB is a protocol
error.

Postcard has no field names, so a message never changes once it is released:

- New variants are only added at the end of an enum, never inserted or reordered.
- A changed message is a new variant, sent only when both sides agreed on the feature version
  that has it ([Features](#features)).
- A peer never sends a message of a feature the two sides did not agree on, so an unknown variant
  is always a bug and is answered with `ProtocolError`.

Handles (texture memory, fences) are not bytes in the message. They travel beside it, in the
platform's own way ([Handles](#handles)), in the order the message lists them.

Field types below: `u32`, `f32`, `bool`, `String`, `Vec<T>`, `Option<T>`. A `Rect` is
`{ x: f32, y: f32, width: f32, height: f32 }` in points of the surface it belongs to. A `Size` is
`{ width: u32, height: u32 }` in physical pixels.

## Features

Wayland: `wl_registry`, one version per interface.

| Feature | Version | Required | Messages |
|---|---|---|---|
| `core` | 2 | yes | handshake, textures, frames, size, pointer, keyboard, text, focus, cursor, close |
| `popups` | 1 | no | `PopupOpened`, `PopupMoved`, `PopupClosed`, `PopupDismissed` |
| `ime` | 1 | no | `Ime`, `CaretMoved` |
| `clipboard` | 1 | no | `Copied`, `Paste` |
| `tool_sets` | 1 | no | `ToolSetsSet`, `ToolSetsChanged` |
| `fences` | 1 | no | `FenceAdded`, `FenceRemoved`, `ready_at`, `free_at` |
| `surfaces` | 1 | no | `parts` in `Hello`, `PartPlaced`, `PartRemoved`, `Surface::Part` |
| `layer3d` | 1 | no | `Camera`, `TextureAdded { format: R32Float }`, `depth` and `camera` in `FrameReady` |
| `document` | 1 | no | `Save`, `Saved`, `Modified` |
| `design` | 1 | no | `DesignOpened`, `DesignChanged`, `DesignClosed`, `DesignTaken`, `DesignRefused` |
| `commands` | 1 | no | `Run`, `Ran` |
| `look` | 1 | no | `Look`, `LookTaken` |
| `preferences` | 1 | no | `Preferences`, `PreferencesTaken` |
| `notices` | 1 | no | `Notice` |
| `roles` | 1 | no | `Hello.roles`, `HostOwns` |
| `view` | 1 | no | `View`, `ViewChanged` |
| `settings` | 1 | no | `SettingsOffered`, `SettingChanged`, `SetSetting`, `SettingSet` |

Each side lists the features it speaks with the highest version of each. The agreed version of a
feature is the lower of the two. A feature only one side lists is off. When `core` is missing on
either side, or its versions differ, the host answers `Refused` and closes.

## Handshake

The guest speaks first.

```
guest  Hello { app: String, features: Vec<(String, u32)>, tool_sets: Vec<ToolSet>, parts: Vec<Part> }
host   Welcome { features: Vec<(String, u32)>, adapter: Adapter, size: Size, scale: f32,
                 dark_mode: bool, shown: bool, tool_sets: Vec<String> }
host   Refused { reason: String }
```

- `features` in `Welcome` are the agreed ones, with their agreed versions.
- `Adapter` is `{ backend: String, vendor: u32, device: u32, name: String }`, the GPU the host
  draws on. A texture can only be shared within one GPU and one graphics API, so the guest opens
  that same adapter. When it cannot, it sends `ProtocolError` and exits. There is no copy through
  the CPU, by decision.
- `size` and `scale` are the panel's size in physical pixels and its pixels per point.
- `tool_sets` in `Hello` is what the guest offers (`ToolSet { id, name, description }`, the
  description one line an agent or a person reads to choose). In `Welcome` it is the ids the host
  wants shown; empty means the guest's own default for an embedded run. Both are present only when
  `tool_sets` was agreed.
- `parts` are the surfaces the guest can draw on their own ([Surfaces](#surfaces)), present only
  when `surfaces` was agreed.

Wayland: `wl_output`.

```
host   DisplayChanged { scale: f32, dark_mode: bool }
```

Sent when the panel moves to a monitor of another scale or the host's theme changes.

## Textures

Wayland: `zwp_linux_dmabuf_v1.create_immed` and `wl_buffer`.

```
guest  TextureAdded { id: u32, size: Size, format: Format, handle: Handle }
guest  TextureRemoved { id: u32 }
host   TextureReleased { id: u32, free_at: Option<FencePoint> }
```

The guest creates textures and gives each an id of its choosing, unique among its live textures.
Every texture is used as a render target by the guest and sampled by the host. `Format` is
`Bgra8Unorm` (colour, alpha premultiplied) or, with `layer3d`, `R32Float` (depth,
[3D layer](#3d-layer)). There is no fixed pool: the guest adds textures when it needs them (three is the usual
number) and removes them when it is done.

Textures are larger than the panel, and a frame fills the top-left part of its texture
([Frames](#frames)). A resize that stays inside the textures therefore needs no new ones: the next
frame just fills more or less of them. The guest makes larger textures when the panel outgrows
them, and smaller ones when it shrinks well under them. The prototype rounds each side up to the
next multiple of 256 pixels with a quarter to spare.

Each texture belongs to one side at a time:

```
          guest draws into it
 [guest] ─────────────────────► FrameReady ─────► [host]
    ▲                                                 │
    └──────────── TextureReleased ◄───────────────────┘
          the host's GPU no longer reads it
```

- The guest draws only into a texture it owns. Naming a texture the host owns in `FrameReady` is a
  protocol error.
- The host sends `TextureReleased` only when no work on its GPU reads the texture any more: it
  waits for the queue work of the last frame that sampled it to complete
  (`Queue::on_submitted_work_done` in wgpu). With `fences` agreed it may instead send it at once
  with `free_at`, and the guest's GPU waits on that point before it writes.
- `TextureRemoved` may name a texture either side owns. When the host owns it, the host keeps
  showing it until a newer frame arrives, because its own copy of the handle keeps the memory
  alive, and then drops it without sending `TextureReleased`. The id may be used again at once.

## Frames

Wayland: `wl_surface.attach`, `damage_buffer`, `commit` and `frame`.

```
guest  FrameReady { surface: Surface, texture: u32, size: Size, changed: Option<Rect>,
                    size_for: u32, ready_at: Option<FencePoint>,
                    depth: Option<u32>, camera: u32 }
guest  RequestFrame
host   DrawNext { time_ms: u32 }
```

`Surface` is `Panel`, with `surfaces` `Part(Role)`, and with `popups` `Popups(Role)`, a placed
part's open menus and tooltips.

- `FrameReady` is one atomic change: from the host's next drawn frame on, the surface shows this
  texture. `size` is the part of the texture the frame fills, from its top-left corner; it is never
  larger than the texture, and the host shows exactly that part at one texture pixel per screen
  pixel, never stretched. `changed` is the part that differs from the previous frame (all of it when `None`); the
  host may use it to redraw less. `size_for` is the serial of the last `Resize` the guest drew for,
  0 before any.
- Without `fences`, the guest has waited for its GPU work to finish before it sends `FrameReady`.
  With `fences`, it sends at once and `ready_at` is the point its GPU signals when the frame is
  done; the host's GPU waits on it before it samples.
- `RequestFrame` asks for one `DrawNext`. The host answers at the start of its next frame. While
  the panel is hidden it still answers: the guest's pass then draws only its placed parts, or
  nothing, so it keeps up with what the host sends it (a design to load, a view to take) and its
  first frame once shown is current. While the window is minimized the host does not answer, so
  the guest stops. A guest that animates sends `RequestFrame` with each frame. A guest that changes
  after input sends one when the change happens.
- A guest may send `FrameReady` without a `DrawNext` when it must, for example to answer a
  `Resize`, but it does not draw on a timer.
- `time_ms` is the host's frame time in milliseconds of an arbitrary start, for animation.
- `depth` and `camera` belong to `Surface::Part(Layer3d)` ([3D layer](#3d-layer)); on every other
  surface they are `None` and 0.

## Size and visibility

Wayland: `xdg_surface.configure` and `ack_configure`.

```
host   Resize { serial: u32, size: Size, scale: f32, clear: Option<Rect> }
host   Shown { shown: bool }
```

- The host sends `Resize` as soon as the panel's size changes, with a serial one higher than the
  last. While a splitter is dragged this is once per host frame: a resize inside the textures
  costs the guest only the redraw.
- The guest answers with a `FrameReady` whose `size_for` is that serial and whose `size` is the
  new size. Until then the host shows the last frame at its own size, unstretched, with the
  background filling the rest of the panel.
- `clear` is the part of the panel the host's own controls leave uncovered, in the panel's points;
  the whole panel when `None`. A host whose controls float over its view (SolidCraft's ribbon
  cards) gives the guest the whole area its own view takes and lays the same controls over the
  panel, so the guest's view has the size and centre the host's has and the same camera draws the
  same picture in both. The guest's view fills the panel; everything the guest draws over its view
  (its cards, bars, compass and legend) keeps inside `clear`. The host sends `Resize` again when
  only `clear` changes (a ribbon folded or unfolded). Wayland: `xdg_toplevel` has no such hint;
  Android's window insets and CSS's `env(safe-area-inset-*)` are the same idea.
- `Shown { shown: false }` means the panel is hidden (another tab or workspace is in front). The
  guest keeps its state current and draws nothing into the panel until `Shown { shown: true }`.
- Once the panel is shown again, the frame on show is the one the guest drew before it was hidden
  (another design, another view). A host that has its own picture of the same view shows that until
  the guest's first frame drawn since (SolidCraft: its Design view stands in for the Simulation
  workspace's first frames), so the user never sees the stale frame or the view turn to the new
  one.

## Input

Wayland: `wl_seat`, `wl_pointer`, `wl_keyboard`. Input uses no egui types, so the two apps need not
be built on the same egui.

```
host   Pointer { surface: Surface, event: PointerEvent, modifiers: Modifiers }
host   Key { code: String, key: String, pressed: bool, repeat: bool, modifiers: Modifiers }
host   Text { text: String }
host   Focus { focused: bool }
guest  CursorChanged { shape: String }
```

- `PointerEvent` is one of `Enter { pos }`, `Leave`, `Move { pos }`,
  `Button { pos, button, pressed }` (`button`: `Primary`, `Secondary`, `Middle`, `Back`,
  `Forward`), `Scroll { delta, unit }` (`unit`: `Points`, `Lines`, `Pages`) and
  `Pinch { factor }`. Positions are points in the surface.
- `code` is the physical key and `key` the logical key, as the W3C UI Events
  [KeyboardEvent.code](https://www.w3.org/TR/uievents-code/) and
  [KeyboardEvent.key](https://www.w3.org/TR/uievents-key/) values: `"KeyA"` and `"a"`, `"Enter"`
  and `"Enter"`.
- `Modifiers` is `{ shift, ctrl, alt, meta }`. The guest maps them to its own command key (meta
  on macOS, ctrl elsewhere).
- `Text` is typed text that is not part of an input method composition.
- `Focus` says whether the guest has the keyboard. The host gives it on a click in the guest and
  takes it on a click elsewhere. Keys and text arrive only while it is focused.
- `CursorChanged` uses the CSS cursor keywords (`default`, `pointer`, `text`, `grab`, `grabbing`,
  `move`, `crosshair`, `not-allowed`, `ew-resize`, `ns-resize`, …), the same names as Wayland's
  `wp_cursor_shape_v1`. The host shows that cursor while the pointer is over a guest surface.

The host does not act on a key it sends to a focused guest. Keys the host keeps for itself (its
window's close and quit shortcuts) are not sent.

## Input methods

Feature `ime`. Wayland: `zwp_text_input_v3`.

```
host   Ime { event: ImeEvent }
guest  CaretMoved { surface: Surface, rect: Option<Rect> }
```

- `ImeEvent` is `Enabled`, `Preedit { text, cursor: Option<(u32, u32)> }`, `Commit { text }` or
  `Disabled`.
- `CaretMoved` says where the text caret is, so the host places the input method's window next to
  it. `None` means no text field has focus, and the host turns the input method off.

## Popups

Feature `popups`. Wayland: `xdg_popup` and `xdg_positioner`.

```
host   PartPlaced { role: Role, size: Size, scale: f32, room: Option<Rect> }
guest  PopupsShown { role: Role, rect: Option<Rect> }
```

Menus, combo boxes and tooltips can reach past the surface that opens them: a ribbon's menu drops
below the ribbon card, over the host's view. Without this feature they are cut at the surface's
edge.

- `room` is where the part's popups may go, in the part's points from its top-left corner: the
  host's window around the part. The guest lays the part's whole interface out in it, so its menus
  open and flip as they would in its own window, and draws the part itself at the part's rectangle
  as before.
- What the part puts on its popup layers (egui's Foreground and Tooltip layers) the guest also draws
  to `Surface::Popups(role)`, a surface of its own sized to them, and says where in `PopupsShown`
  (in the part's points; `None` when none is open), before the frame that draws them there.
- The host shows that surface over everything else in its window, at the part's corner plus
  `rect`, and sends the pointer over it to the part, in the part's points. While a part has a popup
  open, every click goes to the part as well, so a click elsewhere closes the popup as it would in
  the guest's own window.
- The guest places its popups itself, inside the room the host gave; the host does not move them.
  Wayland's compositor places an `xdg_popup` from the client's positioner; here the room is known
  before the popup opens, so the guest's own layout (which already keeps a menu inside its screen)
  does the same in one step and the popup is never drawn twice.
- Version 1 gives the room to placed parts. The panel's popups stay inside the panel: the panel
  takes the host's whole view area, so they have room there already.

![FieldCraft's Inspect menu, opened from its ribbon in SolidCraft's ribbon card, dropping below the card over FieldCraft's browser: Bodies, Centre of Selection, Feature Graph, Check Geometry, Check Surface and Tessellate.](embedding-protocol/5-ribbon-menu.png)

## Surfaces

Feature `surfaces`. Wayland: `wl_subsurface`, whose position the compositor decides.

```
guest  Hello { …, parts: Vec<Part> }
host   PartPlaced { role: Role, serial: u32, size: Size, scale: f32 }
host   PartRemoved { role: Role }
```

The host decides what of the guest it shows and where. Without this feature the guest is one
surface, the panel, and draws its whole interface into it. With it, the guest offers parts of its
interface that it can draw on their own, and the host places the ones it wants in its own window:

| `Role` | What the guest draws into it | Where a host puts it |
|---|---|---|
| `Ribbon` | the tools of the tool set the host shows: the guest's tabs and buttons for it, with no workspace switcher, which is the host's | in the host's ribbon card, beside the host's switcher |
| `Layer3d` | its 3D scene only (a mesh, results), on a transparent background, with depth, from the host's camera | over the host's own 3D view |

- `Part` is `{ role: Role, name: String }`, `name` the line a person or an agent reads.
- `PartPlaced` says the host shows that part, at `size` in physical pixels and `scale` pixels per
  point. From the guest's next frame on, the part is drawn into its own textures, named by
  `Surface::Part(role)` in `FrameReady`, and no longer inside the panel. A later `PartPlaced` with a
  higher `serial` resizes it, answered by a `FrameReady` with that serial in `size_for`.
- `PartRemoved` takes it back: the guest draws it inside the panel again, and removes its textures.
- Each part has its own textures, frames, pointer input (`Pointer { surface: Part(role) }`) and
  popups (anchored in it). The keyboard goes to the guest as a whole, as before.
- The tool sets the host shows ([Tool sets](#tool-sets)) decide what `Ribbon` holds; the host's
  workspace switcher is where the user picks them, one row per tool set.
- `Layer3d` is drawn from the host's camera and composited with the host's depth: it needs
  `layer3d` agreed besides `surfaces` ([3D layer](#3d-layer)).

A guest draws a part as an egui viewport of its own (`craft_embed::surfaces`), so one egui context
draws every surface and the app's state stays in one place.

## 3D layer

Feature `layer3d`, with `surfaces`. Wayland has no equivalent: a compositor never mixes depth.

```
host   Camera { serial: u32, view: [f32; 16], projection: [f32; 16], reversed_z: bool,
              clear: Option<Rect> }
```

The guest's 3D scene drawn over the host's own 3D view, as if both apps drew one scene: a
simulation's mesh and results on the design they belong to.

- The host sends `Camera` whenever its view moves. It also grants a frame, as `DrawNext` does: the
  guest draws the layer for it at once, with no `RequestFrame` in between. `view` and `projection` are column-major 4 × 4 matrices: `view` maps the design's
  coordinates, in millimetres, to the host's eye space, and `projection` maps eye space to clip
  space exactly as the host draws (wgpu's 0 to 1 depth). `reversed_z` says the host's near plane is
  at depth 1. A guest whose model is in other units scales to millimetres itself.
- The guest draws its scene only (no grid, no background, no interface) from that camera into the
  `Layer3d` part, at the part's size, which is the host's view's size: colour into a `Bgra8Unorm`
  texture, alpha premultiplied and 0 where nothing is drawn, and its depth into an `R32Float`
  texture, in the same depth convention as the host's projection. `FrameReady` names the colour
  texture in `texture`, the depth texture in `depth`, and in `camera` the serial it was drawn from.
- The host composites after its own opaque pass: for each pixel, the guest's colour is blended
  over the host's where the guest's depth is in front of the host's (nearer, by `reversed_z`), and
  dropped where it is behind. The host's own transparent and overlay drawing (selection, labels)
  goes on top. A host that cannot read its depth composites without the test, the layer in front.
- Lock-step: when its camera moved, the host waits, up to a limit, for the layer frame whose
  `camera` is that serial before it draws its own frame. The guest's layer and the host's view are
  then drawn from one camera and the layer does not trail an orbit; the host's frame rate while
  the camera moves is the guest's drawing time at most. Past the limit the host composites the
  newest layer it has (SolidCraft waits 30 ms).
- While the host shows only the layer, it hides the guest's panel (`Shown { shown: false }`), and
  the guest draws nothing into the panel, only its placed parts.
- `clear` is the part of the layer the host's own controls (its floating ribbon, panels and
  navigation) leave uncovered. The guest draws what it adds to its scene there, such as a results
  legend; the whole layer when `None`.
- The layer takes no pointer input: the host's navigation moves the camera. Probing a value under
  the pointer is not part of this version.

## Shared view

Feature `view`. Wayland: none.

```
host   View { serial: u32, view: ViewState }
guest  ViewChanged { serial: u32, view: ViewState }   (serial: the last View the guest took)
```

One view of the design, whichever app shows it: going from the host's design to the guest's
workspace and back keeps the orientation, zoom, projection, visual style and grid, as switching
between two of the host's own workspaces does. The [3D layer](#3d-layer)'s `Camera` already makes
the layer match the host's view while the host draws; `view` covers the guest's own viewport, shown
when it takes over the view (SolidCraft's Simulation workspace), and the style the layer is drawn
in.

`ViewState`, in the host's length unit (`unit`, metres per unit: 0.001 for millimetres):

| Field | What | SolidCraft | FieldCraft |
|---|---|---|---|
| `target` | the point the view orbits about, `[x, y, z]` | camera `target` | `Camera::target` (scaled to metres) |
| `yaw`, `pitch`, `roll` | the orientation, radians: yaw about the up axis from the front, pitch above the ground plane, roll about the line of sight | camera `yaw`, `pitch`, `roll` | the same fields |
| `distance` | target to eye | camera `distance` | `Camera::distance` (scaled) |
| `fov` | the vertical field of view, radians; 0: orthographic, the view half as high as 0.4 × `distance` (both apps' cameras size an orthographic view so) | camera `fov`, perspective on or off | `Camera::fov`, `UiState::perspective` |
| `up` | `Z` or `Y`: which axis is up | the design's up axis | Z (FieldCraft's models are Z up; a `Y` view is turned) |
| `style` | `ShadedWithEdges`, `Shaded`, `Wireframe`, `ShadedWithHiddenEdges` | `ui.visual_style` | `Style::ShadedEdges`, `Shaded`, `Wireframe`; hidden edges drawn as `ShadedEdges` until FieldCraft has it |
| `grid` | `{ shown, plane, follows_view, bounds }`: whether the workspace grid shows, the origin plane it was last drawn on (`Ground`, `Xz` facing a Front view, `Yz` facing a Right view), whether it turns upright when the ground is seen edge-on, and the box the host's picture keeps in view (`[min, max]` in `unit`s, which with the camera gives its far plane) | `show_grid`, the grid plane, Grid follows the view, the picture's bounds | drawn by the same rules, faded out at the same distance (below) |
| `unit` | metres per length unit | 0.001 | converts to metres |

- Spacing, levels, fading and line weights of the grid are not sent: both apps compute them from
  the view with one set of rules, `solidcraft_viewport::grid` (`GridLayout::ground`, its pieces,
  `grid_plane`), so the grid at a given view and zoom is the same grid in both. Where it fades
  out depends on how far the picture reaches, which each app would work out from its own scene:
  the host sends the box its picture keeps in view (`bounds`), and the guest takes its far plane
  from that box and its camera as the host does, so the grid fades out at the same place after
  an orbit in the guest too. Its colours come with the
  [look](#look) (the tokens' grid colours).
- Lines are as wide in both: SolidCraft gives a model's lines (its edges, 1.3 pixels; the grid's
  lines) in physical pixels on every screen, and the guest draws the design's edges and the grid
  the same way. A wireframe draws the edges in the text colour, a shaded view in the body edge
  colour.
- One view, owned by where the user works. The host sends `View` when the guest's viewport is about
  to show (on the switch to the guest's workspace, before the first frame it shows) and whenever
  the host changes the view while the guest's viewport shows (a command, a saved view). The guest
  sends `ViewChanged` when the user changes the view in its viewport (orbit, zoom, style, grid),
  at most once a frame; the host takes it as its own view, so the design shows from there when the
  user goes back.
- No echoes: a side never answers a `View` or `ViewChanged` with one of its own, and the host does
  not send back the view it took from the guest. `ViewChanged` names the last `View` the guest
  took; one naming an older `View` than the host's last is dropped (the host moved since).
- Each app keeps its own navigation: how a drag orbits is the user's navigation preference
  (`preferences`' `navigation.preset`), the view it produces is shared here.
- While the host shows only the layer, `View` still comes on changes of style: the guest draws its
  layer in the host's style (a wireframe design gets a wireframe mesh).


Feature `document`. No Wayland equivalent.

```
host   Save { serial: u32 }
guest  Saved { serial: u32, outcome: SaveOutcome }
guest  Modified { modified: bool }
```

The host owns File › Save. When the user saves in the host, the guest's work is saved too.

- `Save` asks the guest to save its own work as its own File › Save would: to its file, or, when it
  has none yet, asking for one in its panel (Save As). `Saved` answers with the same serial.
  `SaveOutcome` is `Saved { path: String }`, `Cancelled` (no file was chosen) or
  `Failed { reason: String }`. The host says the outcome where it reports its own save.
- A guest whose panel is hidden still saves: it handles `Save` without drawing. A save that needs a
  file chosen waits until the panel shows.
- `Modified` says whether the guest has changes its file does not hold, sent when that changes. The
  host counts them as unsaved work: its close and quit prompts name the guest's work too.
- The host never sends `Save` to a guest that did not list `document`; it tells the user that this
  version of the guest cannot save from it.

## Design

Feature `design`. No Wayland equivalent.

```
host   DesignOpened { serial: u32, path: String, name: String, bodies: Vec<String> }
host   DesignChanged { serial: u32, path: String, bodies: Vec<String> }
host   DesignClosed
guest  DesignTaken { serial: u32 }
guest  DesignRefused { serial: u32, reason: String }
```

One design open in both apps: the host's open design is the guest's geometry (SolidCraft's design is
what FieldCraft meshes and simulates). The file is named, never sent (rule 3).

- `DesignOpened` names the host's design file: the saved file, or, while the design has never been
  saved or has unsaved changes, a copy the host writes for the guest in a folder of its own
  (`name` is the design's name, for the guest's interface). The guest opens it as its geometry,
  the way its own Open would, keeping its model (mesh, loads, steps, results) in its own file that
  refers to the design.
- `DesignChanged` names the file again after the design changed: after every host save, and, for a
  copy, after an edit settles. The host sends it while the guest runs, its panel shown or hidden:
  an edit made in another workspace goes to the guest once the user pauses (SolidCraft: half a
  second), so the guest has taken it, in the background, by the time its workspace shows. The
  guest takes the new geometry and keeps what still applies to it, as it does when the design file
  it refers to changes on disk.
- `bodies` names the bodies the host's user is working on, as the guest names them after opening
  the design (an assembly's part: its bodies). The guest shows them alone and works on them (meshes
  them, solves them); the rest of the design stays as context. Empty: the whole design.
- `DesignClosed`: the host's design is gone (closed, or another tab took the host's window). The
  guest keeps its model and shows that its geometry is not live.
- The guest answers each with `DesignTaken` or `DesignRefused` and the reason (a design it cannot
  read). The host shows a refusal.
- With a design given, the guest leaves its own ways of bringing geometry or another model in (New,
  Open, Open design, Import mesh, Read deck, samples) out of its interface: the geometry comes from
  the host. Likewise, with `document` agreed, its own Save and Save As: the host's File › Save
  saves its work. The host need not know which tools those are.

## Commands

Feature `commands`. No Wayland equivalent.

```
host   Run { serial: u32, command: String, params: Json }
guest  Ran { serial: u32, result: Result<Json, String> }
```

One control layer for both apps: the host's control channel and its agents (MCP) drive the guest
through the host, without a second connection, a second port or a second token.

- `Run` asks the guest to run one of its own commands, by its id, with its parameters, exactly as
  its own control channel, scripts and buttons run it (FieldCraft: `mesh.generate`, `solve.run`).
  `Ran` answers with the command's reply or its error, and the same serial.
- The guest runs it in its next pass, also while its panel is hidden, and keeps its own rules:
  undo, refusals, confirmation it would ask for. A command that waits for a job (a solve) answers
  when the job is started, as it does on its own channel; the host asks for the job's state with
  further commands.
- The host exposes it as one command of its own (SolidCraft: `app.embed.run`), so an agent's
  script can mix both apps' commands in order.
- `Json` is any JSON value; in version 2's postcard encoding it travels as its JSON text.

## Shared look and preferences

Rule 4: inside the host the guest takes the host's look and the preferences both apps have, so the
user sees one app. While embedded the host's values win; when the guest runs on its own again, its
own come back. Four features: `look` (what things look like), `preferences` (how things behave and
read, for what both apps have), `settings` (the guest's own settings, shown in the host's settings
window), `notices` (where messages show). There is one settings window: the host's.

General rules for all three:

- The host sends the whole current state once after `Welcome`, and again whenever any part of it
  changes (the user changed a setting, the system switched to night). There are no deltas: each
  message replaces the last.
- The guest applies it for this session only. It never writes the host's values into its own saved
  settings, and does not offer them in its own settings window while embedded: the guest's
  settings for them show as set by the host (or are hidden), so there is one place to change them,
  the host's.
- The guest answers each with what it applied, so the host can tell the user what did not carry
  over (an older guest, a language the guest does not have).
- Settings only the guest has (FieldCraft's solver threads) are the guest's own: it keeps and saves
  them, and offers them to the host's settings window ([Settings](#settings)). Settings only the
  host has (SolidCraft's sketch snapping) stay the host's and are not sent.

### Look

Feature `look`. Wayland: none; a compositor never themes its clients.

```
host   Look { serial: u32, look: Look }
guest  LookTaken { serial: u32, result: Result<(), String> }
```

`Look` is the host's look as it resolved it, never a theme name the guest would have to resolve on
its own (a guest may not have the host's theme files, or the user's edits to them):

| Field | What |
|---|---|
| `dark` | whether the interface is dark |
| `colors` | every colour of the shared kit's tokens (`solidcraft_theme::Tokens`) by the name a theme file gives it (`solidcraft_ui_kit::theme_files::keys`: `accent`, `panel`, `text`, `grid`, …), each `#rrggbbaa` with its alpha not premultiplied, a list for the tokens that hold several: the host's tokens after its theme file, the user's accent and the colour vision mode |

- The host sends `Look` once the guest has said hello and whenever its colours change (a theme, an
  accent or a colour vision mode chosen), never the same look twice. SolidCraft rebuilds it only
  when the theme crate's colour key changes.
- The guest installs it as its own look the way it installs a theme file (FieldCraft: the colours
  over the kit's base for `dark`, `solidcraft_theme::set_custom`, then its own tokens from the
  kit's), so every widget of the shared kit and every colour of its own that derives from the
  tokens follows. It answers `LookTaken`, with the reason when it could not.
- Colours travel by name, so neither side needs the other's build of the token set: a guest takes
  the names it knows and keeps its own colour for a token it was not sent, and ignores a name it
  does not know. Sizes (spacing, radii, fonts) are not sent: both apps take them from the same
  theme crate.
- Colours a guest has of its own and the kit has no token for (FieldCraft's result scale, element
  and setup symbol colours) stay the guest's.
- The view's background travels with the colours (`viewport_top`, `viewport_bottom`); the user's own
  middle colour, font, motion and blur are not in version 1.
- `scale` (pixels per point) is not in `Look`: it belongs to where a surface is shown, and travels
  with its size (`Welcome`, `Resize`, `PartPlaced`).

### Preferences

Feature `preferences`. Wayland: none.

```
host   Preferences { serial: u32, values: Vec<(String, Json)> }
guest  PreferencesTaken { serial: u32, applied: Vec<String>, refused: Vec<(String, String)> }
```

A preference is a well-known key and its value; a guest applies the keys it knows and lists the rest
in `refused` with why (unknown key, value it cannot take). New keys are added here, never renamed.
Version 1's keys:

| Key | Value | FieldCraft applies it as |
|---|---|---|
| `language` | a BCP 47 tag (`"en"`, `"de"`, `"ja"`) | its interface language, falling back to English as it does on its own |
| `units.length` | `"mm"`, `"cm"`, `"m"`, `"in"`, `"ft"` | the length unit of its display system (an override on its preset) |
| `units.angle` | `"deg"`, `"rad"` | the angle unit of its display system |
| `units.decimals` | integer 0–10 | the decimals it shows lengths with |
| `navigation.preset` | the host's navigation preset id, from the ids both apps share (`"fusion"`, `"right-drag-orbit"`, `"solidworks"`, `"creo"`, `"catia"`, `"nx"`, `"inventor"`, `"alias"`, `"maya"`, `"blender"`, `"tinkercad"`, `"freecad"`, `"hfss"`) | its `nav_preset`, so the same mouse buttons orbit, pan and zoom in both |
| `navigation.zoom_reversed` | bool | its `reverse_zoom` |
| `navigation.zoom_to_cursor` | bool | zooming toward the pointer |
| `navigation.orbit_around_pick` | bool | orbiting about the point under the pointer |
| `ribbon.labels` | `"labels"` or `"icons"` | its ribbon's labels |
| `tooltips` | bool | whether hover help shows |
| `space_mouse` | the host's 3D mouse settings (speed, axes, dominant axis) | the host owns the device; the guest takes its settings for what the host forwards |

- The host sends only what the user can see change in the guest. Keys a guest refuses stay the
  guest's own; the host may say so once in its settings window (FieldCraft: "Set in FieldCraft").
- What belongs to the person rather than to one app is a preference, sent here once both apps have
  it: an expertise level (how much guidance and how many tools are shown) is the example. Until the
  host has one, a guest's own level (FieldCraft's workspace mode: Icons, Mixed, Agentic) is offered
  through `settings`, so it is still chosen in the host's one settings window; once both have one,
  it becomes the key `expertise` here and leaves `settings`.

### Settings

Feature `settings`. Wayland: none; the nearest is a desktop's settings portal, which shows an app's
settings in the system's window.

```
guest  SettingsOffered { groups: Vec<SettingGroup> }
guest  SettingChanged { key: String, value: Json }
host   SetSetting { serial: u32, key: String, value: Json }
guest  SettingSet { serial: u32, result: Result<Json, String> }
```

The guest's own settings, the ones the host has no counterpart for, shown in the host's settings
window, so the user finds every setting of what looks like one app in one place. The guest describes
them as data and the host draws them with its own controls: no guest interface runs in the host's
settings window, and the controls look like the host's.

- `SettingGroup` is `{ id, name, description, settings: Vec<Setting> }`; a group becomes a section
  of the host's settings window under the guest's name (SolidCraft: Settings › FieldCraft, one
  section per group, the less common ones under an Advanced heading the group marks with
  `advanced: true`).
- `Setting` is `{ key, label, help, kind, value, default, advanced }`. `kind` is one of:
  `Bool`; `Choice { options: Vec<(String, String)> }` (value and label); `Number { min, max, step,
  unit: Option<String> }`; `Integer { min, max }`; `Text { max_len }`; `Path { directory: bool }`.
  Labels and help come in the language the host set (`preferences`' `language`), so the guest sends
  `SettingsOffered` again after a language change.
- The guest sends `SettingsOffered` after `Welcome`, and again when its set of settings changes
  (another workspace or study kind offers more). Settings the host's `preferences` already set are
  not offered: those are the host's.
- The user changes one in the host: the host sends `SetSetting`; the guest checks the value as its own
  settings window would, applies it, saves it in its own settings (they are the guest's, and stay
  when it runs on its own), and answers `SettingSet` with the value it took or why it refused. The
  host shows a refusal beside the control.
- A setting changed inside the guest (by one of its commands, or a host's `Run`) is reported with
  `SettingChanged`, so the host's window shows the current value.
- `Reset to defaults` in the host's section sends `SetSetting` with each `default`.

### Notices

Feature `notices`. Wayland: none.

```
guest  Notice { text: String, level: Level, action: Option<(String, String)> }
```

The guest's status messages and toasts show where the host shows its own (SolidCraft: its status
line and notification stack), in the host's style, rather than in a status bar of the guest's.

- `level` is `Info`, `Done`, `Warning` or `Error`. `text` is already in the language the guest was
  given (`preferences`' `language`).
- `action` is an optional button: its label and a command of the guest's (a method of its control
  channel, as `commands` runs them); clicking it makes the host send that as `Run`.
- A guest that sends notices draws no status bar or toasts of its own while embedded.

## Clipboard

Feature `clipboard`. Wayland: `wl_data_device` (the selection only).

```
guest  Copied { text: String }
host   Paste { text: String }
```

The host owns the system clipboard. The guest sends what the user copied or cut. When the user
pastes into a focused guest, the host reads the clipboard and sends `Paste`. Without this feature,
copy and paste inside the guest stay inside the guest.

## Tool sets

Feature `tool_sets`. No Wayland equivalent.

```
host   ToolSetsSet { enabled: Vec<String> }
guest  ToolSetsChanged { enabled: Vec<String> }
```

A tool set is a named group of the guest's tools: on its own, one of the guest's workspaces
(FieldCraft: Mesh, Model, Results), each with its own ribbon tabs. The guest offers them in `Hello`;
the host chooses how much of the guest to show; the user can open more from inside the guest, which
the guest reports.

- **One set enabled:** the guest shows that workspace, its tabs only.
- **Several enabled: one workspace.** The guest shows them together: one tab row with every tab of
  every set enabled, in the order the sets were offered and each set's own order, a tab several
  sets have (FieldCraft's Tools) once, at the end. Choosing a tab makes its set the one the guest
  works in, so everything else the guest shows (its browser, its results panel) follows the tab.
  `ToolSetsChanged` is not sent for that: the sets enabled have not changed.
- With `surfaces`, the `Ribbon` part holds that tab row, and the host's workspace switcher shows
  the guest as one workspace of the host's, named by the host for what it does, not for the app or
  its sets (SolidCraft: Simulation, with every FieldCraft set enabled). The guest's own workspaces
  are not rows of the host's switcher: workspaces are the host's to name and order.
- On its own the guest keeps its workspaces apart, each its own switcher row.

### Commands the host owns

Feature `roles`. Wayland: none.

```
guest  Hello { ..., roles: Vec<CommandRole> }
host   HostOwns { roles: Vec<CommandRole> }
```

Some of the guest's commands do what the host already does for the whole window: open a file, bring
geometry in, save, close. Shown twice, the user has two of each and cannot tell which one counts.
The host says which of these it owns, by role, and the guest takes those commands out of its
interface. The host never names the guest's commands: they are the guest's, and change between its
versions.

- `CommandRole` is one of `Open` (open or start another document: `file.open`, `file.new`, samples),
  `Import` (bring geometry or another model in), `Save` (save and save as), `Export` (write a file
  for another program), `Close` (close the document), `Quit`, `Preferences` (the guest's settings
  window). New roles are added here, never renamed.
- The guest lists in `Hello.roles` the roles its commands are tagged with; it tags each command with
  at most one. The host sends `HostOwns` after `Welcome`, and again when what it owns changes.
- A command whose role the host owns is not shown: not in the guest's ribbon, menus, context menus
  or command search, and its keyboard shortcut does nothing (the host's has the key). The host may
  still `Run` it ([Commands](#commands)): it is hidden from the user, not removed.
- Roles follow from features: a host that agreed `document` owns `Save`; one that sent a design
  ([Design](#design)) owns `Open` and `Import`, because the design is the guest's geometry. A host
  lists them in `HostOwns` all the same; `HostOwns` is how it owns the others (`Export`, `Close`,
  `Quit`, `Preferences`).

Version 1 has no `roles`: FieldCraft hides its open, import and save commands itself when the host
agreed `document` and sent a design, from a list of its own command ids.

## Fences

Feature `fences`. Wayland: `wp_linux_drm_syncobj_v1`.

```
guest  FenceAdded { id: u32, handle: Handle }
guest  FenceRemoved { id: u32 }
```

`FencePoint` is `{ fence: u32, value: u64 }`: a point on a GPU timeline that both processes share.
The guest creates the fences. `ready_at` in `FrameReady` is signalled by the guest's GPU and waited
on by the host's; `free_at` in `TextureReleased` is signalled by the host's GPU and waited on by the
guest's. Neither side waits on its CPU.

## Handles

| Platform | Texture `Handle` | Fence `Handle` | How it travels |
|---|---|---|---|
| Linux (Vulkan) | `VulkanMemory { allocation_size: u64, memory_type_index: u32 }` | `VulkanSemaphore` (timeline semaphore, opaque fd) | the file descriptor, by `SCM_RIGHTS` on the message |
| Windows (Direct3D 12) | `Dx12Resource { handle: u64 }` | `Dx12Fence { handle: u64 }` | the NT handle's value in the guest; the host duplicates it out of the guest process, which it started |
| macOS (Metal) | `IoSurface { port: u32 }` | `MetalSharedEvent { port: u32 }` | a Mach port; `port` is its index in the ports sent beside the message |

Version 1 names the texture handles `VulkanOpaqueFd { allocation_size, memory_type_index }`,
`Dx12SharedHandle { handle }` and `IoSurface { id }` (the global id below), and has no fence handles.

On Vulkan the host imports a texture with exactly the creation parameters the guest exported it
with. Each texture's ownership is transferred between the two processes' queues with
`VK_QUEUE_FAMILY_EXTERNAL` barriers, so its contents are never discarded by a layout change.

**Open question, macOS.** A Unix socket cannot carry Mach ports. The Mach channel next to the socket
is not designed yet: the candidates are a bootstrap service the host registers under a name it
passes in the environment (Chromium's `MachPortRendezvous` does this), and an XPC connection, which
`MTLSharedEvent` needs for sharing. Until it exists, version 1's lookup by global IOSurface id
(`IoSurfaceGlobal { id: u32 }`) stays on macOS. Apple deprecated it as insecure: any process of the
same user that guesses an id can read the guest's frames, and sandboxed builds (Mac App Store) cannot
use it. Embedding does not ship on macOS before the Mach channel replaces it.

## Ending

```
host   Close
guest  Goodbye
either ProtocolError { message: String }
```

- `Close` asks the guest to end. It keeps unsaved changes for recovery, the way its own forced quit
  does, sends `Goodbye` and exits. A guest that has not exited 5 seconds after `Close` is killed.
- `Goodbye` from a guest that closes by itself (the user closed it from inside) tells the host to
  show that it stopped and offer to start it again.
- `ProtocolError` says what was wrong, for the log, and the sender closes the channel. Nothing
  unexpected is ignored silently.

## Examples

Version 1's code as SolidCraft and FieldCraft use it, shortened to the calls the protocol needs.

### The host: SolidCraft

`crates/ui-egui/src/embed_workspace.rs`. Opening FieldCraft starts it with a first guess of the
panel's size; the panel tells it the real size on the first frame it shows.

```rust
let config = HostConfig {
    width: 800,
    height: 600,
    pixels_per_point: ctx.pixels_per_point(),
    dark_mode: ctx.global_style().visuals.dark_mode,
    tool_sets: Vec::new(), // the guest's own default
};
let host = Host::spawn(Command::new(&program), &device, &queue, &adapter, config, move || ctx.request_repaint())?;
// One panel for the guest's interface, and the two parts SolidCraft places on their own.
let panel = GuestPanel::default();
let ribbon = GuestPanel::part(Role::Ribbon);
let layer = GuestPanel::part(Role::Layer3d);
```

Each frame of the Simulation workspace, the panel takes the area SolidCraft's own view takes, and
the host says which part of it its floating cards leave uncovered:

```rust
let rect = ui.max_rect();
let clear = uncovered(rect, &crate::shell::covered_rects(app)); // [x, y, width, height] in points
host.set_clear(clear);                                          // sends `Resize` when it changed
host.set_view(view_of(app));                                    // sends `View` when it changed
panel.show(&mut child_ui, &mut host, &render_state);           // the frame, and the input to it
ribbon.show(&mut ribbon_card_ui, &mut host, &render_state);    // the guest's tabs, in the ribbon card
```

In Design, the results go over SolidCraft's view, drawn from its camera; the host waits up to
30 ms for the layer drawn from a camera that moved, so the results never trail an orbit:

```rust
let moved = host.set_camera(Camera { serial: 0, view, projection, reversed_z: false, clear });
layer.place_layer(ui, &mut host, rect);
if let Some(serial) = moved {
    host.wait_for_frame(Surface::Part(Role::Layer3d), serial, LOCKSTEP_WAIT);
}
layer.paint_layer(ui, &host, &render_state, rect);
```

### The guest: FieldCraft

`apps/fieldcraft/src/main.rs`. With `CRAFT_EMBED_CHANNEL` set, FieldCraft runs the same app it
runs in its window, on craft-embed's runner, and lists what it speaks:

```rust
let options = craft_embed::eframe_guest::Options {
    document: true,                                // the host's Save saves the model
    parts: fieldcraft_ui_egui::embedded::parts(),  // Ribbon and Layer3d
    commands: true,                                // the host runs FieldCraft's commands
    design: true,                                  // the host's design is the geometry
    view: true,                                    // one view of the design
    ..
};
craft_embed::eframe_guest::run("FieldCraft", fieldcraft_ui_egui::embedded::tool_sets(), options, app)
```

The app draws each part where it would draw it in its window; while the host shows the part on
its own, `surfaces::show` draws it there and returns true (`crates/ui-egui/src/toolbar.rs`):

```rust
let shown = craft_embed::surfaces::show(&ctx, Role::Ribbon, |ui| {
    start = ribbon_body(app, ui, ui.max_rect(), labels, t, false);
});
if shown {
    app.shell.cards = Vec::new(); // no ribbon card of its own in the panel
}
```

The host's view and the part the host leaves uncovered are read the same way
(`crates/ui-egui/src/embedded.rs`, `lib.rs`):

```rust
// take_host_view: the host's view, when it sent a new one.
let Some(view) = craft_embed::view::take(ctx) else {
    self.report_host_view(ctx); // the user's own change goes back: craft_embed::view::report
    return;
};
self.cam.target = Vec3::new(x, y, z); // view.target × view.unit, in metres
self.cam.yaw = view.yaw;
self.cam.pitch = view.pitch;
self.cam.distance = view.distance * view.unit;
self.cam.fov = view.fov;
self.ui.style = style_of(view.style);
self.host_grid = Some((view.grid.shown, view.grid.follows_view, grid_plane_of(view.grid.plane)));

// shell: the part of the panel the host leaves uncovered; panels and overlays keep inside it.
self.shell.host = craft_embed::surfaces::clear(ui.ctx());
```

### On the wire

A session as version 1 sends it, abridged, with illustrative sizes and numbers: each message is one JSON value, behind its length
([Transport](#transport)); `guest` and `host` say who sends it. A test parses every line of this
block (`crates/craft-embed/src/protocol.rs`, `the_examples_in_the_document_are_messages`).

<!-- wire-examples -->
```
guest {"Hello":{"protocol":1,"app":"FieldCraft","tool_sets":[{"id":"mesh","name":"Mesh","description":"Mesh the geometry"},{"id":"model","name":"Model","description":"Materials, loads, steps"},{"id":"results","name":"Results","description":"Solve and see the results"}],"features":[["document",1],["surfaces",1],["layer3d",1],["commands",1],["design",1],["view",1]],"parts":[{"role":"Ribbon","name":"The tools of the workspace shown: its tabs and buttons"},{"role":"Layer3d","name":"The results, drawn over the host's view of the design"}]}}
host  {"Welcome":{"protocol":1,"adapter":{"backend":"Vulkan","vendor":4318,"device":8708,"name":"the host's GPU"},"width":800,"height":600,"pixels_per_point":2.0,"dark_mode":true,"tool_sets":[]}}
guest {"SurfaceSet":{"surface":"Panel","generation":1,"width":1024,"height":768,"textures":[{"VulkanOpaqueFd":{"allocation_size":3145728,"memory_type_index":1}},{"VulkanOpaqueFd":{"allocation_size":3145728,"memory_type_index":1}}]}}
host  {"ToolSetsSet":{"enabled":["mesh","model","results"]}}
host  {"PartPlaced":{"role":"Ribbon","width":2780,"height":176,"pixels_per_point":2.0,"room":[-52.0,-30.0,1600.0,1000.0]}}
host  {"Resize":{"width":3200,"height":1840,"pixels_per_point":2.0,"clear":[0.0,96.0,1600.0,824.0]}}
host  {"DesignOpened":{"serial":1,"path":"/home/me/bracket.solidcraft","name":"bracket","bodies":[]}}
guest {"DesignTaken":{"serial":1}}
host  {"View":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.75,"pitch":0.6,"roll":0.0,"distance":230.0,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
guest "RequestFrame"
host  {"DrawNext":{"time_ms":5120}}
guest {"FrameReady":{"surface":"Panel","camera":0,"generation":1,"index":0,"width":3200,"height":1840}}
guest {"FrameReady":{"surface":{"Part":"Ribbon"},"camera":0,"generation":1,"index":0,"width":2780,"height":176}}
guest {"PopupsShown":{"role":"Ribbon","rect":[212.0,84.0,236.0,180.0]}}
guest {"FrameReady":{"surface":{"Popups":"Ribbon"},"camera":0,"generation":1,"index":0,"width":472,"height":360}}
guest {"PopupsShown":{"role":"Ribbon","rect":null}}
host  {"Run":{"serial":1,"command":"engine.execute","params":{"command":"mesh.tet.generate","params":{"body":"Bracket","size":3}}}}
guest {"Ran":{"serial":1,"result":{"Ok":{"elements":20154,"nodes":4630}}}}
guest {"ViewChanged":{"serial":1,"view":{"target":[60.0,15.0,5.0],"yaw":0.0,"pitch":0.0,"roll":0.0,"distance":154.25,"fov":0.5,"up":"Z","style":"ShadedWithEdges","grid":{"shown":true,"plane":"Ground","follows_view":false,"bounds":[[0.0,0.0,0.0],[120.0,30.0,10.0]]},"unit":0.001}}}
host  {"Shown":{"shown":false}}
host  {"PartPlaced":{"role":"Layer3d","width":3200,"height":1840,"pixels_per_point":2.0}}
host  {"Camera":{"serial":1,"view":[[1.0,0.0,0.0,0.0],[0.0,0.0,-1.0,0.0],[0.0,1.0,0.0,0.0],[-60.0,-5.0,-154.25,1.0]],"projection":[[2.25,0.0,0.0,0.0],[0.0,4.0,0.0,0.0],[0.0,0.0,-1.0,-1.0],[0.0,0.0,-0.125,0.0]],"reversed_z":false,"clear":[8.0,104.0,1584.0,808.0]}}
guest {"FrameReady":{"surface":{"Part":"Layer3d"},"camera":1,"generation":1,"index":0,"width":3200,"height":1840}}
host  {"FrameRelease":{"surface":{"Part":"Layer3d"},"generation":1,"index":0}}
host  {"Save":{"serial":1}}
guest {"Saved":{"serial":1,"outcome":{"Saved":{"path":"/home/me/bracket.fieldcraft"}}}}
host  "Close"
guest "Goodbye"
```

`Ran` carries the command's reply as the guest's control channel gives it; the protocol does not
look inside it.

## Version 1, the prototype

Version 1 is the prototype in `crates/craft-embed` (protocol version 1, one exact-match number),
with these parts of version 2 already in:

- frame pacing (`RequestFrame` / `DrawNext`);
- textures larger than the panel, with the drawn size in each frame, made exactly the panel's size
  once it holds still for 300 ms;
- textures handed back only after the host's GPU has read them;
- feature lists in `Hello` (`features`, absent from older guests), and these features:
  - `document`: `Save` and `Saved` (not `Modified` yet);
  - `surfaces`: `parts` in `Hello`, `PartPlaced` and `PartRemoved` (no serial yet), and a `surface`
    on `SurfaceSet`, `FrameReady`, `FrameRelease` and `Input` (the panel when absent); the `Ribbon`
    part holds the guest's tabs and buttons without its workspace switcher;
  - `layer3d`: `Camera` with its serial and `clear`, the layer frame naming its camera, lock-step,
    and `Shown` for the panel; the layer has no depth texture yet, so the host lays it in front of
    its view rather than testing it against its own depth;
  - `design`: all five messages, `bodies` included;
  - `commands`: `Run` and `Ran`;
  - `view`: `View` and `ViewChanged`, every field;
  - `Resize` with `clear` (no serial yet);
  - `popups` for placed parts: `room` in `PartPlaced`, `PopupsShown` and `Surface::Popups`;
  - `look`: `Look` (dark and every colour token) and `LookTaken`.

  Not yet: `preferences`, `settings`, `notices` and `roles`.

Its two-process tests (`tests/paths.rs`) pass on Linux (Vulkan); Windows is not compiled yet. Version 1 uses JSON, so a message gains a field only with `#[serde(default)]`, and a new
message is sent only to a peer that listed its feature. Version 2 changes these things from the
original version 1:

| Version 1 | Version 2 | Why |
|---|---|---|
| `FrameRelease` for the previous frame as soon as a new one arrives | `TextureReleased` after the host's GPU is done reading | the guest could overwrite a texture the host's GPU still reads |
| the guest draws on a 16 ms timer | `RequestFrame` / `DrawNext`, none while hidden | a hidden panel kept drawing |
| `SurfaceSet` pools with generation numbers, one pool per panel size | `TextureAdded` / `TextureRemoved`, textures larger than the panel, `FrameReady { size }` | a resize redraws at once instead of stretching the last frame |
| `Resize` with no answer | `Resize { serial }` answered by `size_for` | the host knows which frame has the new size |
| one `PROTOCOL_VERSION`, exact match | features with versions | an older and a newer release can still work together |
| JSON, `egui::Event` input | postcard, W3C key names, own pointer events | both apps needed the same egui build |
| popups cut at the panel, cursor shape and input method position lost | `popups`, `CursorChanged`, `ime` | |
| no clipboard across apps | `clipboard` | |
