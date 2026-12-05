# Local saved-camera capture producer

## Scope and trust boundary

A saved camera means the named render shot resolved from an immutable document
or Workspace snapshot, not a camera fitted to extracted glass/support geometry.
Capture only to explicitly selected private scratch storage, without publishing
raw data, buffer digests or coordinates. Record the original input document and
named shot, Workspace generation and capture epoch independently. If a render
submission does not have those values, classify it as a synthetic/test capture.

## Concrete producer seam

1. At the resolved shot handoff to `ImageHost::submit_prepared`, bind the
   document/revision, named job/camera, and monotonic scene generation. Build
   a typed diagnostic-only sink under a local qualifier; do not make a new
   backend selector or public command at first.
2. At `film.rs::prepare_trace_inputs`, camera, lowered geometry and film
   dimensions come from the same immutable preparation, using the same
   floating origin. The exact mesh-separation check runs **before**
   `camera_window_at`. An unsupported whole Opus scene may be refused
   before any valid runtime camera/geometry pair exists; return that refusal
   honestly and keep normal admission unchanged. If a separate retained-pair
   experiment reuses the saved camera projection, record both distinct
   lineages (authored camera source and diagnostic scene) and do not call it
   an admitted full-scene dispatch.
3. At `core.rs::Run::new`, after the actual `pack` / `LayoutCache::pack`
   branch, capture the complete camera uniform preimage plus the exact ordered
   triangles and BVH bytes from the same packing result, not a second
   traversal or re-sort. Attach the floating origin/rebase, full sampled
   dimensions and both geometry pins to the existing host-level capture
   identity. Calculate SHA-256 from the exact buffers being uploaded. The
   ordinary CPU-preparation side can validate and stage these buffers without
   launching a render, but such staging is not a GPU dispatch receipt.
4. For a real qualifying dispatch, also track `Run::reset_tile`'s entire
   camera buffer update and `Run::pass`'s ordinal write at byte offset 124,
   then emit the effective camera bytes immediately before `primary`,
   identified by actual tile/sample and capture epoch. Do not retain mutable
   shared references to buffers while collecting them. Test the consumer with
   `optical_camera_dispatch_receipt.py`, comparing independent captures,
   not feeding the reconstructed bytes straight back as the actual payload.
5. The gate must preserve the production `right.w=1.0` Sobol selector,
   aperture/focus, projection, seed and full film; only tile dimensions,
   tile origin and scheduled sample ordinal may differ. Test 1x and 2x sample
   coordinates, and reject swapped jobs/scenes, target/rebase changes,
   wrong ordinal, PCG substitution and publication of diagnostic as authored.
   Preserve both sides of any sampled-vs-output pixel mapping and commit no
   production settings based solely on this prototype.
