# Native Penumbra Quick checkpoint audit

Run `node --test tools/penumbra/workspace_checkpoint_gate.test.mjs`.

The manually enabled Penumbra desktop path registers the standard
`wavefront::host()` and submits through the existing ribbon; the tiled
Final host is not registered there. Standard advertises both image modes.
Tiled retains only Final and uses the same public executor ID. A separate
capability signal is needed to distinguish a ready tiled host from an
ordinary Final profile; do not infer 8K or progressive behavior from the
ID alone. Named saved GPU shots preserve their options: production
`cmd/render/jobs.rs` refuses both denoise and indirect clamp when another
executor resolves. Do not silently strip either or migrate the default.

The standard Penumbra producer checkpoints at 3 SPP when target >3, and
at 12 SPP when target >12. Polling can miss intermediate snapshots.
The desktop live owner already drains `work_released()` and performs
image identity validation. Before adding explicit automatic Penumbra
Quick to that owner, address the distinction between provisional
unavailability and render failure: `poll_pixels` currently treats any
`preview_unavailable_reason` as an error. On standard Penumbra, 1–3 SPP
intentionally has no checkpoint, but its eventual completed Preview PNG
is valid. Hold the existing picture until that completion, and never
label it a Final render. Derive target from native captured options once
submitted rather than from request syntax or an assumed 1 SPP fallback.

This headless check uses an archived actual native completion fixture
and synthetic sparse replies following the Rust producer. It does not
change desktop behavior or replace native lease/texture checks.

Accepted checkpoint/completion decisions now carry their exact frozen job,
capture generation, dimensions and SPP target. A retained completion or sample
from an earlier job must never suppress the first valid frame of its replacement;
same-job duplicate checkpoints remain hidden.
