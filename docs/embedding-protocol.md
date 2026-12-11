# Embedding protocol

**Status:** draft, open for review. Version 2 of the protocol of `craft-embed`, the crate that
shows one Craft app live inside another app's window. Nothing here is implemented yet; version 1
is the prototype described in [Version 1](#version-1-the-prototype).

## What it is for

A FieldCraft user opens SolidCraft inside a FieldCraft panel to change the geometry, and a
SolidCraft user opens FieldCraft inside a SolidCraft tab to set up a simulation. The app inside
(the **guest**) is a separate process that runs its own code and draws its own interface. The app
outside (the **host**) shows the guest's frames in a panel and sends it the mouse and the keyboard.

Three rules shape the protocol:

1. **Pixels never travel through the channel.** The guest draws into GPU textures that both
   processes open. The channel only says which texture holds a finished frame.
2. **The channel is private to the two processes.** The host starts the guest and hands it one end
   of a channel. There is no port, no name to discover and no token.
3. **Design data does not travel through this protocol.** Geometry and models stay in the apps' own
   files. Live design updates use SolidCraft's control channel ([control protocol](control-protocol.md)).

The model is Wayland's: the host plays the compositor and the guest plays the client. The
protocol keeps Wayland's rules (textures as separate objects, a frame is one atomic commit, a
texture goes back to the guest only when the host's GPU is done with it, frames are drawn when the
host asks for them, a resize is answered by a frame that names it, features have their own
versions). It does not speak Wayland itself. Wayland's libraries are Unix-only, and its
texture-sharing extensions carry Linux buffers only, so each platform would need private
extensions anyway. Each section names the Wayland interface it follows, for readers who know it.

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

Each side lists the features it speaks with the highest version of each. The agreed version of a
feature is the lower of the two. A feature only one side lists is off. When `core` is missing on
either side, or its versions differ, the host answers `Refused` and closes.

## Handshake

The guest speaks first.

```
guest  Hello { app: String, features: Vec<(String, u32)>, tool_sets: Vec<ToolSet> }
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

Wayland: `wl_output`.

```
host   DisplayChanged { scale: f32, dark_mode: bool }
```

Sent when the panel moves to a monitor of another scale or the host's theme changes.

## Textures

Wayland: `zwp_linux_dmabuf_v1.create_immed` and `wl_buffer`.

```
guest  TextureAdded { id: u32, size: Size, handle: Handle }
guest  TextureRemoved { id: u32 }
host   TextureReleased { id: u32, free_at: Option<FencePoint> }
```

The guest creates textures and gives each an id of its choosing, unique among its live textures.
Every texture has the format `Bgra8Unorm` and is used as a render target by the guest and sampled
by the host. There is no fixed pool: the guest adds textures when it needs them (three is the usual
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
                    size_for: u32, ready_at: Option<FencePoint> }
guest  RequestFrame
host   DrawNext { time_ms: u32 }
```

`Surface` is `Panel` or `Popup(u32)`.

- `FrameReady` is one atomic change: from the host's next drawn frame on, the surface shows this
  texture. `size` is the part of the texture the frame fills, from its top-left corner; it is never
  larger than the texture, and the host shows exactly that part at one texture pixel per screen
  pixel, never stretched. `changed` is the part that differs from the previous frame (all of it when `None`); the
  host may use it to redraw less. `size_for` is the serial of the last `Resize` the guest drew for,
  0 before any.
- Without `fences`, the guest has waited for its GPU work to finish before it sends `FrameReady`.
  With `fences`, it sends at once and `ready_at` is the point its GPU signals when the frame is
  done; the host's GPU waits on it before it samples.
- `RequestFrame` asks for one `DrawNext`. The host answers at the start of its next frame that
  shows the guest. While the panel is hidden or minimized it does not answer, so a hidden guest
  stops drawing. A guest that animates sends `RequestFrame` with each frame. A guest that changes
  after input sends one when the change happens.
- A guest may send `FrameReady` without a `DrawNext` when it must, for example to answer a
  `Resize`, but it does not draw on a timer.
- `time_ms` is the host's frame time in milliseconds of an arbitrary start, for animation.

## Size and visibility

Wayland: `xdg_surface.configure` and `ack_configure`.

```
host   Resize { serial: u32, size: Size, scale: f32 }
host   Shown { shown: bool }
```

- The host sends `Resize` as soon as the panel's size changes, with a serial one higher than the
  last. While a splitter is dragged this is once per host frame: a resize inside the textures
  costs the guest only the redraw.
- The guest answers with a `FrameReady` whose `size_for` is that serial and whose `size` is the
  new size. Until then the host shows the last frame at its own size, unstretched, with the
  background filling the rest of the panel.
- `Shown { shown: false }` means the panel is hidden (another tab is in front, the window is
  minimized). The guest keeps its state and draws nothing until `Shown { shown: true }`.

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
guest  PopupOpened { id: u32, anchor: Rect, size: Size, side: Side }
guest  PopupMoved { id: u32, anchor: Rect, size: Size, side: Side }
guest  PopupClosed { id: u32 }
host   PopupPlaced { id: u32, rect: Rect }
host   PopupDismissed { id: u32 }
```

Menus, combo boxes and tooltips can reach past the panel. Without this feature they are cut at the
panel's edge.

- `anchor` is the rectangle in the panel the popup belongs to (the menu button), `side` where the
  guest wants it (`Below`, `Above`, `Right`, `Left`).
- The host places the popup over its own window, flipped or shifted to stay on screen, and says
  where in `PopupPlaced` (in panel points; it may lie outside the panel). The guest draws the
  popup's frames to `Surface::Popup(id)` at that size.
- A click outside every guest surface sends `PopupDismissed` for the open popups. The guest closes
  them and sends `PopupClosed`.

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

A tool set is a named group of the guest's tools (SolidCraft: Sketch, Model; FieldCraft: Mesh,
Loads, Results). The host chooses how much of the guest to show; the user can open more from inside
the guest, which the guest reports.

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

## Version 1, the prototype

Version 1 is the prototype in `crates/craft-embed` (protocol version 1, one exact-match number),
with three parts of version 2 already in: frame pacing (`RequestFrame` / `DrawNext`), textures
larger than the panel with the drawn size in each frame, and textures handed back only after the
host's GPU has read them. Its ten two-process tests (`tests/paths.rs`) pass on Linux (Vulkan) and
macOS (Metal); Windows is not compiled yet. Version 2 changes these things from the original
version 1:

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
