# Canvas trace resolution and work lifecycle

This stage extends the region preview API with a working resolution choice. It
builds on raykholo's Canvas to Sketch foundation and CoolAlien999's independent
region contribution. ChatGPT and ChatGPT Work assisted implementation, tests and documentation.

## Compatibility and resolution

`canvas.to_sketch` accepts an optional integer `resolution`, from 1 to 40000000.
Omitting the field keeps the existing 512-pixel command default. Existing `at`
and global-tolerance calls remain available. A smaller source is never enlarged.
The decoder and Triangle resize are unchanged; the former constant becomes the
requested limit. Existing contour filtering is unchanged in this stage.

The interactive proposal starts at Source image. Its Resolution tool option
also offers 512, 1024, 2048 and 4096 pixels. Selecting 512 restores the previous
working grid. This default change requires a maintainer decision before readiness.
Resolution is transient tool state, not an app-wide preference or saved feature.
Created sketches retain their ordinary saved geometry. No design-format migration
is introduced by this tool option.

## Cache and display

`PreparedTrace` records its requested resolution. Both preview keys and layout
keys include resolution. A request at another resolution cannot reuse incompatible
RGB pixels or masks. Preview and final trace use the same flood and placement rules.

Display composition respects the device's maximum texture size. Coverage pooling
keeps every selected source pixel represented when a smaller display texture is
needed. Display pooling does not change the selected working grid or final geometry.
Large native overlays are composed beside the window, including active-row recolouring.

The load indicator adds the latest mask-preparation and overlay-composition durations.
Mask preparation can include decoding. Recolouring can reuse masks and update only
composition time. Texture upload, drawing and the whole input-to-display path are
not measured. The provisional thresholds are below 100 ms, 100–500 ms inclusive,
and above 500 ms. No quality reduction or hardware restriction is selected automatically.

## Native final tracing

The larger native trace uses the existing scratch-session computation API. The
worker returns `ComputedCommands`; it does not mutate the live design. Acceptance
checks the current design revision and applies the command as one undo transaction.
Another design edit makes an older result inapplicable. File-operation guards are
retained. A disconnected worker or failed launch is reported in the card.

The card disables region editing while its final calculation is pending. Closing
the card drops the result receiver. The calculation may finish after cancellation,
but it cannot apply itself or reopen the card. Rapid close/reopen overlap has not
been exhaustively stress-tested.

## Resource bounds and historical measurements

The existing 40-megapixel decode and 64-region bounds remain. They are not a working
memory budget. Image content, overlaps, contours and an existing design affect cost.

The preserved complete candidate completed one simple native 8000 × 5000 image with
64 regions. It produced 512 curves and 64 profiles. Final tracing took 6.322 seconds;
sampled peak process private memory was about 6.63 GiB. This is historical evidence
from one workload and machine, not a performance ceiling or a result for this extraction.

An exact flood-core WASM probe in Edge measured three uncached 4096 × 2048 batches
with 20 regions. Times were 198.6–262.3 ms, median 209.0 ms. Queued timers were delayed
198.7–262.4 ms. Active-only regeneration took 10.4–14.5 ms, median 14.1 ms. Seven browser
Long Tasks were observed, with a maximum of 262 ms. The probe excludes image decoding,
composition, GPU work, final contours and UI routing. These are not full-web-app timings.

At 40 megapixels and 64 byte masks, preview RGB, retained masks and fresh final RGB
alone total 4,480,000,000 bytes. This exceeds one wasm32 memory's 4 GiB capacity.
It is a source-derived capacity limit, not a deliberately triggered browser crash.
That maximum combination cannot be guaranteed with the current buffer lifetimes.
This does not justify a new arbitrary native cap.

The browser path remains synchronous. Workers may improve responsiveness but can
duplicate data. They do not automatically solve memory peaks. Cache lifetime,
compact storage and allocation reuse need separate design and testing. No such
rewrite is part of this extraction.

The [shared contribution discussion](https://github.com/tangency-labs/solidcraft/discussions/24670)
records the complete candidate, historical evidence and outstanding decisions.
PR-specific results must identify the tested commit and distinguish executed checks
from pending native, Linux/macOS, browser, cancellation and format/image coverage.
