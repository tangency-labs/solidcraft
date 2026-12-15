# craft-dock

One Craft app live inside another app's window. The app inside (the guest) runs as its own
process and draws its whole interface into GPU textures that both processes open; the app
outside (the host) shows the latest frame in a panel and sends it the mouse and keyboard. No
pixels are copied. Every app links this crate and can be host or guest, so SolidCraft can open
FieldCraft and FieldCraft can open SolidCraft.

The protocol's design, version 2, is [docs/docking-protocol.md](../../docs/docking-protocol.md)
(issue [#30799](https://github.com/tangency-labs/solidcraft/issues/30799)). This crate speaks its
transport, envelope and session on the desktop, with the prototype's features (version 1) moved
onto version 2's methods and notes.

## Layers

| Module | What it does |
|---|---|
| `transport` | whole messages between the apps; `transport::desktop`: a Unix socket pair the guest inherits (Windows: its stdin and stdout) |
| `envelope` | requests and their answers, notes, `core.cancel`, `core.progress`, failures |
| `session` | `session.hello` and the agreed features, `session.close`, `session.goodbye`, `session.error`, `session.ping` |
| `protocol` | the methods and notes of the presentation and the features |
| `input` | the host's egui input as `input.*` notes (W3C key names), and back |
| `surface` | shared textures: Metal over IOSurface (macOS), Vulkan external memory (Linux), Direct3D 12 shared resources (Windows) |
| `guest`, `host` | the two roles |
| `eframe_guest` | a real `eframe::App` as the guest, made by its own creator and drawn with its window's MSAA and depth format |
| `document` | feature `document` for an `eframe_guest` app: the host's save requests and the app's answers, through its egui context |
| `surfaces` | feature `surfaces` for an `eframe_guest` app: a part of its interface drawn as an egui viewport into its own textures, for the host to place |
| `tool_sets` | the host's choice of an `eframe_guest` app's tool sets, through its egui context |
| `commands` | feature `commands` for an `eframe_guest` app: the host runs the app's control-channel methods through the docking channel |
| `design` | feature `design` for an `eframe_guest` app: the host's design file is its geometry |
| `locate` | finding another Craft app's program: an environment variable, beside this one, the installed app, `PATH` |
| `ui` | egui on both sides: `OffscreenUi` draws a guest with no window (or, undocked, into its own), `GuestPanel` shows one in a host |
| `window` | the guest's own top-level window while the host has undocked it: one winit event loop, made on the first undock, the guest's device and renderer |
| `undock` | feature `undock`: its messages (`undock.out`, `undock.in`, `undock.wanted`, `undock.closed`), and for the app whether it shows in its own window and the user's ask to move |
| `app` | a ready-made shell: one `ui` function runs standalone, hosts its partner, or is hosted |
| `stats` | frame rates in the log: `RUST_LOG=craft_dock::fps=info` |

## Try it

```
cargo build -p craft-dock --examples                 # each finds the other beside itself
cargo run -p craft-dock --example mock-cad -- --open
```

`--open` opens the other stand-in app inside at once; without it, press "Open … inside".

## Status

Tested (`tests/paths.rs`, two-process tests, no window): the handshake, the envelope (a ping, an
unknown method, an unknown note), texture sharing, 240
frames through the texture pool, egui drawn offscreen, resize inside and past the textures,
textures trimmed to the panel once it settles, input, tool sets both ways, the host's panel in a
host egui pass, frame pacing (one guest frame per host frame, none while hidden or covered), an
`eframe::App` whose paint callback draws at 4x MSAA with a depth buffer, the host's save answered by
a guest (also by an `eframe::App` whose panel is hidden) and refused to a guest without `document`,
a guest crash, a clean close and a refused protocol version. They pass on Linux (Vulkan, AMD
RADV); the twelve before `document` also on macOS (Metal, Apple M4 Max).

`tests/undock.rs` (its own harness: the guest runs on the main thread, as a window's event loop
needs): a guest moved into its own window and back with its state, which needs a display
(`--ignored`; passes on Linux, AMD RADV, under Wayland and under X11 through Xwayland), and `undock.out` refused where
there is no display.

In use: SolidCraft's FieldCraft workspace (`crates/ui-egui/src/dock_workspace.rs`) and both apps'
guest modes.

Measured with the stand-in apps on a real screen: the guest draws in step with the host, 120
frames a second on a 120 Hz display (macOS) and 60 on a 60 Hz one (Linux), 1–5 ms of work each.

Not yet: Windows has never been compiled or run.

## Known gaps, in the order to fix them

1. **macOS shares textures by global IOSurface id.** Apple deprecated it as insecure: any process
   of the same user that guesses an id can read the frames, and sandboxed builds cannot use it.
   Version 2 sends Mach ports.
2. **A thread of the guest waits for its GPU before each frame goes out** (the app goes on drawing
   meanwhile). Shared fences remove the wait (version 2's `fences`).
3. **Vulkan ownership of each texture is not handed over formally** (`VK_QUEUE_FAMILY_EXTERNAL`).
4. **Guest popups are cut at the panel's edge**, and the cursor shape and input method position do
   not reach the host (version 2's `popups`, `CursorChanged`, `ime`).
5. **The host does not learn which tool sets the guest turned on by default.**
6. **Input is `egui::Event` as JSON**, so both apps need the same egui (version 2: postcard and W3C
   key names).
7. **The guest is one surface.** A host that shows the guest's ribbon in its own ribbon, or its 3D
   scene over its own view, needs version 2's `surfaces` and `layer3d`; until then the guest's whole
   interface shares one rectangle, its ribbon under the host's.
8. **No design link:** the guest opens its own files (version 2's `design`).
