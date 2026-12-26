# Canvas region previews

The Trace Region card displays the connected colour regions that will be passed to
`canvas.to_sketch`. This extends raykholo's Canvas to Sketch implementation. CoolAlien999
contributed the extension with assistance from ChatGPT and ChatGPT Work.

## Selection and placement

`PreparedTrace` decodes a PNG or JPEG with the command's existing decoder and
512-pixel working limit. Immutable reduced RGB pixels are shared through `Arc`.
`mask` calls the same four-connected flood function as the tracing command.
`TracePlacement` maps image pixels and canvas-plane points in both directions.
The command and preview use this mapping for free and sketch-anchored canvases.

No resolution parameter, selection modifier change or contour-policy change is
introduced here. The legacy command inputs and current image decode limit remain.
Existing small-outline filtering still applies to the final sketch. A selected
preview pixel is therefore not a promise of a separate final curve.

## Cache and work lifecycle

`CanvasPanel` shares a transient `TracePreview` cache when the card is cloned.
A request key includes the source identity, transform, optional anchor frame,
picked points and their tolerances. The interactive slider still changes all selected
regions together, and newly picked regions inherit its current value. A separate layout key omits tolerances.
Unchanged seed/tolerance pairs reuse their masks.

On native targets, one worker at a time prepares the image and masks outside the
window thread. The window polls its result without blocking. An obsolete result
can supply reusable image data, but cannot masquerade as the latest tolerance.
The latest request is scheduled after the running request completes. A changed
selection layout cannot display the previous layout's masks. With an unchanged
layout, the previous preview can remain visible while a new tolerance is computed.

Closing the tool drops its receiver and transient cache ownership. A running
bounded preview may finish; it cannot change the document or reopen the card.
The final Trace action still runs the existing command and does not adopt preview
geometry. No preview setting is written to a design file.

On wasm targets, preview preparation remains synchronous at the existing working
resolution. No Web Worker implementation or browser responsiveness guarantee is
claimed. The complete candidate's browser timings do not validate this extraction.

## Rendering and panel layout

Theme tokens provide a five-colour palette. The active region has stronger alpha
and is composed last, without accumulating alpha where masks overlap. Numbered
rows and pick markers remain available when colours repeat.

Both GPU and CPU reference-image paths draw the same overlay on the same canvas
quad. The CPU texture is updated in place and released when the tool closes.
The overlay has a separate texture identity from saved canvases. Official canvas
visibility and occurrence-placement filtering is preserved: each visible assembly
occurrence receives its own correctly positioned image and overlay.

The region list uses the remaining workspace height, then scrolls. Actions align
on the right. A reserved status row prevents loading/error changes from moving the
tolerance slider. This layout does not add another outer UI host.

## Validation scope

Tests are kept in the existing canvas engine, browser canvas and reference-image
test modules. Reused tests cover flood rules, the 512-pixel limit, transformed and
anchored placement, mask reuse, overlap colours, both render paths, stale worker
results, stable status layout, growing lists and texture lifetime.

Execution results are reported in the PR; listing a test here does not claim that
the extracted branch has passed it. Native screenshots, wasm compilation and full
CI must be reported separately. Known global Windows build failures are not
silently treated as successful checks.
