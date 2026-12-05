# Native Animation Final: staged CAD owner

## Verified prerequisite

An isolated CPU fixture rendered two 128×96 frames from the existing named
exploded-view evaluator. Both staged poses reported scene generation 15;
authoritative geometry bound X changed from 30 to 60 mm. Preparing and
finishing against each frame's scratch owner produced different full job IDs
and PNG hashes. Each worker waited for its exact `JobHandle::work_released()`.
The original session could not resolve either job; its document serialization
and revision were unchanged. This is native CPU integration evidence, not
evidence of Penumbra Final registration, Radeon EXR export or animation UI.

## Implementation boundary

1. On the UI thread, freeze a clip plan comprising the current saved shot,
   resolved render settings revision, document identity, one native motion
   selector, camera tracks, finite-light slot bindings, and VFS output scope.
   Allocate a distinct sequence owner and cancellation token. Close/reopen
   or a newer request invalidates publication, not an already-owned job.
2. On one worker, sample the bounded native camera and light tracks on the
   requested integer grid. Visit CAD poses once in order, not through a
   per-frame seek that repeats joint/contact history. Use the existing
   read-only pose evaluator; do not import Opus-specific mesh transforms.
3. At each pose callback, create one immutable `staged.scratch()` for the
   renderer owner. Pair it immediately with that index's exact typed inline
   shot and finite-light sample. Assign a unique capture token scoped to
   the sequence and frame. The native document scene generation is checked
   against what was captured but is not a unique pose identifier.
4. Use `render_preparation::prepare(frame.scratch(), Kind::Start, params,
   cancel)` and `finish_retained(&mut frame, ...)` on the same worker owner;
   never finish on the live session. Apply VFS scope in that worker. The
   actual native host/descriptor decides admission. Bound to one in-flight
   frame and free preparation/worker/native completion resources before
   advancing; exact prepared start avoids running a duplicate expensive
   full preflight solely to reconstruct the same packet.
5. On cancellation, retain and cancel the exact submitted job. Wait for
   independent work release before advancing or dropping capture resources.
   Export raw EXR by its exact job with no overwrite, read back its size and
   file SHA-256, then release the frame. Abort on one frame failure with an
   index/capture-specific diagnostic; no PNG fallback, accidental reuse or
   partial movie publication. Only encode after all manifest rows match.
6. First integration test: test host and the real desktop crate, then two
   moving-camera/light Penumbra Final EXRs from a small saved assembly, only
   then full Opus V. Give a transfer/retry path only after authorizing a clean
   new staging directory or verifying a checkpoint under its frozen identity.

Existing native pose selection still chooses one joint/study or one named
exploded view. Composing independent occurrence motion with an exploded
view is a separate native feature, not solved by composing request JSON.
