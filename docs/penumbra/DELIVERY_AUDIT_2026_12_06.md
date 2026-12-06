# Penumbra delivery audit — 2026-12-06

Baseline: integrated draft `711b219e75`, compared against the requested
delivery intent and [research queue](IMPLEMENTATION_RESEARCH_QUEUE.md).
GitHub main observed at `fa04abdc12f4`. This is not a merge approval.
**Verified** means the particular control passed; **in progress** means
there is an implementation or witness but not a product sign-off.

| Rank | Track | Verified at baseline | In progress / next acceptance gate |
| --- | --- | --- | --- |
| 1 | Optical contacts | Retained exact predicates, camera-frame packing retry, and two-order Radeon crop with the real pair and two receivers (identical EXRs). | Ordinary Final rejects the toroid/support crossing. Route general event ownership into normal transport with exact same-boundary handling; qualify crossing, genuinely shared, nested, near-hit and invalid controls on both adapters. |
| 2 | Optical material closure | Explicit sampled conductor n/k and authored GGX roughness are accepted by the narrow witness. | The saved RGB metallic finish does not identify an alloy. Validate reference Fresnel/Beer and energy first; a labeled opt-in approximation is not an exact master. |
| 3 | Lighting and caustics | Original 11 light descriptors and the saved constant environment evaluated in a small retained witness; multiple matte receivers and body-order checks pass. | No full light/material/geometry parity or general all-root estimator. Keep finite rect NEE separate and test independent branch coverage, energy and visibility. |
| 4 | Authentic full Opus V | Frozen 981-body scene, 1,204,191 triangles; full compatibility variants and retained subsets are useful controls. | No full frozen Final frame. Radeon passes the geometry packing gate and stops at the real contact; this software Vulkan adapter cannot fit the full triangle binding. Use an intact reduced-resolution native shot first, then 4K and 8K. Do not remove bodies, lights or appearance to report a pass. |
| 5 | Capacity and export | Raw tiled stream and adapter-derived admission opt-in; verified synthetic 8K with 2x supersampling. | Standard Tiled still fixed by default; no app-integrated job resume or dense authored 8K. Prove cancellation, device loss, durability, tile equivalence and peak budgets. |
| 6 | Denoising and comparisons | Raw EXR is authoritative; five archived OIDN holdouts rejected by CAD edge protection (p05 0.517–0.550, target 0.90). | Test independent seeds and equal-cost additional samples, plus protected edges, alpha, and temporal flicker before enabling anything. No Cycles parity claim. |
| 7 | Desktop workflow | Opt-in desktop host and named-settings immutability; sidecar preview/preset tests. | Desktop does not use tiled Final; unsaved launches use hard-coded quality. Unify the typed quality plan before wiring Quick/Final and exercise actual UI, cold reopen, cancel/export and fallback. |
| 8 | Animation | Native read-only pose, camera and finite-light samplers; isolated two-pose CPU exploded-view proof. | Native Penumbra moving camera/light/joint EXRs and workspace timeline/export remain pending. A two-frame native smoke followed by a short Opus sequence precedes the one-minute 4K master. |
| 9 | Materials, HDRI and aging | Scoped native scanned oak, HDRI lighting and seven ordered aging layers; edge/cavity reference tests. | Keep lighting and visible background independent; validate real cold reopens, native edge/recess masks, matched wood end grain and preview/final consistency. |
| 10 | PRs and migration | [Ordered split map](PR_MERGE_QUEUE.md) checked on GitHub (12 mapped drafts, plus optional archive). | Integrated optical changes postdate the split. #26451 unstable (metadata failures; build/native/GPU skipped). Requalify exact ordered heads versus main. Do not enqueue, change the default or retire legacy. |

Fresh checks for this audit: 56 CPU capacity/export/denoise checks; 154
workspace/animation/material checks (one private fixture skipped); 21
PR and delivery checks. Suites overlap; do not sum them as unique tests.
No UI was launched for the audit. Retained, synthetic and application
verification are separate evidence classes.

## Follow-up pass on a5955cf840

Normal Tiled Final now stages exact wide-coordinate facets only for
bodies in candidate pairs. It computes the original conservative bounds
from all packed facets, never filters traversal geometry, and uses the
same candidate predicate for staging and classification. Within a pair,
an unproved gap no longer masks an actual surface conflict if the check
can finish within its existing budget. Tests cover both triangle orders,
insufficient budget, membership, invalid occurrences, nonfinite
coordinates and cancellation. The allocation change is not a new
adapter limit or a measured wall-clock speedup.

Fresh normal admission of the frozen Opus V shot with all 981 bodies,
1,204,191 triangles and the original 11 finite lights still refuses on
Radeon at both 3840x2160 and the equivalent 480x270 pilot. The specific
reason is the same transverse crossing (66 retained facets). Software
Vulkan instead reaches its 128 MiB binding cap before the pair test.
Neither run launches a frame or mutates the saved design.

Raw EXR examples now preserve other runs' staging files and never
overwrite an existing destination. The tiled Linux example syncs the
parent directory on both sides of removing its own stage and reports
a completed link separately from a later durability error. Five
focused filesystem tests passed. This is not a desktop resume journal.

Cross-track verification: the material/animation/workspace references
pass the independent Node and Python checks; the prior OIDN rejection
still stands. Desktop and native animation sign-off remain outstanding.
At main `f4ded20f8c0a`, the umbrella and root review draft #26449 show
merge conflicts; #26451 is unstable. Do not enqueue or flip the default.
Revalidate the exact rebased review heads and run the native smoke gates
after resolving conflicts. The retained index rebuild per candidate
also remains separate from the allocation improvement.

