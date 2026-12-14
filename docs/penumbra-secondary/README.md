# Protecting camera hits in the hybrid ray query pilot

An accepted hardware hit can skip a nearer triangle. Checking only misses
and recomputing the reported candidate distance did not prevent that failure.
The changes were small after tone mapping but were actual visibility changes.

## Reproduction

This is a review patch for the private wavefront renderer from #32167 with
the experimental session work from #32387 and #32389. It cannot run on main
without those dependencies. Apply with git apply secondary.patch at the
measured source root and reverse with git apply -R secondary.patch.

Use an isolated process and enable the verified query mode. Keep the
original ray origin. The camera ray starts with a MISS source sentinel.
RT_SECONDARY_ONLY=1 takes the original intersection for that sentinel.
Do not change the shadow path. Keep the original fallback for uncertain
query hits, misses, medium state, split origins and compensated departures.

| Test | Query mode | NEAREST | RT_SECONDARY_ONLY | SOLIDCRAFT_PRIVATE_PAIR_REPLAY |
|---|---|---:|---:|---:|
| Reference | off | 0 | 0 | 1 |
| All eligible hits | verified | 1 | 0 | 0 |
| Secondary hits | verified | 1 | 1 | 0 |

Compare at 3840 × 2160, 32 samples, depth 8, seed 21027. Render the
same 256 × 128 region at (1792,1152) on three consecutive poses. Repeat
in reverse order. Time separately from instrumented hit comparisons.
Use timestamps around generation, intersection, replay, shading,
shadows and accumulation. Summed GPU time excludes setup. Wall time
includes per-job initialization and shader compilation but excludes
the initial CAD document load and encoding. Reversing the order in one
process does not clear pipeline caches. Compare all four linear channels,
then apply the original ACES fitted curve, zero EV and sRGB quantization.
The model is private. A different scene must be measured independently.

## Diagnosing the discrepancy

In a separate shader run, take the classic ray path, compute both hits for
the same input ray and record disagreements only when hardware would
accept its answer. Compare primitive ID, distance, occurrence and packed
material fields before shading. Seven pixels differed across 98,304 tested
pixels. All seven had a different occurrence and different shading data.
Six were camera rays. None of the seven reference hits was a marked glass
contact. The comparison covers accepted nearest hits, not every shadow ray.

After protecting the camera, one linear pixel in the middle view differed
by at most 0.000010041. Alpha and displayed RGB matched on all three
windows. This is not a proof for a whole frame. Keep the feature opt-in.
The timing comparison also changes the replay strategy, so attribute
performance to the combination. The separate replay toggle is studied
in #32062. No scene assets or render outputs are included.
