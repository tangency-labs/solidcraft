# Penumbra Tiled Final: retain validated trace preparation

The [candidate](retain-prepared-input.diff) is not applied. It adds a
work-owned prepared input to the existing host reservation and moves the
same tiled trace inputs from validation into execution. It does not create
a second reservation, share a BLAS across jobs or modify the raw-only path.

Built Render and GPU together on a separate copy of the exact review base.
On Radeon and forced llvmpipe the candidate is bit-identical to that base in
16 direct and seven indirect fixture frames per adapter (46 native pairs).
The lease reference separately covers invalid identity, repeated starts,
cancellation and teardown. This is not a measured resource-lifetime win.

Before integration: exercise simultaneous queued revisions, cancellation
during heavy native preparation/launch, allocation failure and peak
retained host/device memory, and exact optical/raster refusal parity on the
dense retained sets. Run these against the proposed merged source, not
against two separately qualified patches.
