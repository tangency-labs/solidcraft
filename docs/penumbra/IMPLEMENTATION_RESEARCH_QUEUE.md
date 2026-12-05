# Penumbra: remaining work and research decisions

Audit snapshot: integrated draft `f367fce8f6`. This is a decision document
for [the delivery backlog](DELIVERY_BACKLOG.md), not a new feature, a
claim of Cycles parity, or a request to merge. The [code review](QUALITY_REVIEW.md)
records the individual witnesses; the [contact research](CONTACT_RESEARCH.md)
records exact-predicate and GPU experiments. Keep saved Opus IV untouched.
Opus V is the active benchmark; a compatibility scene is a different result.
This document contains no private scene payloads or unlicensed assets.

## What to build and what counts as finished

| Order | Work remaining and present evidence | Acceptance before going further |
| --- | --- | --- |
| 1 · P0 | **Frozen input and generic contacts.** Controlled GPU rays, exact CPU checks and near-hit regression exist; authored curved crossings, true shared interfaces and general ownership are not qualified on ordinary Final. Bind the real ordered geometry digest, transforms, material/medium IDs, lights and camera to one frozen shot. Classify separation, through-crossing, reciprocal shared face, true nesting, grazing/zero, and invalid geometry separately. | Reorder bodies/triangles, shift origin, perturb cases on both sides of a boundary, and run independent reference versus Radeon and software Vulkan. No ownership changes from ordering, wrong suppression at positive travel, silent medium resets, or drops from the shot. Preserve exact identity after reopen; an equal bounding box is insufficient. |
| 2 · P0 | **Material closure at the same event.** The toroid cradle's RGB appearance, metallic and roughness do not determine optical constants in glass. Explicit-conductor test fixtures are not the authored appearance. Add a reusable contract for declared spectral conductor data and finish, consistent with the incident dielectric, with no inference of alloy from a material label. | Verify Fresnel energy, Beer attenuation in physical units, rough response and internal returns with declared reference inputs. Log source and availability of constants when supplied. If missing, an opt-in last-resort visual approximation belongs in provenance/details, not a blocking notification or an exact master. |
| 3 · P0 | **Mixed lighting and caustics.** Planar slab and isolated curved single-light witnesses exist; all eleven authored lights plus curved glass in regular Final remain unproven. Separate transparent visibility from a physically weighted curved connection. | Analytic slab, prism, lens and two stationary roots, then retained toroid/rotor; rectangle/point/spot and environment, occlusion, blocked roots, no double-counting with BSDF paths. Compare energy/convergence versus independent high-sample references, distribution not just one bright pixel. |
| 4 · P0 | **Whole-scene proof.** A successful crop, compatibility render, admission check or synthetic 8K tests different things. Start with a low-resolution native frame using the full frozen Opus V shot with no geometry, light, material or aging substitutions. | Record output and coverage, invalid/null sample accounting, shot digest and settings. Inspect the toroid, reflected/refracted caustics and separated glass; independently replay the nine difficult windows on the original 8K sample lattice. Then qualify a 4K still before native 8K. |
| 5 · P1 | **Dense/high-resolution execution.** A standalone 8K EXR writer and synthetic large-film cases passed; a real traced Opus V master did not. Replace arbitrary scene capacity restrictions where feasible with explicit GPU buffer/VRAM, host RAM and disk budgets, bounded staging and deterministic resume. | Equal whole-versus-tiled overlap pixels at the same sample ordinals (including supersampling seams); measure time and peak device/host/disk, inject write faults, cancellation and device loss; resume only matching immutable versions, never publish a partial master. Fail clearly if the hardware cannot fit a request. |
| 6 · P1 | **Denoise and reference methodology.** OIDN holdouts lose edge contrast; guide and temporal test fixtures are not an animation sign-off. Raw scene-linear EXR remains authoritative; denoise generates a separate derivative. Compare guide masks/protected edges, color-only, and additional samples at equal cost. | Independent high-sample seeds; evaluate HDR image difference, edge/alpha integrity, linear error and temporal energy/flicker separately. Check disocclusions, subpixel highlights, mirrors and refracted moving caustics, not just first-hit motion. For same-scene Cycles comparisons lock camera, geometry, material, exposure/view and hardware; use Substance for material authoring UX, not transport parity. |
| 7 · P1 | **Desktop and preview.** Headless/RPC and focused selectors exist; native end-to-end live preview and tiled Final are not yet established. Use immutable capture leases, per-edit invalidation and a latest-only preview generation; quality presets are independent of Studio/Workbench shot presets. | Measure first image/refinement and UI responsiveness during edits; stale output must not replace the live frame. Final retains its frozen shot while the user edits Quick; no CAD tessellation rebuild for camera-only edits. Check cold reopen, cancel/export and device loss all from the actual desktop. |
| 8 · P1 | **Native animation.** Clip and frame contracts exist; bind actual SolidCraft joints, camera and light edits in Animation Workspace. Reuse the existing UI where appropriate. Ship timeline/scrub, playback, exploded-view control and frame export before expanding authoring. | Validate independent camera/light/joint motion first, then together through the car/optics sequence. Freeze frame time, joint state and scene digest before render; test deterministic interruptions, short preview and representative 4K frames before committing to the one-minute export. No Opus-only renderer-side pose script substitutes for native joints. |
| 9 · P2 | **Materials and rendering depth.** Continue licensed physically scaled wood (matched face/end grain when available), plastics, FDM, rubber, painted clearcoat, metal anisotropy, aging and HDRI lighting/background as independent controls. Qualify visible-spectrum rendering (distinct from RGB band dispersion), thin film, more robust spatial/temporal effects, motion blur, DOF, volumetrics and useful AOVs separately. | Material fixtures include energy/furnace, grazing and UV scale/direction. Preserve layering and views after save/reopen; validate polished as well as matte HDRI orientation. Compare spectral prism/lens/film against numerical references and isolate any effect that does not retain preview/final consistency. |
| 10 · Release | **Maintain the review stack and migrate only after acceptance.** Publish reproducible scoped evidence in English; audit against current main, migration/default/legacy policy, and roll back deliberately. | Independently test each dependent PR, old named setups, desktop quick/final, device/software fallback and rollback. Preserve the CAD viewport. FSR/interpolation stays parked; no paid services or enqueue actions in this research slice. |

