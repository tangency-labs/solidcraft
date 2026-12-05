# Penumbra desktop wiring sequence

Run `node --test tools/penumbra/workspace_capabilities.test.mjs`.
This gate is a headless reference, not a desktop change.

1. Preserve the CAD viewport, ordinary render method/default, saved setup
   schema and current opt-in. The manual path in
   `crates/ui-egui/src/render_workspace_penumbra.rs` enables an explicit
   experimental section with `SOLIDCRAFT_EXPERIMENTAL_PENUMBRA=1`, probes
   `wavefront::host()`, registers it in the Session, and delegates
   explicit Final to the existing ribbon/prepare owner. That constructor is
   already called there; its comment saying that the app does not call it
   is stale. No tiled constructor is connected there.
2. Use the existing desktop live owner in `render_workspace_live.rs`, not
   the manual ribbon or a second queue. Add an explicit opt-in route that
   makes a low-resolution copy of the active shot, sets Preview mode and
   the canonical selector, and leaves persisted setup and CAD picking
   alone. The route requires a ready host and a single available Preview /
   Image / PNG profile with Progressive on that same profile. Metadata is
   not a device probe and is not authority for numerical admission; show
   the concrete preflight/prepare refusal rather than silently fall back.
3. Keep the existing desktop guard waiting for `JobHandle::work_released()`
   through cancellation, workspace exit, device loss and Final deferral.
   The headless RPC lifecycle sees terminal job status, not proof the
   device/resource lease drained; it must not replace this native barrier.
   Keep the existing scene/document identity and exact frame provenance
   guards when copying the visible live frame.
4. A Final / Image / PNG profile need not advertise Progressive. Standard
   wavefront advertises Preview and Final with Progressive; tiled restricts
   its inherited descriptor to Final, strips Progressive and keeps the
   same Penumbra selector. Verify routing and admission before attempting
   to register both implementations under that selector. A composite
   native executor that dispatches based on the resolved image mode is a
   candidate; its per-mode limits and support must not be published as a
   Cartesian union or inferred from the generic descriptor. Raw EXR is an
   explicitly retained result and must be preflighted separately from PNG
   profile support.
5. Native UI acceptance: opt-out and Raster unchanged; unready/unsupported
   labeled; in-flight Quick cancelled and drained before Final; old work
   cannot publish after shot reopen; boxed Preview aspect and CAD picking
   remain aligned; Quick/Final share shot framing/camera; saved shots and
   undo/redo stay unchanged. Software fixture comes first, then native
   GPU/desktop validation before considering a default switch.
