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

An explicit numeric override of a clean saved GPU shot now requires its
exact `render.settings.get` named snapshot. It uses the engine's inline typed
`settings.job` variant, cloning the full record and changing only selected
quality fields (no top-level quality overrides). This preserves embedded HDRI,
transparency, denoise/clamp, output flags and authored bindings, even when
preflight later refuses the shot. Native named setup launches still pass only
the name and explicit executor. A dirty untyped runtime draft must preserve
explicit transparency and cannot claim to carry a saved HDR via an unsupported
top-level `hdr` token. This headless contract does not switch the native
editor; a portable dirty editor draft should use the existing typed snapshot
builder, while genuine temporary path/ordinal bindings need the runtime bridge.
