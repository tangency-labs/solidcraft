# Render Workspace RPC replay

Run `node --test tools/penumbra/workspace_rpc_adapter.test.mjs`.

The fixture is a reduced replay of real `render.preflight` and
`render.status` output from `crates/gpu/examples/render_v2_image_job.rs`
on RX 9070 XT (640 x 460, 48 SPP). This test issues **no GPU work**;
`execute` is a recording transport. The Final-row fixture is deliberately
synthetic: it changes the profile tag to exercise UI decision logic, and
does not qualify a native Final executor or wire the desktop.

Quick uses a bounded explicit Preview; Final sets `settings.mode: "final"`
and opts in to retaining the raw EXR. Preflight and start send the same
non-replacing request and check their native resolved executor, profile,
and scene generation. The expected generation is UI bookkeeping, not a
request parameter supported by this RPC. A successful but mismatched start
is still a real job; track it until terminal and cancel it by the returned
triple, passing that response through the live scheduler to retain the
slot. Final export requires exact captured generation, job and retained
master and cannot implicitly export the currently selected stale result.

Transient setup only: the native request has no serialized saved job in
`settings`, because that method owns its own quality and cannot be mixed
with top-level quality overrides. UI adapters for persisted jobs must use
the saved-shot form separately. Preflight and start must echo intended
output width and height, SPP/depth when explicitly chosen, supersampling,
denoise and raw retention. The native status elides default supersampling
1; an omitted value never satisfies a request for 2. A mismatch before
submission refuses to start; a mismatch after submission exposes its
exact job for cancellation rather than discarding it.

Final export requires a completed native Penumbra image, retained linear EXR
and matching frame identity, dimensions and provenance. The adapter snapshots
the status receipt, requests exactly one no-overwrite write for the same job,
then requires the destination, byte count, colour/alpha convention, master hash
and parent frame to agree with the native write receipt. A discrepant reply is
not an export success and is never automatically retried: the file may already
exist and should be checked. The Node suite replays metadata and negative
controls; it does not write an EXR or qualify a desktop Final run.

For a native animation Final, the separate `verifyNativeAnimationFinal`
contract binds each staged EXR to its clip index, original capture, exact
native job and destination. Before sequence encoding, the caller must compare
each export receipt with the independently reread file size and SHA-256, using
canonical staging paths. Reusing an earlier frame's job or destination is
refused even if the bytes and dimensions are correct. Equal hashes for
correctly submitted static frames are allowed. The adapter does not write or
encode the sequence, and these checks do not qualify a GPU run.

Earlier in the sequence flow, `assembleNativeFinalBatch` pairs each typed
inline Final request with the independently staged CAD capture. A shot is
bound to the animation's document, capture generation and render revision.
Only the camera and authored position/RGB channels of declared, frozen
finite-light slots can change; non-animated lights, emitter shapes, HDRI and
material/optical intent remain untouched. Reused animated scene handles and
cross-frame or stale-rig receipts refuse the batch. The caller must dispatch
each request against its returned staged scene handle and verify the actual
scene generation; using the live editor's session would not provide that
guarantee. This is a staged-request contract, not execution or a rendering
benchmark.

Native scene generation alone does not distinguish animation poses. Two
native exploded poses rendered by a CPU fixture had the same document
revision, different geometry and distinct worker job-session owners. The Final
sequence gate accepts repeated scene generations, but requires a separate
native job-session owner and a unique scratch capture handle for each frame,
including a per-frame scratch of static CAD geometry. A higher job serial in
the same owner cannot establish frame isolation.
