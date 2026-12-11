# craft-embed

One Craft app live inside another app's window. The app inside (the guest) runs as its own
process and draws its whole interface into GPU textures that both processes open; the app
outside (the host) shows the latest frame in a panel and sends it the mouse and keyboard. No
pixels are copied. Every app links this crate and can be host or guest, so SolidCraft can open
FieldCraft and FieldCraft can open SolidCraft.

The protocol's design, version 2, is [docs/embedding-protocol.md](../../docs/embedding-protocol.md)
(issue [#30799](https://github.com/tangency-labs/solidcraft/issues/30799)). This crate is the
prototype it grows from: version 1, with version 2's frame pacing (`RequestFrame` / `DrawNext`)
and textures larger than the panel already in.

## Layers

| Module | What it does |
|---|---|
| `channel` | the private channel: a Unix socket pair the guest inherits (Windows: its stdin and stdout) |
| `protocol` | the messages |
| `surface` | shared textures: Metal over IOSurface (macOS), Vulkan external memory (Linux), Direct3D 12 shared resources (Windows) |
| `guest`, `host` | the two roles |
| `ui` | egui on both sides: `OffscreenUi` draws a guest with no window, `GuestPanel` shows one in a host |
| `app` | a ready-made shell: one `ui` function runs standalone, hosts its partner, or is hosted |
| `stats` | frame rates in the log: `RUST_LOG=craft_embed::fps=info` |

## Try it

```
cargo build -p craft-embed --examples                 # each finds the other beside itself
cargo run -p craft-embed --example mock-cad -- --open
```

`--open` opens the other stand-in app inside at once; without it, press "Open … inside".

## Status

Tested (`tests/paths.rs`, ten two-process tests, no window): the handshake, texture sharing, 240
frames through the texture pool, egui drawn offscreen, resize inside and past the textures,
input, tool sets both ways, the host's panel in a host egui pass, frame pacing (one guest frame per
host frame, none while hidden or covered), a guest crash, a clean close and a refused protocol
version. They pass on Linux (Vulkan, AMD RADV) and macOS (Metal, Apple M4 Max).

Measured with the stand-in apps on a real screen: the guest draws in step with the host, 120
frames a second on a 120 Hz display (macOS) and 60 on a 60 Hz one (Linux), 1–5 ms of work each.

Not yet: Windows has never been compiled or run.

## Known gaps, in the order to fix them

1. **A texture goes back to the guest as soon as the next frame arrives**, while the host's GPU may
   still be reading it. It must go back once the work that read it has completed.
2. **macOS shares textures by global IOSurface id.** Apple deprecated it as insecure: any process
   of the same user that guesses an id can read the frames, and sandboxed builds cannot use it.
   Version 2 sends Mach ports.
3. **The guest waits for its GPU on the CPU before each frame goes out.** Shared fences remove the
   wait (version 2's `fences`).
4. **Vulkan ownership of each texture is not handed over formally** (`VK_QUEUE_FAMILY_EXTERNAL`).
5. **Guest popups are cut at the panel's edge**, and the cursor shape and input method position do
   not reach the host (version 2's `popups`, `CursorChanged`, `ime`).
6. **The host does not learn which tool sets the guest turned on by default.**
7. **Input is `egui::Event` as JSON**, so both apps need the same egui (version 2: postcard and W3C
   key names).
8. **The guest renders at one sample with no depth buffer.** Running SolidCraft or FieldCraft as a
   guest needs their MSAA and depth formats, for the 3D view's paint callbacks.
