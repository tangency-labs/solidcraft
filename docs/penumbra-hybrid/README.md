# Hybrid visibility for mixed glass scenes

One dielectric should not rule out hardware ray queries for every other ray.
This is the measured prototype delta for a research renderer. Its private
shadow-query and retained-crossing dependencies are absent from main.
The patch is for review only. No product files or defaults change.

## Decision per segment

- Shadow rays can confirm an opaque blocker after the original triangle test.
  Preserve the transmitted shadow path. Unresolved optical shadows fall back.
- Keep medium state, compensated departures and uncertain candidates on the
  original path. Route opaque candidates through a non-opaque Vulkan query
  and check distances in Penumbra. Near edges, material contacts and close
  competitors fall back to ordinary traversal first. Escalate unresolved
  pairs through the existing exact comparison path.
- Fast misses remain approximate. Barycentric and distance guards are
  heuristics. They cannot detect an omitted edge when the query yields no
  candidate. This is not a certified replacement for final rendering.
- Admission uses device capabilities, buffer limits and three vertices per
  unindexed primitive. The free-memory snapshot and 256-byte estimate are
  provisional. Rebuilds and upload costs still apply to every image.

## Evidence

RX 9070 XT on RADV, same executable, poses, materials, seed 21027 and native
3840 × 2160 sensor at 32 samples and depth 8. Each row in timings.csv covers
a 256 × 128 crop. For each view the session prepared CAD once outside the
four wall clocks. Trials ran in off, rt, rt2, off2 order. The first pair
includes pipeline startup. The second benefits from warmed caches. These
effects cannot be separated from order with this design. GPU span includes
all stages. Preparation is included in wall time. No encoding is included.

Views 81 and 82 used the base material path. Views 105–107 used stackless
traversal and pair replay on both sides. Linear hashes match within each
mode across repetitions. Compare rt2 against off2. Only view 81 is bitwise
identical across modes. In view 106 a separate counter run matched the RT
hash and resolved 2,321,443 of 3,159,621 surface queries on the fast path.
526,229 of 914,082 shadow queries confirmed a blocker there. 124,354 surface
queries ultimately needed pair replay. Sending every uncertain ray straight
to the second kernel instead increased replay time from 21 to 1,787 ms in
another region of this view.

A separate 528-triangle scene with analytic glass and camera motion gave
11.460 vs 8.877 seconds and 11.381 vs 8.901 seconds for the same full 4K
32-sample image after warmup, in opposite orders. 57 pixels changed by at
most eight PNG levels. These numbers cannot predict a complete animation.

## Reproduction limits

On the frozen shadow-query pilot only, check and apply hybrid.patch with
git apply. Install the experimental token in an isolated test process before
device creation. Set SOLIDCRAFT_PRIVATE_RT_SHADOW=preview, NEAREST=1,
SOLIDCRAFT_PRIVATE_PAIR_REPLAY=1, ASTRA=B and RT_FREE to available bytes.
Set LAB false, true, true, false between completed jobs. Keep the device
exclusive and use the same scene and sample order. Compare linear RGBA f32
little-endian bytes before display mapping. Reverse with git apply -R.
The private scene and pilot binaries are excluded. Reviewers without them
can recompute savings as 100 × (1 − rt2.wall_s / off2.wall_s) and check
the hashes. The independent [contact probe](https://github.com/tangency-labs/solidcraft/pull/32166)
tests candidate enumeration without the pilot.

[Ray traversal](https://docs.vulkan.org/spec/latest/chapters/raytraversal.html)
defines candidate handling. [pbrt-v4](https://github.com/mmp/pbrt-v4/blob/20e41fd83789f12550e2c31b2047898c9e20e46c/src/pbrt/wavefront/integrator.cpp)
illustrates separating intersection and material evaluation. See also
[pair replay](https://github.com/tangency-labs/solidcraft/pull/32062).
