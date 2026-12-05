# Saved shot and advanced preset request boundary

Run `node --test tools/penumbra/workspace_preset_gate.test.mjs`.

The isolated reference follows the disjoint launch forms in
`crates/ui-egui/src/render_workspace_penumbra.rs::request`. Without a
manual override, a clean persisted GPU shot remains authoritative, so
the engine receives the shot name and explicit executor only. A dirty
draft or manual override instead uses a detached transient request and
never modifies, overwrites, or migrates the saved shot.

Advanced numeric quality is restricted to SPP, depth, and supersampling.
It cannot change the scene, executor, or queue replacement policy. The
shape limits are the public RPC bounds, not a promise the GPU executor can
admit them. In particular, keep any authored denoise intent intact and
show the native preflight refusal rather than turning it off invisibly.
The reference tests exercise request construction only; they do not
connect presets to the desktop.
