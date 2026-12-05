# Penumbra: research plan for exact optical contacts

This note proposes implementation and tests. It does not claim that these
methods are implemented, that all authored contacts are physically
well-defined, or that the Opus V preflight gate has passed. The current
scope and compatibility policy live in [Boundary events](BOUNDARY_EVENTS.md).

## Separate geometry, authored intent, and transport

| Case | Scientific basis | Penumbra decision |
| --- | --- | --- |
| Grazing hits, shared triangle edges, tiny positive gaps | [Shewchuk: adaptive exact predicates](https://www.cs.cmu.edu/~quake/robust.html), [Woop, Benthin and Wald: watertight ray/triangle tests](https://jcgt.org/published/0002/01/05/), [PBRT: rounding-error bounds](https://pbr-book.org/4ed/Shapes/Managing_Rounding_Error) | Common GPU fast path, with conservative ranges for competing events. If ranges overlap, refine only those candidates using original placement data and bounded CPU exact predicates. Prove ordering before advancing. An exact predicate on rounded input can't recover an authored gap that was already lost. Watertight hits alone do not pick the right material at a coincident boundary. |
| Ray origins at or very near a surface | [Wächter and Binder: robust self-intersection avoidance](https://research.nvidia.com/publication/2019-03_fast-and-robust-method-avoiding-self-intersection) | Use bounded normal offsets only where an open clearance is certified. In a crowded interface, retain the previous event/side and compensated origin; an offset that avoids a self-hit can also skip an entirely different nearby surface. |
| Coplanar faces, partial overlaps, T junctions, three or more contacting cells | [Zhou et al.: mesh arrangements](https://www.cs.columbia.edu/cg/mesh-arrangements/index.html), [Attene: indirect predicates](https://doi.org/10.1016/j.cad.2020.102856), [Cherchi et al.: fast robust arrangements](https://doi.org/10.1145/3414685.3417818), [Lévy: exact constructions and 3D arrangements](https://arxiv.org/abs/2405.12949) | Build a local arrangement of intersecting faces, not a global Boolean rebuild of the scene. Keep original occurrence, face, UVs and placement provenance. Use exact 2D overlay for demonstrably coplanar faces and exact 3D constructions/radial ordering for true junctions. Preserve unrounded intersection constructions through subsequent predicates. An arrangement can show which volumes meet; it cannot tell us whether the designer intended a bond. |
| Nested glass/liquid and intentional overlapping closed volumes | [Schmidt and Budge: nested dielectrics](https://doi.org/10.1080/10867651.2002.10487555), [Wächter and Raab: automatic nested materials](https://link.springer.com/chapter/10.1007/978-1-4842-4427-2_11) | Keep a per-ray medium/interface state. A reflected ray stays in its current medium; a transmitted ray enters the certified adjacent medium. A priority policy for authored overlap is valid when ownership is defined, not a license to pick a material from object IDs or BVH order. Even the automatic nested-volume method assumes watertight solids and excludes arbitrary unintended overlaps. |
| Opaque support inside glass, rough glass, coated interfaces | [Walter et al.: rough refraction](https://doi.org/10.2312/EGWR/EGSR07/195-206) | Resolve the geometric owner first, then evaluate the interface using incident medium, roughness, Fresnel/Snell and measured complex refractive index when the conductor requires it. Integrate Beer attenuation over each verified segment in millimeters. Validate energy, TIR and reciprocity with the appropriate radiance/importance convention. An air-side RGB base color doesn't uniquely identify immersed conductor constants. |
| Authored wavelength-scale film or gap | [Byrnes: multilayer optics](https://arxiv.org/abs/1603.02720), [Optica: frustrated total internal reflection](https://opg.optica.org/josaa/abstract.cfm?uri=josaa-23-4-960) | If the film's thickness and indices are known, qualify a planar transfer-matrix closure independently before using it. Wavelength-scale behavior is different physics; a nearly coincident tessellation does not imply a physical film. Keep thick gaps and explicit layers distinct. |
| Multiple contributing specular paths through the same contact | [Zeltner et al.: specular manifold sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular), [Loubet et al.: slope-space next event estimation](https://rgl.epfl.ch/publications/Loubet2020Slope), [Wang et al.: Path Cuts](https://sites.cs.ucsb.edu/~lingqi/publications/paper_pathcuts.pdf) | Candidate caching can stay, but the verified first contributing branch is not an estimator for all the light. Start with a two-branch reference: verify both and enforce probability support and the correct Jacobian/weights before calling an estimator unbiased. Slope-space is a targeted alternative for supported single-interface subpaths; Path Cuts is a reference for pure specular point-light/camera transport, not a general replacement. |

Implementation order: (1) compare conservative nearest-event ranges and
refine uncertain ordering; (2) resolve bonded and transverse contacts using
the same prepared interface record; (3) generalize nesting and explicit
junction ownership; (4) validate additional optical closures and light paths
against independent references. Keep normal preflight strict until the
corresponding cases are qualified.

## What to measure before changing admission

- Numerics: ray-order agreement with a rational or interval oracle;
  no false joins for one-ULP gaps or penetrations; identical event identities
  under packing permutations and compensated scene rebasing. Vary angles,
  long-thin triangles, contact edges, scale, camera pose and cancellation.
- Physics: known slab and prism solutions; one Fresnel transition for a
  bonded pair; distinct air legs for a real gap; no lost medium state under
  total internal reflection; no unaccounted energy at glass/metal.
  Set explicit residual/interval tolerances and test independent seeds.
- Whole pipeline: keep the frozen Opus model, materials and complete
  light rig in a small real camera crop. Check the real transverse and
  bonded contacts together with disjoint controls before full-frame tests.
  A passing isolated witness or a green preflight is not a master.
- Performance: compare identical work by path/event class; report fallback
  frequency, per-job and per-dispatch time, additional GPU/CPU memory and
  deterministic cancellation. Never relax a correctness gate for speed.

## Last resort: preserve the visible scene, simplify only bounded transport

Retain verified silhouettes, the first visible surface, depth ordering,
alpha, and the original material and light assignments. Only after basic
visibility and ownership are known, a compatibility path may simplify
a difficult refracted contribution in a bounded region. Omitting a
caustic is an approximation, not proof of occlusion; if it dominates the
image, the fallback is not visually valid. A sealed exact master cannot
claim parity with an approximate export. If basic visibility cannot be
certified, there is no safe automatic image equivalence claim.

Test candidates against independent reference crops and short motions in
which the intended geometry *is* known. Measure silhouette/alpha and
linear energy first, then [HDR-FLIP](https://research.nvidia.com/labs/rtr/publication/andersson2021visualizinga/)
and temporal flicker under camera/light motion. Use region-level and worst
visible errors, not a global average that hid a missing caustic. The
perceptual score supplements physics and cannot prove an unseen truth.
Record affected regions and the approximation in render details/provenance;
no extra prompt or pop-up. Do not silently drop bodies, close gaps with a
global epsilon, or change the saved model.
