# Choosing the exact intersection path per tile

One global replay setting regresses some parts of a mixed view. An expensive
second pass wins when few rays need it. Repeating traversal for many rays
can be slower than keeping exact comparisons inside the intersection kernel.

## How to repeat the experiment

This delta targets the private, serial test harness for #32399 at 3ed47f7.
It needs the earlier research renderer and cannot apply to main alone.
Apply with git apply local.patch and reverse with git apply -R local.patch.
The research controller uses a process-wide atomic configuration held
constant for one job. Do not use that controller for concurrent jobs.
The bits are 1 for replay, 2 for nearest query, 4 for camera protection
and 8 for adaptive selection. Use 15 with verified queries, LAB enabled,
the stackless layout and neither indirect queues nor diagnostic counters.
Compare with 1 and LAB disabled in A/B/B/A order, holding pose, samples,
seed and tile order fixed. Run 32 samples at depth 8, UHD raster and
seed 21027. The private model is excluded.

Both paths preserve the camera intersection and can use hardware for
eligible later rays. Keep the existing medium and uncertain-hit fallback.
Create the second intersection entry point in the same shader module and
use the same bind groups. A and B here refer to complete jobs. Within
an adaptive job the first four real samples of each tile use replay,
single pass, single pass, replay. Keep the samples and their random
ordinals. For the remaining samples select single pass if its measured
total multiplied by 1.05 is below the replay total. Reinitialize the
measurements at every tile. No prior image or illumination is reused.

Timing the first four submissions includes scheduling noise. Both kernels
cost more to compile, the decision is based on few samples, and the
per-tile wait can reduce overlap. A slower first job can offset a warm
gain. Compare the total including setup before selecting this mode.
This study covers four native 256 × 128 windows of one view, without
encoding or CAD load. The included reference is the original software
intersection with replay. Do not infer a full-frame or video saving.
