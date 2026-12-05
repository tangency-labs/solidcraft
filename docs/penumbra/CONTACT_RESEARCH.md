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

## Follow-up: useful guarantees and their failure modes

### The current GPU low word is not a certificate

[WGSL's floating-point rules](https://www.w3.org/TR/WGSL/#floating-point-evaluation)
permit a multiply followed by an add in place of a fused operation.
[Ogita, Rump and Oishi](https://doi.org/10.1137/030601818) use a
correctly single-rounded fused operation in the error-free
`TwoProductFMA` identity. The two contracts differ. The live
`shell_dp_mul` uses `fma(a.x,b.x,-p)` with `p=a.x*b.x`, so a
proof based on the stronger FMA semantics cannot be applied to all
Penumbra WGSL code. The adapter may also transform the surrounding
operations; a result alone does not identify which compiler rewrite
occurred.

To test this, [the microprobe](../../tools/penumbra/boundary-reference/probe_wgsl_contact_arithmetic.rs)
compiles the actual compensated-product source from the shader, feeds
runtime binary32 operands, and independently evaluates the product in
binary64 (at most 48 significand bits for these inputs). For
`a=b=1+2^-23`, the ideal low word is `2^-46` (`0x28800000`).
Both Vulkan adapters returned a zero low word.

| Native adapter | Exact high+low pairs | Rounded high with lost low word | Exact integer mantissa products |
| --- | ---: | ---: | ---: |
| Andrómeda RX 9070 XT, RADV | 0 / 1,024 | 1,024 / 1,024 | 1,024 / 1,024 |
| llvmpipe | 0 / 1,024 | 1,024 / 1,024 | 1,024 / 1,024 |

The integer control splits each 24-bit significand into two 12-bit
limbs and accumulates the whole unsigned 48-bit product. No arithmetic
lane overflows on this domain. This is a feasibility check, **not** a
replacement for signed, scaled accumulation, a determinant bound or
full ray certification. These observations neither identify the root
cause of every Opus refusal nor prove that either backend loses every
other compensated operation. The renderer is unchanged.

**Engineering decision:** do not call the float-pair route an exact
oracle. First use a proven conservative filter and a bounded CPU exact
replay for ambiguous ordering; separately prototype explicit integer
limbs for the specific predicates that actually dominate retry cost.
A capability probe is useful as regression evidence, not as the sole
proof that a backend will preserve every fused operation in the renderer.

### Traverse conservatively before certifying primitive hits

[Ize's corrected robust traversal paper](https://jcgt.org/published/0002/02/02/)
and his [FMA correction](https://www.sci.utah.edu/~thiago/papers/robustBVH-correction-draft.pdf)
show why a bound applies to the actual evaluated formula, not a
rearrangement with separately rounded operands. [Multi-hit BVH
traversal](https://jcgt.org/published/0004/04/04/) supplies candidate
enumeration, not an optical tie rule. Penumbra's current shell AABB
padding in `box_hit` is useful engineering but is not a proved
certificate for the combined rounded BVH, placement and ray model.

Prototype a conservative earliest-event queue with intervals covering
both arithmetic and source placement error. Discard a competitor only
when its lower endpoint is strictly later than the upper endpoint of the
best certified event. Touching/overlapping ranges trigger refinement,
not “same hit.” A search that stops on queue/budget exhaustion supplies
an unresolved result, not a proof of clear visibility. Track the consumed
facet/side rather than deleting all hits near zero. Rebase or transform
into component-local coordinates *before* rounding to binary32; later
rebasing cannot restore a vanished gap.

### The CAD source and the math both have limits

An exact predicate on packed triangles certifies those triangles. It
does not certify their relation in the authored continuous shapes.
[OCCT's STEP guide](https://github.com/Open-Cascade-SAS/OCCT/blob/master/dox/user_guides/step/step.md)
distinguishes import precision and tolerance. Do not equate that
tolerance, tessellation deviation, numerical error and a physical
air gap. Carry each as a separate field. If the uncertainty interval
of the signed separation spans zero, ask a stronger source, not a
larger global weld radius. A B-rep's authoritatively shared edge
also does not establish that two separate parts have been glued.

[Spainhour and Weiss's curved winding queries](https://arxiv.org/abs/2504.11435)
are a candidate reference for trimmed NURBS containment when triangles
cannot distinguish the relation. Their treatment of open boundaries
illustrates why a plausible inside/outside result from an imperfect
surface is not optical ownership proof. [Sloup et al.](https://dcgi.fel.cvut.cz/en/publications/2021/sloup-cgf-nurbs/)
make direct trimmed-surface tracing a plausible later spike. First use
reference-quality surface queries for the *small disputed patch*; do not
replace the entire mesh renderer or reconstruct B-reps for mesh imports.

### Certify known roots; do not confuse that with finding all roots

[Mitchell's interval ray intersection](https://graphicsinterface.org/proceedings/gi1990/gi1990-8/)
and [Breiding, Rose and Timme's interval certification](https://arxiv.org/abs/2011.05000)
support a separate CPU validation lane. Start from the GPU's proposed
specular path, form a small domain around each surface point, and
validate the root and Jacobian with directed bounds where the chosen
equations and their domains allow it. Then independently validate the
side, TIR, facet interior and full visibility. The cited polynomial
certifier needs an appropriate formulation; for Snell constraints with
norms, handle strict positive lengths and reject extraneous roots if
squaring equations. Isolated-root certification is not completeness,
especially near tangent/degenerate roots. A failed Newton solve is not an
occlusion result.

[Hanika et al.'s MNEE](https://diglib.eg.org/items/8c90eb94-3232-4136-9b24-0d7d896399de)
provides a reference for proposing transmission chains. Use
[Veach's transport conventions](https://graphics.stanford.edu/papers/veach_thesis/)
for the radiance/importance asymmetry at refraction and for combining
proposals. Numerically certifying two known roots is a good test but
does not by itself give an unbiased technique.

### Immediate benchmark sequence

1. Replay the known retained toroid ray and a synthetic gap that is
   smaller than one binary32 step at its world location. Compare when
   rebasing is done before/after quantization. Require the exact oracle
   never to change the sign of a proven authored gap.
2. Run the same corpus through independent rational/interval nearest-hit
   enumeration and the candidate BVH. Include grazing slabs, parallel
   components, large placements and edge/vertex hits. Measure missed
   competitors separately from rejected uncertain work, on both adapters.
3. Put a proven bond, measurable gap, exact-on-edge tie and a transverse
   support in one frozen shot. Require event/medium parity under packing
   reorder and correct behavior on light, camera and continuation rays.
4. Only then add the combined original Opus V light rig and more specular
   branches. Keep both geometric and material evidence separately
   recorded. Score a visual fallback against an independent reference
   only after numerical and physical validation has exhausted its path.

### Exact ordering for close axial-plane events

The arithmetic risk is observable at a decision, not just in a low
word. The native [axial-plane probe](../../tools/penumbra/boundary-reference/probe_packed_axial_order.rs)
evaluates the previous compensated comparison and the new live
comparison on the same adversarial packed inputs. For two ray
parameters `tA=(pA-oA)/dA` and `tG=(pG-oG)/dG`, the sign of their
difference is the sign of
`(pA-oA)*sign(dA)*abs(dG) - (pG-oG)*sign(dG)*abs(dA)`.
The new implementation expands this into four binary dyadic products
and compares positive and negative integer sums. Each 24-bit product
fits 48 bits; an exponent span of at most 76 leaves enough room for
the sum of four terms in 128 bits. Directions must be nonzero normal
binary32 values, and coordinates must be finite normal values or
signed zero. Inputs outside the proved domain abstain.

| Adapter | Near-tied test cases | Old wrong nonzero sign | Old abstained on nonzero supported case | New mismatches with signed CPU i128 oracle |
| --- | ---: | ---: | ---: | ---: |
| Andrómeda RX 9070 XT / RADV | 4,096 | 438 | 2,479 | 0 |
| llvmpipe | 4,096 | 438 | 2,479 | 0 |

The corpus also contains four exact packed ties and three deliberate
out-of-domain cases. The new comparator preserves those outcomes.
These rates are for a deliberately adversarial corpus, not empirical
error rates for typical renders. The production integration is narrow:
it replaces only the disputed-order comparison inside the existing
controlled axial glass/support crossing witness; exact ties still
fail closed. It does not certify the choice of candidate faces or BVH
coverage, arbitrary triangles, authored physical bonds, or a gap
discarded while packing coordinates.

The [separate rational triangle corpus](../../tools/penumbra/boundary-reference/test_adversarial_contact_order.py)
distinguishes preserved origin low words, distinct exact distances
that round to the same binary32 word, and gaps lost before tracing.
Its CPU BVH check compares 60 bounded/unbounded queries against complete
primitive enumeration, including reversed packing and budget refusal.
That does not certify GPU candidate enumeration. In particular, the
mesh delta witness still discards positive travel at or below 1e-6 mm
before visibility resolution; a distinct opaque facet at 2^-24 mm is
a representable counterexample to treating that gate as a general
certificate. Fixing arbitrary mesh transport requires an explicit
consumed-event/owner rule, not extending the axial comparator by fiat.

The registered axial contact qualification also passed on both native
adapters, including separate absorber, reflector and conductor controls,
front/rear/oblique views and reversed scene order. The independent
boundary suite passed 315 tests with one skip. No whole Opus frame was
rendered and no dense-scene admission guard was removed.

### Positive sub-threshold blockers in the mesh witness

The previous mesh-only visibility routine discarded any hit with ray
parameter at or below 1e-6 mm even after it had already excluded the
consumed primitive and its owned glass plane. The new path retains
reported positive competitors, and refuses an unrelated zero hit
instead of treating it as either air or self-intersection. Source
exclusion still requires the source primitive itself, or its same
occurrence and certified glass plane. Authored contacts between
different occurrences never inherit that exclusion.

The search also keeps the nearest distinct competitor rather than a
sticky ambiguous flag. The ambiguity check uses the final nearest depth
instead of the visit order, and the last representable depth in the
tie interval is included while the actual finite ray endpoint remains
exclusive. This is conservative candidate handling, not a fully
certified mesh intersection predicate; triangle arithmetic can still
abstain and the witness does not resolve a genuine zero-distance
multi-owner interface or near-degenerate Snell solve.

The registered shader fragment's [native near-contact probe](../../tools/penumbra/boundary-reference/probe_delta_near_contact.rs)
covers a positive blocker as close as 2^-42 mm in its local synthetic
coordinates, a carried-origin gap, same-owner/different-plane exclusion
controls, unrelated zero and finite endpoints. For hit cases it
checks the distance as well as the owner. The old code failed seven of
ten controls in each packing order on each adapter; in several cases
it gave a false clean miss or returned a farther object. The new
two-leaf probe passes 13 controls × two packing orders × two adapters
(Radeon and llvmpipe). The independent rational origin/half-open controls
pass down to 2^-126 in the [CPU test](../../tools/penumbra/boundary-reference/test_near_owned_exclusion.py);
this lower CPU limit is **not** a GPU guarantee. The boundary test
suite passes 319 tests with one skip.

The registered Radeon witness re-rendered three retained toroid/support
point probes with identical linear EXRs to the prior version, including
the partial hard crop and both body orders. The native two-root spotlight
regression also passed. No full Opus scene admission was relaxed.

### Transverse crossing evidence in normal preflight

Normal Tiled Final and the opt-in contact host now share one geometric
check for the narrow closed-glass/axis-aligned-box case. It first proves
the actual 12 oriented box facets, then looks for glass facets with both
a strict inside and a strict outside vertex. A potentially shared
coplanar patch is not accepted as a transverse crossing. The independent
retained toroid/support check finds 66 crossings across 5,120 glass
facets and the 12 support facets.

This evidence is independent of ray shading, authored lighting and
conductor constants. Reporting it in normal preflight does not set a
glass owner, permit a pair to bypass the separation gate, or supply
measured complex optical constants. The specialized registered host
still requires the separately bound conductor response, and its own
lighting restrictions remain unchanged. A certified non-box crossing
and full mixed finite-light transport need separate gates.

The repeatable `penumbra_preserved_contact_gate DESIGN SHOT` example
reopens a project and runs the normal registered executor's preflight
both on the named shot and on an in-memory copy reduced by a common
factor. It asserts the durable design stays byte-identical and does
not start a render. This keeps lighting, camera, geometry and
materials out of the list of variables changed by the test.

### Adaptive exact-sign evidence for convex supports

Normal Tiled Final now also diagnoses rejected pairs against a small
closed convex support, without requiring the box to be axis-aligned.
The existing closed-shell checker rejects open seams, reversed winding,
non-manifold vertices and self-contact. Each support triangle is then
checked as an outward supporting half-space: all actual vertices lie on
the nonnegative side and at least one lies strictly inside. Signs use
[Shewchuk’s adaptive orientation predicate](https://www.cs.cmu.edu/~quake/robust.html)
in the bounded retained-coordinate domain, not the sign of a rounded
normal/dot product, an AABB surrogate, or a scene-specific tolerance.

A facet containing both a strict interior and a strict exterior point
must cross the certified hull. A representable edge midpoint may
provide the interior witness when all three vertices are outside; an
error-free sum check refuses a rounded midpoint that could leave the
edge. Coplanar contact is counted separately using the existing exact
triangle predicate, and touching, a missing witness, unresolved ownership,
or a work budget never change the normal refusal. The result is a
geometric property of the packed data, not a certificate for the
authored CAD boundary, the material, or which plane owns a corner hit.

Controls include an oblique tetrahedron, translated and reordered
facets, coplanar disjoint versus touching, grazing, crossing with all
vertices outside, unrepresentable midpoint, malformed support and
cancellation. Strict side tests also cover 2^-120 mm in the supported
predicate domain; that is not an interval guarantee or a promise to
represent that gap in arbitrary GPU scene coordinates. The existing
fast axial box path still reports 66 facets for the real toroid. This
slice does not guess the cradle’s complex optical index or enable
finite-emitter caustics in the full authored shot.
