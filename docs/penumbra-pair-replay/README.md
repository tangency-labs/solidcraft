# Penumbra pair replay on a Radeon RX 9070 XT

Glass can slow down rays even when few intersections need an exact decision.
This study moves pair comparisons out of the first traversal. Keep this option
for expensive mixed meshes with sparse comparisons. Dense contact views got
slower. No application defaults or production shaders change in this PR.

## What was measured

On the frozen Selene pilot, A and R shared the stackless BVH, executable,
camera, seed, native 3840 × 2160 resolution, 32 samples and depth 8.
Values are seconds in A / R order regardless of launch order. CPU preparation
precedes render, which includes internal setup. These historical full frames
are separate from the new timestamped region runs.

| Frame | Order | CPU | Render | Total | Render saving |
|---|---|---|---|---|---|
| 106 | R then A | 34.89 / 35.99 | 1032.81 / 363.62 | 1067.71 / 399.61 | 64.79% |
| 106 | A then R | 35.64 / 35.13 | 1032.00 / 362.16 | 1067.64 / 397.29 | 64.91% |
| 107 | R then A | 34.65 / 34.72 | 1063.12 / 361.96 | 1097.77 / 396.68 | 65.95% |
| 81 | A then R | 34.84 / 34.71 | 182.61 / 181.63 | 217.45 / 216.33 | 0.54% |

Shared linear SHA-256 per frame, including both orders of 106

~~~text
106  3a7f4b718dc00a60cc2d4e76cd469865e16afcf42f30d73ca2a32fb4ef7d8a4f
107  773244295577c03315cb67761b328ed6952c31568e59c3ba53afb1e40fe6e012
81   89faf9c74896851e151f941bc4a958da66b61d8bca2f60e2669677e817a5d29b
~~~

The full-frame control had dielectric bindings removed. Frame 107 was measured in one order only.

The control used the base shader. Its timing difference cannot be attributed
to replay. No whole-video estimate follows from these frames.

## Why the crop understated the gain

A compares inside the traversal. R keeps the original distance limit and
box margins. On a pair request, including recovery, fast_compare returns 4.
The shader sets bit 0x40000000 on the stored ray and exits before committing
local changes. At each mixed bounce a second dispatch covers the entire input.
Unmarked lanes exit. Marked lanes clear the flag and retrace from the original
state with the original comparator before shading. The comparator tries
intervals first and uses exact arithmetic only for inconclusive intervals.
One marked ray can request several comparisons. An earlier 1/1024 sample of
106 counted 3,018 queries, 1,512,348 boxes, 67,128 leaves, 238,961 triangle
tests, 6,381 candidates with a previous hit, 1,728 opposite-class candidates,
330 primary comparisons and one exact fallback.

RADV compiler output on Mesa 26.3.1, with raw scratch values and theoretical
subgroups per SIMD. The driver warned about Vulkan conformance in synthetic runs.

| Stage | VGPR | SGPR / VGPR spills | Scratch | Subgroups/SIMD |
|---|---:|---:|---:|---:|
| A | 252 | 6832 / 25 | 1900544 | 6 |
| R fast | 144 | 21 / 0 | 0 | 10 |
| R replay | 252 | 6834 / 25 | 1900544 | 6 |
| Q fast | 192 | 22 / 0 | 0 | 8 |
| F fast | 252 | 7630 / 0 | 0 | 6 |

The split removes register and scratch demands from ordinary rays. These
statistics cannot measure actual occupancy, divergence, cache misses or stalls.
The region timings below measure the net effect. Each 256 × 128 region starts
a fresh film at seed 21027. Labels p10, p50 and p99 identify regions selected
by earlier timings. They are distinct from within-run sample percentiles.

| Region (x,y) | Marked / active | GPU saving, forward / reverse |
|---|---:|---:|
| roi (1792,1152) | 124352 / 3159623 | 5.26 / 5.08% |
| p10 (3328,640) | 2 / 2072527 | 78.41 / 77.85% |
| p50 (1792,256) | 9 / 3984979 | 77.63 / 77.41% |
| p99 (1280,768) | 1873 / 3718752 | 63.02 / 63.31% |

Replay took 4.66 of 7.50 seconds in roi and about 21 of 888 ms in p50.
The first bounce of p10 and p50 had zero marks and took 0.534 and 0.521 ms
respectively for 32 second dispatches including the flag checks. In roi the
last bounce had 5,771 marks against 70,267 on the first yet spent longer in
replay. Counts alone miss traversal length and how lanes group together.
No weighting of these four regions was used to infer full-frame savings.

## Experiments that did not generalize

- Q reserves outgoing slots atomically, copies 12 bytes for an indirect
  dispatch of groups of 64, then clears the counter before shading. Overflow
  falls back to the full input with flags. Q took 14.866 and 14.820 seconds
  in roi against 7.475 and 7.518 for R. About 12 seconds went to the second
  stage. Atomics, reordered rays and indirect dispatch changed together.
  A stable block scan remains untested.
- F bounds the 27 input components by 2^17 and expands intervals outwards,
  accounting for subnormal flushing. Uncertain determinants, invalid results
  and intervals spanning a tie retain the fallback. It cut roi marks to
  1,840 but raised fast-stage instructions from 37,587 to 82,493. Even p50
  with zero remaining marks took 4.43 seconds against 0.89 for R.
