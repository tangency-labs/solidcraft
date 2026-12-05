# Penumbra Tiled Final: retain validated trace preparation

The [original candidate](retain-prepared-input.diff) is now integrated in experimental
Tiled Final on the umbrella branch. The historical patch no longer applies
to that same updated source. It adds a
work-owned prepared input to the existing host reservation and moves the
same tiled trace inputs from validation into execution. It does not create
a second reservation, share a BLAS across jobs or modify the raw-only path.

Built Render and GPU together on a separate copy of the exact review base.
On Radeon and forced llvmpipe the candidate is bit-identical to that base in
16 direct and seven indirect fixture frames per adapter (46 native pairs).
The lease reference separately covers invalid identity, repeated starts,
cancellation and teardown. This is not a measured resource-lifetime win.

A separately compiled combined build also filled the host budget with
eight prepared, unsubmitted 4K requests (2,136,193,888 ledger bytes), refused
the ninth, and released all bytes after drop on both devices. A wrong-host
submission and a cancelled token preserved the unconsumed slot; a pair of
small queued jobs completed or cancelled as intended, with no cancelled
frame and no leaked credit. Its four detailed fixed-origin image exports per
adapter match the prior raw master and PNG bytes. Reproduce the bounded
experiment using the `penumbra_tiled_prepared_lease` native example.

Dense cancellation during preparation, measured process and GPU memory,
persistent cache and broader optical/raster parity remain pending. The
ordinary desktop route and renderer default do not change.