## Second follow-up: from witnesses to the registered Tiled host

| Track | Verified delta | Next gate |
| --- | --- | --- |
| 1 · Contact ownership | An explicitly declared crossing works in a nonzero optical slot; reversing body order is pixel-invariant. A second non-nominated crossing refuses. The support's finite shadow segment now uses both words of its origin. | General authored contact representation and consistent support BSDF; no scene-specific bypass. |
| 2 · Material closure | Changing the declared conductor spectrum changes the mixed-light capture. | The real support's exterior RGB is not a measured immersed closure. Keep explicit n/k provenance and test exterior/interior consistency. |
| 3 · Caustics and lights | The atlas binding bug is fixed; a mixed point/rect capture in registered opt-in Tiled Final now has per-source, order and conductor controls. | This is ordinary direct visibility with optical shadow intent already off. Original glass-to-punctual shadow intent still refuses; do not strip it or infer general mixed caustics. |
| 4 · Authored Opus | Previous current preflight reached the same crossing at 4K and 480x270. | Full untouched Opus V image still not produced. Smaller resolution does not reduce the software adapter's geometry binding. |
| 5 · Film | Caller cancellation reaches the row writer and the pre-publication boundary of the tiled EXR example; four focused CPU publication tests pass. | Native job cancellation ownership and resume receipts; no claim that the standalone CLI handles OS signals. |
| 6 · Denoise | No promotion or threshold relaxation. | New independent seeds/temporal holdouts; the two-frame smoke is not a temporal denoise test. |
| 7 · Desktop | EXR checkbox fix remains in place. | Auto still masks sample/depth choices on drafts, and the desktop host has smaller limits. Use a typed admission-aware quality plan instead of silent clamping. |
| 8 · Animation | Saved the two-box fixture and named shot, reopened cold, and reproduced both PNG and raw EXR masters byte for byte per adapter. | Track persistence and desktop execution are not proved by the synthetic test; use a short real sequence before Opus export. |
| 9 · Materials | Existing native subsets and reference tests are unchanged. | Live editing/reopen and independent PBR, HDR background, and aging-mask qualification remain. |
| 10 · Migration | Changes are independently reviewable commits on the umbrella draft. | Do not enqueue outdated/conflicting review heads or change the default. |

## Third follow-up: output durability, endpoint precision, and integration

| Order | Workstream | Result and remaining acceptance check |
| --- | --- | --- |
| 1 | Optical rectangle endpoints | Delta continuations use both origin words and compare the panel hit in ray-parameter units. The aperture test operates in panel-local coordinates. The original no-low path stays in place. The independent edge/occluder oracle distinguishes legacy false positives; the mixed-light capture is a separate host regression, not a native replay of those exact oracle rays. |
| 2 | Optical contacts and caustics | Six independent fold tests pass. With 524,288 ray samples, the integrated reference deposits 1.0; selecting only the centre root deposits 0.651296555. The next acceptance case is a finite-area source illuminating a polygonal refractive fold with partly occluded branches. Retain refusals for undeclared crossings and authored transmission not supported by the host. |
| 3 | Authored Opus V | No new intact Final frame. The retained Radeon refusal at the real contact, and the absence of a consistent authored immersed material model, are still the release blockers. An intact low-resolution frame precedes 4K or 8K. |
| 4 | Geometry capacity | The adapter packs 144 bytes per triangle in one binding. The complete shot needs 173,403,504 bytes; software Vulkan offers 134,217,728. Tiling the film cannot fix this. A lossless partition must test cross-page nearest hits, material/face identity and unchanged unpaged references. |
| 5 | EXR publication | The tiled host and high-resolution qualification examples use one publisher. It refuses to overwrite a final file or discard another run's stage. Cancellation/encoding failure before the link and directory sync failures after the link are covered. Fourteen example unit-test executions passed, with six shared cases run twice. Resume is still separate. |
| 6 | Desktop request quality | Manual drafts use the sampling already supplied by the editor bridge. A clean saved manual request changes only sampling, not EXR, seed or transparency; Auto policy remains unchanged. The production-function harness passed and the cached desktop crate compiled its test targets. No GUI run or Tiled Final registration. |
| 7 | Animation Workspace | 19 Node checks passed. The native synthetic fixture cold-reopens the saved shot but its animation tracks are still external test inputs. Persist and validate a named clip, then sample at least three native frame times; do not reimplement joints outside SolidCraft. |
| 8 | Denoising | 24 temporal-gate unit checks passed, not a moving render validation. OIDN remains off by default. Still need at least three truly moving frames with independently seeded high-sample references, comparable elapsed time and retained CAD edges. |
| 9 | Review stack | All 12 pinned review PRs remain drafts. Root #26449 and umbrella #26356 are not mergeable. On observed main `fd83670f53a8`, #26449's one-commit, 34-file change is 5,238 commits behind; forward-port only that delta first. A local main fetch was blocked by the machine's disk quota, so there is no verified conflict file list. |
| 10 | Default migration | #26451's automated check rejects the bare default declaration. Its opt-in workspace Auto behavior really changes; do not relabel it as unchanged. Preserve existing behavior with a supported preference or obtain maintainer approval, then require exact-candidate CI and cold reopening of saved projects. Do not select Penumbra by default or retire the legacy engines yet. |

The mixed point/rect control ran at 273×167, 4 spp: 13,749 positive
colour channels per backend, byte-identical EXR under mesh-order reversal
on each backend. This is coverage, not an image-quality score. New
changes stay on the umbrella draft, not on the pinned review branches.