- Two analytic boxes bypassed the mixed shader. Splitting each triangle in
  three yielded closed meshes of 36 triangles each, glass from (-4,-3,-4)
  to (4,4,4) and opaque material from (-2,0,-2) to (2,6,2). At native 128 × 96
  and 192 × 128, the oblique view lost 19.07% and 18.18% with R. The wide view
  lost 10.30% and 8.77%. The front view changed sign. The BVH was 1,504 bytes
  against 43,891,936 for Selene. Three x offsets around 2 (±0.0002 and zero)
  test a moving edge locally. They cannot establish video-wide stability.
- With the opaque face at y = -3, then shifted by -2^-22 and -10^-5,
  all 393,216 primary rays repeated even with F, half of all queries.
  Positive gaps of the same sizes failed optical clearance admission before
  rendering. They have no image result. A dense software render timed out.
  Forced capacity one matched the reference EXR and PNG in all twelve
  synthetic views. Matching pixels cannot prove every internal crossing.

A future selector could compare stratified samples including setup, require
repeatable savings and hold the choice stable while the geometry and material
classification stay fixed. No selector has been validated here.

## Reproduce the portable checks

Run in this directory with Python 3, Rust 2024 edition and Vulkan llvmpipe.
Use radeon instead of software only on an idle RX 9070 XT with RADV.

~~~bash
set -eu
python3 report.py
python3 -B stress.py
d=$(mktemp -d)
mkdir "$d/src"
cp native.rs "$d/src/main.rs"
cp oracle.py *.wgsl "$d/"
cp ../../../Cargo.lock "$d/"
cd "$d"
python3 oracle.py
cat > Cargo.toml <<'TOML'
[package]
name="pair-study"
version="0.1.0"
edition="2024"
[dependencies]
wgpu={version="30",default-features=false,features=["std","wgsl","vulkan"]}
pollster="0.4"
TOML
cargo run -- software bounded.wgsl normalized.wgsl
~~~

The CPU stress test made 10,240 checks against integer signs derived from
input bits, including edge, vertex, grazing, crossing, overlap, gap, one-ULP,
contact and out-of-range cases in both orders. It certified 2,276 and deferred
7,964 with zero incorrect certifications. The queue model passed 250 cases
covering zero to 32,768 rays, shuffled order and capacities including 0, 1,
63, 64 and full size. On both Vulkan devices bounded certified 1,160 of
4,608 and normalized certified 2,137. Both exact outputs matched the oracle
throughout. Only bounded was used in F.

## Reading the evidence and porting the prototype

[results.json](results.json) contains 43 runs. Keys combine suite (z regions,
c independent mesh, t contact, o overlaps), mode and repetition. Each suite
used one binary in R A Q F then F Q A R order. D and FD are untimed counter
runs. O forces overflow. Ignore diagnostic wall times. Each bounce vector
alternates active and marked counts for diagnostics, otherwise first and
second GPU milliseconds summed over 32 samples. A has an empty second marker.
GPU totals include intervening work. p50/p95/p99 describe 32 samples, so p99
is the maximum. Wall, CPU, prep, prepare and render are seconds. Region setup
is shared across four views. Synthetic render includes prepare_submission and
pipeline creation but excludes file saving. RSS, sampled VRAM and its increase
are MiB. SHA values cover linear region buffers or synthetic EXR files.
Two orders cannot establish confidence intervals.

The [two-file patch](pilot/pair-replay-opt-in.patch) targets the frozen
stackless pilot. Its retained_crossing.rs and private_timestamp.rs dependencies
are absent from main. Do not apply it directly to main. The private scene,
renderer snapshot and binaries are excluded. The full timings therefore
require access to the matching pilot. Patch application, reversal and linking
were checked on a disposable pilot copy. For that base only, use
`git apply --check pair-replay-opt-in.patch` then `git apply pair-replay-opt-in.patch`.
Keep ASTRA=B for both variants and set SOLIDCRAFT_PRIVATE_PAIR_REPLAY to 0
or 1 before device creation. Revert with `git apply -R pair-replay-opt-in.patch`.

[pilot/instrument.py](pilot/instrument.py) records the separate experimental
edits to the instrumented pilot. It reads orig/crates/gpu/src/wavefront and
writes to a disposable work copy with astro_gate.wgsl beside the shader
builder. The three Rust scene drivers in pilot require the pilot's Rust
dependencies and take a new output directory. Their source is included for
review of geometry and camera choices. The harness is outside the product.
The frozen full-frame executable SHA-256 was
`9338718c05c0a345ebde1c403be692b022ec2cd5e66780c75de93b52ad990645`.

## Primary sources

- [Laine, Karras & Aila, Megakernels Considered Harmful (2013)](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus) motivates separating divergent work and measuring register cost.
- [Merrill & Garland, Single-pass Parallel Prefix Scan with Decoupled Look-back (2016)](https://research.nvidia.com/publication/2016-03_single-pass-parallel-prefix-scan-decoupled-look-back) describes scan-based compaction. Q used atomic reservation.
- [AMD GPUOpen, Occupancy explained](https://gpuopen.com/learn/occupancy-explained/) distinguishes theoretical limits from measured occupancy.
- [Shewchuk, Adaptive Precision Floating-Point Arithmetic and Fast Robust Predicates for Computational Geometry (1997)](https://www.cs.cmu.edu/~quake/robust.html) motivates certifying a sign before deciding. The paper does not establish correctness of these WGSL implementations.
