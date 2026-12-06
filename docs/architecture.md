# Architecture

<!-- ANCHOR: architecture -->
| Layer | Crates | Role |
|---|---|---|
| L0 | `geom`, `kernel-api` | vectors, planes, profiles, meshes and their measures; the kernel interface: the trait a kernel's adapter implements, its operations, inputs and errors ([design](design/kernel-layer.md)) |
| L1 | `sketch`, `kernel`, `render`, `dynamics`, `feature-contact` | constraint solver and profiles; the B-rep kernel boundary: the router behind the kernel interface and solidcore's adapter, the only crate besides `smlib` that reaches solidcore beyond its record types; product rendering (render jobs and their backends) on the shared viewport renderer; multibody dynamics (rigid bodies, joints, forces, time integration); contact sets' check of flat parts (plates, pins, stepped parts) on their exact outlines |
| L2 | `doc` | parameters, expressions, the feature timeline and its incremental evaluation |
| L3 | `io`, `exchange` | design files, STL/OBJ/STEP/3MF export, STEP and 3MF/STL/OBJ/glTF import features; the versioned snapshot analysis tools read designs through (`exchange` uses `io`; docs/formats/exchange-snapshot.md) |
| L4 | `engine` | the session and the command registry (everything is a command) |
| L5 | `gpu`, `ui-egui`, `mcp` | the GPU path tracer and SolidCraft's GPU environment over the shared viewport renderer; the swappable desktop front end; SolidCraft's MCP tools (headless or bridged to the app) over the shared `mcp-server` |
| shared | `color`, `ui-registry`, `ui-intent`, `ui-text`, `theme`, `ui-kit`, `space-mouse`, `look`, `mcp-server`, `control`, `control-egui`, `viewport`, `viewport-gpu`, `viewport-egui`, `window-gpu`, `views` | crates other front ends use: they depend only on other shared crates, solidcore and external crates (UI toolkits included), any crate may use them, and `cargo xtask shared` builds and tests each one on its own. The viewport renderer is three: `viewport` (camera, pictures, CPU rasterizer, shading), `viewport-gpu` (its wgpu pipelines and plan evaluation) and `viewport-egui` (the viewport in an egui window). The UI kit (`ui-kit`) holds the tokenised controls and the components built from them (ribbon, app bar, history and navigation bars, view compass, preferences window, start page, window chrome, theme files), drawn from data the host installs or passes. SolidCraft's look (`look`: its icon masters and colour roles, code-drawn glyphs, IBM Plex faces and built-in themes) is a shared crate too, so SolidCraft and other hosts install the one copy. A crate below L5 reaches no UI toolkit or wgpu through them, or any other way: `cargo xtask layers` follows workspace dependencies to check it. The toolkit-free shared crates (`color`, `control`, `panel-layout`, `ui-intent`, `ui-text`, `viewport`, `views`) reach no UI toolkit at all, through normal or build dependencies (docs/design/ui-architecture.md D10) |
| apps | `solidcraft`, `solidcraft-cli`, `ui-kit-gallery` | desktop app, headless CLI, the UI kit's component gallery (docs.solidcraft.io/kit/) |
<!-- ANCHOR_END: architecture -->

How the layers, the shared crates and the solidcore seam fit together, with what enforces each rule: [layers.md](layers.md).