## Technical choices and why

### Contact first: bounded fast path, certified slow path

[Shewchuk](https://www.cs.cmu.edu/~quake/robust.html) gives the model for
an error-bounded filter with adaptive exact evaluation of uncertain
predicates. [Ize](https://jcgt.org/published/0002/02/02/) (including the
[FMA correction](https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf))
addresses false negative bounds in BVH traversal; a robust triangle
test cannot recover a candidate already pruned. Preserve local/split
origins and distinct geometry versus shading normals. Carry source
occurrence, facet/plane identity and medium, and consume only the
certified self-event. Test zero and the nearest *distinct* contender
before choosing a hit. Avoid assuming WGSL `fma` is fused (see existing
native arithmetic probes). A bounded CPU refinement is a viable
reference/low-frequency route, not a license to stall the GPU on each hit;
measure fallback frequency and cost per region before widening it.

[Wächter–Raab](https://link.springer.com/chapter/10.1007/978-1-4842-4427-2_11)
addresses numeric self-intersection for secondary origins, not shared
material semantics. [Schmidt–Budge](https://doi.org/10.1080/10867651.2002.10487555)
provides a medium model for prioritized nested dielectrics; it cannot
decide the intended ownership of interpenetrating CAD components.
[Lévy’s exact mesh arrangements](https://arxiv.org/abs/2405.12949) are a
strong offline reference for ambiguous candidate pairs; do not remesh
every shot or silently change assemblies. Keep exactness of packed
triangles separate from source CAD fidelity and CAD modeling tolerance.
Test real trimmed models as in
[Spainhour–Weiss](https://arxiv.org/abs/2504.11435) before replacing the
existing tessellated path. Start by generalizing ownership and evidence
from the actual toroid case, not by adding named-scene exceptions.

### Glass, metal, caustics and spectra

[Johnson–Christy](https://doi.org/10.1103/PhysRevB.9.5056) and
[Rakić et al.](https://pubmed.ncbi.nlm.nih.gov/18286006/) supply
measured or fitted material data, not evidence that an authored artistic
cradle is one of those specimen materials. Preserve input provenance and
separate geometry, refractive index and microgeometry. Compare
[Walter et al.](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html)
for rough dielectric transport and
[Heitz et al.](https://publikationen.bibliothek.kit.edu/en/1000058892)
for multiple scattering under Smith assumptions; test furnace energy,
reciprocity in the correct transport measure, and grazing before tuning looks.
[Hero wavelength sampling](https://doi.org/10.1111/cgf.12419) and
[thin-film transfer matrices](https://arxiv.org/abs/1603.02720) give
separate baselines for a spectral prototype and a numerical reference.
[OpenPBR Surface](https://academysoftwarefoundation.github.io/OpenPBR/)
defines compositional conventions, not proof of interoperability with
unsupported nodes.

[Veach](https://graphics.stanford.edu/papers/veach_thesis/) is the basis
for path measures/MIS. Prioritize a bounded
[manifold next-event estimator](https://doi.org/10.1111/cgf.12681)
spike against known paths, then compare with
[specular manifold sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular)
and [slope-space integration](https://rgl.epfl.ch/publications/Loubet2020Slope)
where roughness or multiple roots makes the direct approach inadequate.
A failed solve does not establish zero contribution. Compare to a
light-driven reference rather than assuming ordinary BSDF paths will
efficiently find difficult caustics:
[VCM](https://graphics.cg.uni-saarland.de/publications/georgiev-2012-lts.html)
is a useful independent estimator and
[adaptive photon guiding](https://fpsunflower.github.io/ckulla/data/egsr_2020_caustics.pdf)
an alternative if manifold cost or coverage is unacceptable. Treat
finite-radius density smoothing as a bias to measure. Select by
energy error, confidence intervals, missing-path behavior, median/tail
cost, and peak memory, not by visual appeal on one crop.

### Resource lifetime, animation and image quality

The [OpenEXR layout](https://openexr.com/en/latest/OpenEXRFileLayout.html)
supports explicit chunks and gives a format reference; it does not
supply render checkpoint semantics. Keep sample seeds a function of global
pixel/ordinal, publish only a validated master, and put resume provenance
in a separate journal. Use [wavefront staging](https://research.nvidia.com/publication/2013-07_megakernels-considered-harmful-wavefront-path-tracing-gpus)
to reason about queue lifetimes; compare dispatch overhead and occupancy
on the Radeon rather than assuming segmentation always wins.
[Wald et al.](https://www.sci.utah.edu/~wald/Publications/2008/Async/AsyncBVHJournal.pdf)
give the refit/rebuild trade-off: reuse stable geometry, monitor
degraded traversal rather than refitting forever, and do not refit
immutable Final behind an editor action.
[OpenUSD time concepts](https://openusd.org/release/user_guides/time_and_animated_values.html)
inform timecode and sampling for interoperability; SolidCraft remains
the authority for poses and frames.

[OIDN](https://www.openimagedenoise.org/documentation.html) notes that
its RT filter is not temporally stable; render denoised sequences only
after independent temporal qualification. [SVGF](https://research.nvidia.com/labs/rtr/publication/schied2017spatiotemporal/)
is a research baseline for interactive reprojection/variance, not a
claim that normal/depth reprojection can stabilize a caustic. Use
[HDR-FLIP](https://research.nvidia.com/labs/rtr/publication/andersson2021visualizinga/)
together with linear/physical metrics and edge and alpha checks, never
as sole acceptance. Keep the display transform consistent between UI
and display exports, and separate it from the linear EXR.

**Decision:** first prove ordinary Final uses one versioned boundary
contract and preserves the full shot. Compare light-transport methods on
bounded fixtures while treating missing conductor data separately. Once
the small authored still is sound, scale and qualify denoise, UI and
motion in independently reviewable slices. More samples or a larger film
exposes marginal failures; neither fixes incorrect light transport.
