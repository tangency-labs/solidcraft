# Incremental planar atlas uploads

In the #32387 experiment, camera-relative data and texels live in the
same storage buffer. A view change invalidated a whole-buffer equality
test even with unchanged maps. Keep the coordinate origin unchanged.
Compare actual words and send the contiguous span from the first to the
last changed word, including any gaps.

This research patch depends on the private persistent renderer. It changes
only texture residency. Use one device, PENUMBRA_RT_PERSISTENT=1, and
two consecutive poses with the same texture set. Compare the log entry
for the second atlas and the complete float RGBA tile against the same
two poses on the unmodified base. Apply with git apply atlas.patch from
the measured root. Reverse with git apply -R atlas.patch.

A job takes the buffer out of the device slot. Concurrent work must allocate
its own buffer. Only a released job on a healthy device can return a lease.
A size change gets a new allocation. An identical atlas requires no write.
The experimental ceiling for this retained CPU mirror is 128 MiB.
This approach still assembles the CPU atlas, compares its contents and keeps
a host copy. Scattered changes can require a near-full upload.

## Evidence

RX 9070 XT on RADV, native 3840 × 2160, two consecutive 256 × 128 windows,
32 samples, depth 8, seed 21027. The second update wrote 12 bytes starting
at byte 16272 instead of initializing 8407088 bytes. Both windows matched
the hybrid reference exactly. These are logical upload bytes. They exclude
driver padding, cache effects and unrelated scene uploads. No end-to-end
timing gain claimed. Full-frame texture edits and device loss remain
integration tests.
