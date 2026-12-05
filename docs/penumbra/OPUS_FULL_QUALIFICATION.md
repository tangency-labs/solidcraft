# Full authored Opus IV qualification

**Status: not yet qualified.** The 346-body material showcase, a synthetic scene with roughly 733k triangles, and the five-frame rotor optical pilot test useful components, but none renders the full original authored Opus IV asset. A render is not accepted if it silently replaces a source appearance, drops an emitter or object, changes the CAD document, or switches executors.

## Audited original shot

The archived original `OPUS Master` setup contains **511 bodies, 729,874 triangles, 104 surface assignments, 74 distinct catalog role/digest pairs, six coats, and 30 closed-mesh optical bodies**. The glass totals 192,198 triangles; five shells exceed 5,120 triangles and the largest has 89,600. All 30 optical records request transparent shadows. The saved shot has **four rectangles, five point lights, two spots**, and seven active authored aging layers. Its intended settings are 3840 × 2160, 256 spp, depth 16, and the ACES-fitted view transform. The authored CAD design stays unchanged. The real untouched master preflight refused 3840 px against the current 1024 px native limit. The authored 320 × 180 pilot (same 511 bodies and all appearances intact) reached the ordered surface-aging limit and also refused without launching a render.

There are two optical–optical and 134 optical–other conservative AABB candidates. They are **not** proven intersections. Removing this guard without mesh-level separation or ordered-medium validation would be an unsafe optical shortcut. Record the exact geometry and any ambiguity instead of normalizing a failure away.

## Native light rig milestone

Penumbra now accepts bounded mixed rectangles, point lights and spotlights. Point/spot transport uses the authored reference distance, inverse-square falloff, physical minimum-distance exclusion and cosine feather. The native tests load all 11 **original light definitions** from the shot and render a separate Lambert receiver, then compare the mixed result against separate rectangle and punctual runs. The receiver is intentionally not the full Opus geometry.

Hardware and software Vulkan also verify the independent distance and cone references. The 20 mm versus 40 mm center control yields about 3.986×, near the ideal 4× once area sampled across the center crop. Below the minimum distance and outside the spot cone, the relevant pixels are exactly black. The original source-light data, raw captures and the Opus project are not redistributed. Explicit light radiance is preserved; this change adds neither sun-disk transport nor general transparent shadows.

## Shell-by-shell audit of the original optical geometry

A separate native CPU diagnostic now checks up to 100,000 retained triangles
per closed boundary, without changing production render admission. On the
original archive, it matched all 30 stable optical targets and all 192,198
triangle counts to the native inventory without changing the source. It read
the original hashed blobs and tested their own local frame after centering
and conversion to retained Float32. No curve was retessellated.

**29 of 30 shells passed** topology, contact and exact plane enumeration, for
192,148 triangles. The largest shell (89,600 triangles, 89,600 exact planes)
passed with a 14.7 MiB contact index and 918,978 exact pair tests, not the
approximately four billion exhaustive pairs. The exact lattice was too wide
for four shells; a capped robust equality fallback enumerated their planes.
A synthetic 65,536-triangle tetrahedron independently retained the analytical
volume and four plane classes.

The only local refusal was a 50-triangle body. A separate exhaustive search
using the original archive Float64 coordinates, with no camera translation
or Float32 conversion, found a non-topological contact. Two individual
candidate pairs were then confirmed in both coordinate representations.
Clipping the first source pair against both triangle planes gives a crossing
segment approximately **5.784 mm** long. This is not a Float32-only defect.
Do not repair or substitute geometry silently or weaken the contact guard.

### Authored placement and the two optical–optical candidate pairs

The checker replayed the saved column-major occurrence paths. All 30 optical
world AABBs reproduced the native inventory without a mismatch at the
1e-8 mm gate. Both conservative optical–optical pairs are false alarms for
surface contact: in shot-relative Float64 and retained Float32, the
broadphase found no potentially touching triangle pairs.
The independent solid-angle check sampled three face centroids in each
direction and found no containment; the largest winding residual was
1.28e-16. The synthetic check also confirmed the expected inside and outside
winding on an analytical tetrahedron.

### Optical boundaries against authored non-optical geometry

The same solved-placement workflow checked all 134 remaining conservative
optical–non-optical pairs. It matched and verified the stored mesh artifacts
and world AABBs of all 91 candidate non-optical bodies (191,980 triangles).
Of the 134 pairs, **131 had no surface contact; three did**, with exactly
the same classifications in Float64 and retained Float32. This is a
surface-contact audit only. An opaque component wholly inside a transparent
shell would not create a crossing; those relationships must be checked
separately before loosening runtime admission. No pair in the audit was
rendered or suppressed.

General nested-media support, compatibility shadows, optical slot/budget
growth and full render acceptance remain separate. No runtime scene
admission was relaxed.

### Containment check for the non-contact cases

The component diagnostic matched contact and containment data by SHA-256
in the same shot-relative coordinates, then re-certified each used optical
shell in both Float64 and retained Float32 without recentering or welding.
Of the 134 optical–non-optical pairs, three real surface contacts were
excluded by design and two pairs were withheld because their optical body
is the original crossed M2. Each of the remaining **129 pairs** had only
outside components in both precisions: **607 component checks per precision**,
no embedded component, ambiguous result or disagreement. Counts are
component checks per pair, not unique bodies. For a certified closed shell
and a pair already proven free of exact surface contact, an exact-vertex
connected component cannot change side without touching the shell.

Parity uses robust projected edge and plane predicates and abandons
ambiguous axis rays rather than assuming a miss. The native tests include
an inside component attached through shared vertices, a separate outside
component in the same open subject, and a grazing-ray control. This proof
does not alter production admission, shadow semantics or material rules.

[Component evidence](../../tools/penumbra/evidence/opus-optical-component-audit.json)

After producing a fresh private pair receipt using the commands below, run
`tools/penumbra/run_opus_component_audit.py` with the built
`penumbra_optical_component_check` executable, the same private directory,
the contact receipt and a new private component receipt. It refuses using a
receipt for different input bytes.

### Capacity of the native optical volume table

An isolated host now verifies up to 32 entries in the GPU optical table.
Both Radeon and software Vulkan completed 30 disjoint closed-mesh objects
and 32 analytic boxes; reversing the capture order preserved exact EXR
bytes. Changing absorption in entry 29 produced the expected local color
change. The isolated straight-shadow control also tested entry 31: its high
bit changed the local hard-directional shadow, and moving the marked body
from the last slot to the first preserved identical bytes. Coverage did
not change in these A/B renders.

The qualification host still refuses 33 entries, touching boundaries and
straight-shadow compatibility with finite emitters. The production host
still admits at most four optical volumes. This only tests capacity and
indexing on synthetic boundaries; it does not qualify 32 full-sized Opus
shells, nested media, or the real light rig.

![Native capacity checks on Radeon](gallery/optical-slot-capacity.jpg)

[Capacity evidence](../../tools/penumbra/evidence/optical-slot-capacity.json)

### Render of the largest original shell in isolation

The highest-density original Opus optical shell (**89,600 triangles**) now
renders natively by itself. The witness reads the original hashed retained
coordinates and recenters them without retessellating or substituting a
primitive. The fixture still checks closed topology, exact self-contact and
exact retained interface-plane IDs before uploading. It keeps the authored
IOR, Beer absorption and shadow request and uses a separate striped
radiometry chart. This is not a crop of a full Opus render.

The authored-scale host is deliberately separate: one 5,121–100,000 triangle
polished shell, at most eight total bodies, a bounded image and a fixed
preparation budget. The old 5,120-triangle compatibility host still refuses
the same input. Radeon and software Vulkan both completed the 384×248,
24 spp shadow A/B with exact alpha. The native Radeon fixture took 2.199 s
end-to-end for the authored shadow arm (0.594 s for preflight). As before,
this confirms the **hard-directional straight-shadow compatibility** path,
not refracted shadowing or caustics in the authored mixed light rig.

![Actual largest authored glass shell, native Radeon isolated witness](gallery/authored-large-glass-native.jpg)

Normal-path regression: rebuilt the 8K tiled producer's small seam fixture,
the seven-layer aging suite and the HDRI suite against the new GPU layout.
All 94 archived fixture exports (47 per backend) were byte-identical to their
respective previous same-backend references. This is not a full app or
large-resolution regression sweep.

[Native large-shell evidence](../../tools/penumbra/evidence/authored-large-glass-native.json).
Run `penumbra_authoring_scale_glass SOURCE.tri SOURCE_OPTICS.json NEW_OUT`
using the private single-body output of the hash-verified preparer and its
exact saved optical record; no source payloads are redistributed.

### Native retained-coordinate separation witness

The hidden optical-array host can now accept a certified polished mesh next
to opaque geometry or another certified mesh even when their body bounds
overlap. This is a separate, bounded fixture, not admission for the full Opus
scene. It rechecks the final camera-relative Float32 triangle positions
before accepting the job and again before dispatch. A Morton contact index
enumerates conservative candidates; exact contact, unresolved separation, or
insufficient clearance are refusals. The clearance floor is 0.001 mm and
rises with Float32 coordinate magnitude. For bodies with verified surface
clearance, exact parity must place every connected subject component outside
the dielectric. Mesh/mesh optics are checked in both directions. Analytic
optical bodies retain the original bounds check.

On the Radeon RX 9070 XT and software Vulkan, the synthetic diagonally
separated glass/opaque and glass/glass fixtures completed at 280 × 218 and
24 samples with PNG and linear EXR unchanged by reversing capture order.
Intersecting, too-close, enclosed opaque and nested optical bodies were
refused. All 36 prior native image exports (18 per backend) remained
byte-identical to their archived counterparts. The normal application path,
source assets and shadow restrictions are unchanged. Stage this check for
the original Opus retained capture next; the earlier 129 noncontact pairs
were an archive audit, not a certificate for this new clearance policy.

![Radeon output from the synthetic diagonal optical separation test](gallery/optical-clearance-native.png)

[Native retained-coordinate evidence](../../tools/penumbra/evidence/optical-clearance-native.json).
Run `cargo run -p solidcraft-gpu --example penumbra_optical_slots -- NEW_OUTPUT_DIRECTORY`.

### Full retained-coordinate archive audit

The original 511 bodies (729,874 triangles) were reconstructed from their
hash-verified mesh blobs and saved occurrence transforms. All 511 world bounds
matched the native inventory. Every triangle was narrowed only after subtracting
the saved shot target. The resulting capture is an archive reconstruction, not
a fresh application render or a substitute for application preflight.

The exact same clearance policy as the experimental host found 136 candidate
pairs. It certified 129 glass/opaque pairs and both glass/glass pairs, with
no added clearance refusals. Three glass/opaque pairs returned actual triangle
contact; two more were excluded because their closed shell self-intersects.
Of the 30 placed glass shells, 29 passed topology/contact certification.
The pair checks used 5,996,117 total query steps across the attempted pairs
(each pair used a fresh budget in this audit), below the comparison budget of
8,000,000. That is not a full native job or memory-admission receipt.

A separate limit remains: 18 authored glass bodies have camera-relative
coordinates outside the closed-mesh render envelope of ±256 mm. This limit is
not lifted here. Material/light transport, contact and the source mesh defect
still must be addressed. The original source, application and default are
unchanged. Sixteen CPU module tests passed; the 26 native fixture exports per
Vulkan backend were byte-identical to their prior same-backend references.

[Aggregate evidence](../../tools/penumbra/evidence/opus-retained-clearance-audit.json).
Reproduce privately (stdout includes synthetic labels associated with private
geometry; do not redistribute the staged mesh payloads):

```sh
python tools/penumbra/prepare_opus_optical_audit.py ORIGINAL.sc INVENTORY.json SAVED_SHOT.json NEW_PRIVATE_DIRECTORY --full-retained
cargo run -p solidcraft-gpu --example penumbra_retained_clearance_audit -- NEW_PRIVATE_DIRECTORY
```

### Native orthographic optical placement

A hidden single-shell host now admits retained points within ±512 mm, including
the original Opus orthographic camera, without changing the existing hosts.
The host checks that the entire packed origin rectangle lies on the eye side
of the retained shell, with a conservative Float32 margin. Shell topology,
contact, and plane identifiers are still exact. The fallback uses independent
dyadic scales for the three coordinate axes and explicit integer bounds;
this preserves coplanarity without coordinate snapping.

On both Radeon and Vulkan software, 29 isolated original bodies prepared,
including all 17 valid bodies beyond the former ±256 mm limit. The two
dense shells that did not fit the previous common lattice now fit exactly.
The one crossed source shell remains refused. Two original shells were
actually rendered at the saved camera and placement (5,880 and 89,600
triangles), each alone with diagnostic lighting. The 89,600-triangle arm had
previously only rendered in a recentered witness. The new outputs have
pixel-identical alpha across backends; the largest absolute linear RGB
difference is below 0.0001. Fifty-two archived controls remained bit exact.
These figures do not qualify the combined full scene or its true lighting.

![Native isolated Opus shells seen from the original orthographic camera](gallery/opus-optical-placement-native.png)

[Aggregate native evidence](../../tools/penumbra/evidence/opus-optical-placement-native.json).
Use the private `--full-retained` outputs documented above, then:

```sh
cargo run -p solidcraft-gpu --example penumbra_optical_placement -- PRIVATE_RETAINED SAVED_SHOT.json NEW_OUT
```

### Native combined optical subset

The new combined placement fixture admits up to 32 independently certified
closed optical meshes, with a 208,000-triangle combined scene budget and
bounded preparation memory. It applies the retained-coordinate separation,
orthographic origin and exact plane checks together. The original host and
single-body profile remain unchanged. Actual contact and nested bodies still
refuse. This fixture is not registered in the application.

All 29 valid original Opus glass bodies (192,148 triangles) rendered together
at their saved placement and with the original orthographic camera, at
384 × 216 and 24 samples. Their original IOR, extinction and shadow intent
were retained. This is an optics-only diagnostic with directional test
lighting. It omits the opaque assembly entirely and explicitly excludes
one original self-intersecting optical mesh; the unmodified 30-shell array
was tested and refused. An added coincident shell and the unsupported
punctual-light shadow setup also failed admission. No geometry was repaired.

On both Radeon and Vulkan software, reversing capture order produced identical
PNG and linear EXR files on the same backend. Cross-backend coverage matched
exactly over 3,229 covered pixels; the maximum linear RGB difference was
below 0.003, with whole-frame linear RGB RMSE below 0.000008. All 60 previous
optical control exports were byte-identical to their archived counterparts.
This is not an end-to-end rendering of the full Opus scene.

![Actual combined 29-shell Radeon render, diagnostic optics-only crop](gallery/opus-combined-optics-native.png)

[Combined optical evidence](../../tools/penumbra/evidence/opus-combined-optics-native.json).
Run the previous example with the same private inputs and append `--combined`.

### Exact contact types at the three blocked interfaces

The three confirmed glass/opaque cases require two different policies.
Enumerating all exact candidate contacts (rather than stopping at the first)
found two body pairs with genuine transverse surface intersections: 68 and
38 strict triangle-pair witnesses. The third pair has a positive-area
coincident face on an exact common support plane, with the two bodies on
opposite sides of that plane and no interior interpenetration. It has 174
coplanar positive-area witnesses and 233 other boundary contacts; the latter
do not by themselves prove either an interior crossing or a common area.
Both source Float64 and camera-relative retained Float32 agreed on every
aggregate count, with both body orders checked and source hashes unchanged.

For a transverse cut, the reference selects the first opaque boundary an
interior light path reaches, attenuating only the distance traveled in glass.
For a certified bonded face, the analytic reference selects one glass-to-opaque
interface, with no fictitious air gap; it refuses an uncertified tie, a
sub-clearance event, or a third near-coincident event. The bonded input is an
explicit oracle condition, not a reconstructed GPU hit certificate. Neither
reference implements a BRDF or grants production admission. The synthetic
2 mm control gives the same three Beer–Lambert weights in each valid case.
The renderer still refuses these real source contacts. No original data were
repaired or edited.

[Aggregate contact evidence](../../tools/penumbra/evidence/opus-optical-contact-classes.json).
Use the same private mesh pair staging as above:

```sh
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --classify-contact-f32 GLASS.world32 OPAQUE.world32
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --classify-contact-f64 GLASS.world64 OPAQUE.world64
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --opaque-contact-reference
```

### Native ideal-absorber contact control

A hidden fixture now evaluates exactly one ideal black aligned closed solid
inside a closed glass box, or on one exact inset shared face. It certifies the
retained boxes, their orientation and their enclosure or opposed support
before dispatch. The first marked opaque interface terminates with zero
outgoing light, with the incident glass attenuation accounted for. A certified
bonded exit is evaluated at the same packed analytic plane, so it does not
create a lens-to-air event. Other opaque hits inside a medium still fail;
crossing solids, small uncertified gaps, nonblack materials, and finite-light
variants are deliberately not admitted.

The actual Radeon and software Vulkan results at 256 × 184 and 48 spp retain
exact per-backend coverage relative to the glass-only reference. No RGB
channel increased from adding a passive black absorber, and affected-pixel
masks match across backends. Maximum difference in the absorption delta was
below 0.0000004 per channel. Both capture orders and the no-absorber control
matched exactly; 60 previous optical exports, including the combined 29
original glass bodies, retained their previous bytes. The paired boxes are
synthetic. This does not resolve the original/material contacts, implement
the opaque BRDF in glass, or render all of Opus.

![Native ideal absorber comparison, not an Opus render](gallery/optical-contact-absorber-native.png)

[Aggregate native evidence](../../tools/penumbra/evidence/optical-contact-absorber-native.json).
Run `cargo run -p solidcraft-gpu --example penumbra_absorbing_contact -- NEW_OUTPUT_DIRECTORY`.

### Native reflecting and conducting contact controls

Two hidden controls extend the certified aligned boxes with specular
reflection: prescribed RGB power reflectance, and a synthetic conductor
with explicit absolute complex index in three channels. At an opaque hit
inside glass, the reflected path stays in the incident medium, absorbing
on both the incident and return legs. A certified bonded hit is a direct
glass-to-opaque event. The conductor uses the index relative to the glass
on internal hits and relative to air on external hits, based on the
[Fresnel equations for conductors](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission#TheFresnelEquationsforConductors).
This is not a reconstruction of Opus metals from their existing colors.

Radeon and software Vulkan each completed 19 images, with nine energy
reference cases per backend. The independent solver uses complex amplitudes
and an analytic return-path sum. Fixed reflectance matched within 0.0000006;
complex-index oblique center samples matched within 0.000005. At glass IOR
1.48 the sampled frame means matched the analytic multi-return reference
within 0.000065. Enclosed and bonded contacts preserved coverage, and
reverse capture order was byte identical on each backend. Sixty-eight
archived controls were byte identical, including the 29 original glass
bodies rendered together without opaque contacts. General intersections,
rough materials and finite-source lighting remain unqualified.

![Native ideal and conductor reflections, synthetic contact controls](gallery/optical-contact-reflection-native.png)

[Contact reflection evidence](../../tools/penumbra/evidence/optical-contact-reflection-native.json).

```sh
cargo run -p solidcraft-gpu --example penumbra_reflecting_contact -- NEW_OUTPUT_DIRECTORY
python tools/penumbra/checks/check_contact_reflectance.py NEW_OUTPUT_DIRECTORY
```

### Parallel authored contact and light checks

The bonded phase plate/carrier pair is checked independently of its
material. The rotated, closed carrier footprint and the glass support
are certified against the actual retained triangle sets. An independent
exact-rational check found the same 100 positive-area glass triangles in
source Float64 and retained Float32, with 100 strict interior witnesses
in each precision. A contact query must lie strictly inside both the original certified glass primitive and
the carrier footprint; a common body AABB is not sufficient. This is a
geometry certificate, not full renderer admission.

The three opaque participants carry explicit authored rough-metal PBR.
The common-face metal has roughness 0.32; the two intersecting participants
have roughness 0.48 and 0.53. There are no catalog surface, clearcoat or
per-face overrides on those participants. Their material identities are
matched by SHA-verified F32 contact geometry and stable archive targets,
not by body title. RGB values and private target identifiers are not
published. Saved metal base color is not enough to reconstruct a complex
optical index: two passive mathematical families matching the same air
normal reflectance can differ by up to 0.126 in glass at normal incidence
for the shared-face metal, and by up to 0.358 at 60° in one RGB channel.
These are bounds from a concrete counterexample, not proposed materials
or predictions of the physical part. Penumbra does not silently replace
the authored rough-metal intent with the synthetic ideal conductor.

The independent transverse-contact oracle derives ordered intersections
from exact rational closed-box geometry before applying passive specular
reflection and Beer attenuation on both glass legs. On a 3,721-ray holdout,
all 961 intersecting and 2,760 bypass rays matched their independent
axial reference. Coincident or ambiguous contacts still refuse. The
oracle uses index-matched glass; it is not a GPU or Snell-bending path.

The saved rig contains four rectangles, five points and two spots. All 30
original glasses request transmissive shadows, but none of the 330
packed emitter/glass bounds comparisons overlaps. Existing admission is
blocked by the directional-only compatibility rule, not emitter bounding
boxes. The independent single-pass slab model handles Snell, Fresnel,
Beer, endpoint Jacobian and spot direction. Two rectangle integration
methods agreed within 4.61e-12. Neither the sampled finite-light model nor
the contact oracles are integrated into the original Opus renderer.

[Aggregate receipts](../../tools/penumbra/evidence/opus-parallel-optics-validation.json).

```sh
cargo run -p solidcraft-gpu --example penumbra_bonded_support -- GLASS.world32 CARRIER.world32
python tools/penumbra/checks/check_interpenetrating_contact.py --receipt
python tools/penumbra/checks/check_opus_finite_transmission.py --self-test --authored-shot SAVED_SHOT.json --private-retained PRIVATE_RETAINED
python tools/penumbra/checks/audit_contact_materials.py ORIGINAL.sc INVENTORY.json SAVED_SHOT.json PRIVATE_RETAINED PRIVATE_CONTACT_RECEIPT.json PRIVATE_CONTACT_CLASSES.json
```

### Native finite lighting through a certified slab

A hidden native lane evaluates the first transmitted path from finite
rectangle, point and spot sources through one aligned, bounded glass slab
onto a certified pure matte receiver. The fixture proves all source and
receiver endpoints stay laterally inside the convex slab support, disallows
unproven blockers and material/shadow modes, and certifies the camera's
receiver-facing envelope. Rectangle samples use projected solid angle;
point and spot intensity use the endpoint Jacobian without a duplicate
receiver cosine. A mixed rig uses uniform finite light selection and the
inverse selection probability. Spot falloff uses the actual exterior
emission direction. Shared Snell geometry uses the two per-polarization
Fresnel transmissions and Beer along the refracted glass segment.

Each Vulkan backend completed ten renders and six quantitative checks
against the independent analytic and quadrature oracle. Point, spot,
rectangle and their combined synthetic rig matched the predicted mean
linear intensity; the mixed-rig absolute channel error stayed below
0.00008. The off-cone control returned exactly zero. The 136 previous
optical control exports were byte-identical across their respective same-
backend references; the 32 single-source exports from the pre-mix
prototype were also byte-identical with mixed-rig support enabled.

This is the single-transmitted path in a strict planar diagnostic, not a
general connector for arbitrary curved or multiple glass shells. It omits
internal reflection series, caustic MIS and opaque crossings. The original
Opus rig is **not** admitted by this lane, and SolidCraft's saved-job
registration and complete original scene are unchanged. A separate
read-only check of the untouched `OPUS Master` with the **installed release**
refused the experimental executor override because the saved job already
defines its method. No installed renderer or file was changed, and the
check did not launch an image.

![Actual native point, spot, area and mixed finite illumination test](gallery/finite-slab-native.png)

[Native finite lighting evidence](../../tools/penumbra/evidence/finite-slab-native.json).

```sh
cargo run -p solidcraft-gpu --example penumbra_finite_slab -- NEW_OUTPUT_DIRECTORY
python tools/penumbra/checks/check_finite_slab_native.py NEW_OUTPUT_DIRECTORY
```

### Native transverse interpenetration control

The experimental contact fixture now renders a genuine intersection between
two exact aligned closed boxes. It certifies one inset transverse cut,
refuses multiple-axis, shallow, enclosed or merely bonded inputs in this
lane, and leaves the normal host unchanged. Analytic closed-volume entry
and exit events decide which boundary is reached first. When packed float
distances are close, the renderer compares compensated face parameters;
if the ordering is still uncertified, the diagnostic refuses. It does
not apply the bonded-face tie rule to a transverse crossing.

The three typed controls absorb, reflect fixed energy, or evaluate explicit
synthetic complex index. Reflection inside glass remains in the incident
dielectric and applies Beer attenuation along both legs. From the opposite
side a ray can meet the conductor first, through air with no glass absorption.
Both backends completed 16 native frames with identical reversed-capture
exports. In the narrow views, front, reverse and oblique rays agreed with the
independent rational/complex-angle reference within 0.000008 in linear RGB
for matched-index glass. The additional IOR 1.48 front case matched the
analytic internal-return series within 0.000082 in channel mean. Of 176
archived exports, 168 were byte identical; eight Radeon conductor EXRs
changed at most 2.4e-7 in linear RGB with unchanged alpha. Their PNGs and
all other archived outputs remained identical.

These are constrained synthetic boxes, not the original curved Opus
contacts. No inferred material, extra opaque body, mixed finite rig, or
rough conductor is admitted by this control.

![Actual native optical crossing test](gallery/optical-contact-crossing-native.png)

[Independent references and native evidence](../../tools/penumbra/evidence/optical-contact-crossing-native.json).

```sh
cargo run -p solidcraft-gpu --example penumbra_crossing_contact -- NEW_OUTPUT_DIRECTORY
python tools/penumbra/checks/check_crossing_contact_native.py NEW_OUTPUT_DIRECTORY
```

### Native closest-hit checks at the real shared face

The new trace-only diagnostic uses the same native Wavefront packed
triangles, BVH and intersection function as the image executor. It uses
the original retained 6,728-triangle plate and 12-triangle carrier, with
no inferred opacity, material, shading or produced image. Each test ray
origin is checked independently by robust winding. All 100 strict
original patch rays hit the certified original glass primitive in the
glass-only native trial; 32 native control rays confirmed other original
faces do not own the patch.

With both bodies present, the unresolved ordinary closest-hit result is
not a valid material decision: of the 100 patch rays, Radeon returned the
carrier first for 39 and Vulkan software for 38. Both picked the same
exact packed support point as the glass-only reference; the original
primitive plus exact carrier-footprint certificate reconciles all 100
geometric events, under both capture orders. This is diagnostic only;
ordinary image transport does not yet invoke that reconstruction.
The authored rough-metal material still needs an independently specified
in-glass optical closure. No material was substituted, no original file
was changed, and all 104 previous crossing and finite-light control
exports reproduced byte-for-byte.

[Actual retained native event evidence](../../tools/penumbra/evidence/opus-real-bond-native-hits.json).

```sh
cargo run -p solidcraft-gpu --example penumbra_bonded_support -- --gpu GLASS.world32 CARRIER.world32
cargo run -p solidcraft-gpu --example penumbra_bonded_support -- --gpu --synthetic
```

### On-device strict shared-support event arbitration

The Wavefront diagnostic now emits a packed glass-side primitive identity
for the strict shared support directly on the device. It no longer relies
on host repair of the ordinary closest-hit tie. An unfiltered closest hit
and two occurrence-filtered queries must see the same exact support plane
in their packed triangles. Both different triangle predicates can round
the scalar travel distance differently even for mathematically coincident
hits, so the exact normal-incidence support is used instead of an epsilon
or equal Float32 distances. The point must be strictly inside both the
retained convex footprint and the eligible glass triangle; projected edge
rounding envelopes are not accepted.

On each of the RX 9070 XT and software Vulkan, all 100 exact retained Opus
patch rays gave the same glass-side identity for both capture orders.
Each order also rejected 32 nonpatch, 16 oblique and 16 closer opaque
blocker witnesses. Missing-carrier controls did not emit bonded events
and the synthetic witness matched. All 104 baseline crossing- and
finite-light PNG/EXR files were unchanged. The shared-support recognition
is a normal-incidence diagnostic, not shaded or production admission:
arbitrary directions, in-glass transport at the rough conductor and
full-scene rendering remain open. No original file or material changed.

[On-device geometric arbitration evidence](../../tools/penumbra/evidence/opus-real-bond-gpu-arbitration.json).

### Oblique retained Opus bond and native rough-contact control

The retained Opus patch diagnostic now admits bounded oblique rays. It
tests edges with a homogeneous ray-plane intercept, refusing the
roundoff envelope rather than projecting the rounded closest-hit
position or assuming the direction is normal. Both native backends
returned every one of the 100 certified primitive identities at three
additional inclinations (about 20°, 33° and 41°), in both capture orders.
The independent winding, negative and nearer-blocker controls remained
in place. This geometry receipt does not shade the retained Opus bodies.

A separate native ImageHost fixture adds a single-scatter GGX conductor
at a certified exact inset bond between aligned boxes. It samples
visible normals, preserves the incident medium on reflection, applies
Beer extinction on both legs, and evaluates complex-index Fresnel at the
microfacet angle. The synthetic channels use absolute n = (0.20, 0.82,
1.35), k = (3.1, 2.4, 1.9), and GGX alpha = 0.36. Its independent
hemisphere/complex-amplitude integral matched the normal and oblique
matched-index image means within 0.000316 linear RGB on both backends.
A real dielectric IOR 1.48 control exhibited the expected attenuation
without coverage changes. The standard job still refuses the synthetic
contact, and the 104 previous crossing and finite-light exports remained
byte-identical. No authored optical constants were inferred. This
bounded fixture does not yet combine the rough closure with the actual
Opus bond or enable any production preflight.

[Quantitative evidence](../../tools/penumbra/evidence/opus-bond-oblique-and-rough-control.json).

![Native synthetic controls: absorber, polished conductor, rough conductor](gallery/optical-contact-rough-conductor-native.png)

### Explicit rough-conductor material descriptor

The isolated rough bonded ImageHost job now requires an explicit,
validated RoughBondConductor descriptor. Three absolute complex index
samples and GGX alpha are supplied independently and reach the GPU
without reconstructing material properties from air RGB F0. Nonfinite,
zero and out-of-qualified-range parameters are refused before GPU use.
The material still applies only to the fixture's certified exact inset
bond; the normal renderer, original Opus and application admission
are unchanged.

At a fixed oblique view, changing only alpha from 0.36 to 0.72 lowered
all three channel returns, while changing only the complex index
changed the hue. The four new native renders across both backends
matched the independently integrated hemisphere within 0.000237 linear
RGB. All 140 previous PNG/EXR files and both backends' original
oblique-bond diagnostic outputs were unchanged.

[Numeric evidence](../../tools/penumbra/evidence/rough-bond-explicit-material-native.json).

![Independent native effects from GGX alpha and complex index in a synthetic bond](gallery/optical-contact-explicit-conductors.png)

### Native final tiled ImageHost execution

A separately registered native final ImageHost now processes one bounded
film tile at a time, keeping GPU geometry and pipelines across tiles.
The scheduler can cancel between passes and scanlines. The display is
encoded in complete output rows while one scanline band, not a full
linear framebuffer, bridges GPU tile output. The host bills GPU scratch,
band, final RGBA and encoded PNG/EXR before allocation. No provisional or
cancelled frame is published.

At 287 × 151 with thin lens and partial final row and column tiles, 1×
PNG/EXR were byte-identical to the ordinary native job on Radeon and
software Vulkan. The 2× EXR was byte-identical to the independent
scanline job using 37 × 31 tiles. Cancellation produced no PNG, EXR or
preview on either backend; an unsupported 3× request refused.
Radeon also published a real 3840 × 2160 PNG and EXR from the new host,
where the unchanged interactive host refused the same size. This was a
procedural calibration, not Opus: scene complexity limits, authored
optics and saved-workspace integration remain separate gates.

[Tiled ImageHost evidence](../../tools/penumbra/evidence/tiled-final-image-host.json).

### Current saved Opus preflight with the native final tiled host

The read-only native engine harness reopened the untouched archived
setup and verified **511 bodies and 729,874 triangles** before calling
saved-job preflight with the explicit Penumbra executor. The interactive
baseline and the separate tiled-final registration were checked on the
RX 9070 XT and software Vulkan. No source geometry, appearance, setting,
or installed SolidCraft executable was changed. The saved pilot is a
separate archived low-resolution shot, not a substitute for the master.

- Master, standard: invalid parameters for `render.preflight`: render width exceeds limit: 3840 > 1024.
- Master, tiled_before_profile_fix: invalid parameters for `render.preflight`: unsupported render feature: Progressive.
- Master, tiled_after_profile_fix: LimitExceeded: experimental Render v2 geometry is empty or over its admission bound.
- Pilot, standard: InvalidRequest: registered executor does not implement certified nested media.
- Pilot, tiled_before_profile_fix: invalid parameters for `render.preflight`: unsupported render feature: Progressive.
- Pilot, tiled_after_profile_fix: InvalidRequest: registered executor does not implement certified nested media.

The engine now distinguishes the progressive request form from the
provisional-frame capability for an explicitly selected Penumbra Final
executor with no Preview profile. A focused policy test verifies that
legacy, non-Penumbra, Preview and ordinary progressive cases still
require the feature. Physical and budget admission are unchanged.

Both backends reported the same results. This is a saved-job admission
receipt, not a completed native render.

[Whole Opus preflight evidence](../../tools/penumbra/evidence/opus-saved-current-native-preflight.json).

### Native final tiled geometry and atlas capacity

The separate tiled final executor accepts up to 750,000 triangles, while
the ordinary image host retains its existing 150,000 triangle envelope.
The new lane keeps the global pixel/sample checks and independent GPU
binding checks, and enforces a 131,072-sampled-pixel limit per tile.
For more than sixteen planar bindings the route selects the previously
bounded compact atlas policy for qualified 512-square maps, keeping the
standard policy for small sources.

A native procedural 511-body scene with exactly 729,874 triangles was
rendered on Radeon and software Vulkan, without maps and with 104
bindings to 74 distinct maps. Every expected body center was present in its own disconnected region.
A few subpixel edge samples form isolated pixels at two samples per pixel. All 104 mapped
centers agreed with the independent linear color source; all 407
unmapped centers were unchanged. A geometry-only preflight at 750,000
triangles passed; 750,002 and 105 atlas bindings refused. Previous tiled
calibration PNG/EXR outputs were byte-identical.

The saved original Opus preflight was then replayed unchanged on both
backends. Raising the geometry capacity moved the first failure to the
sixteen-binding atlas limit. With the opt-in extended atlas the next
reported rejection was: InvalidScene: Penumbra admits at most four certified optical bodies. Neither test started an original
Opus render or changed the source design.

[Native capacity and saved Opus preflight evidence](../../tools/penumbra/evidence/opus-tiled-capacity-and-atlas.json).

![Native synthetic tiled scene, without and with atlas bindings](gallery/tiled-large-scene-atlas.png)

### Fifty certified optical bodies in the tiled final host

The tiled final route now admits up to 50 certified disjoint optical bodies.
The native analytic event IDs use a separately bounded range, and two
unsigned shadow-mask words cover slots on either side of index 32.
The standard four-body and legacy 32-body qualification hosts keep
their existing admission limits. The tiled path certifies mesh topology,
out-of-volume camera origins and retained clearance during both
preparation and execution. Interpenetration and finite straight-shadow
transport are still refused.

On Radeon and software Vulkan, eight native frames per backend exercised
all 50 analytic glass bodies, the optical return from body 50 at IOR
1.52, and directional shadow transmission with only body 50 enabled.
The shadow result was unchanged when reordering moved the marked body
from the upper mask to the lower mask. The calibrated transmission and
shadow controls agreed with independent Beer-law ratios, and the 51-body,
overlapping-body and finite-shadow cases refused. Existing 32-body and
tiled PNG/EXRs were byte-identical across the same backend.

The original 511-body Opus Master cleared the former four-optical-body
count gate on both devices. Its next real refusal is an opaque triangle
rejected during camera-relative geometry capture. No original Opus
render was started, and no part was modified or omitted.

[Native optical capacity and exact-Opus preflight evidence](../../tools/penumbra/evidence/tiled-fifty-optical-bodies.json).

![Native synthetic optical capacity and body 50 tint and shadow](gallery/tiled-fifty-optical-bodies.png)

### Narrow opaque triangle capture in the tiled final host

An original Opus opaque triangle had three distinct packed vertices and
nonzero double-precision area. The original edge rebase canceled both
products in Float32, returning zero area. Either cyclic vertex reordering
preserved winding and recovered the oriented cross product within 2.42%
of the source reference. The tiled path now uses that already bounded
opaque-only correction during both preparation and execution. Identical
positions, corner identity, face identity and attributes are retained;
a genuinely collapsed packed triangle still refuses.

The synthetic native PNG and EXR matched a separately pre-rotated
reference byte-for-byte on the RX 9070 XT and on software Vulkan. All
32 previous 50-glass PNG/EXRs were also unchanged. The original saved
Opus Master clears the prior opaque triangle on both backends and now stops at an
optical mesh self-intersection or non-topological contact. No original
image was rendered and the archived design remains unchanged.

[Native opaque precision evidence and exact Opus preflight outcome](../../tools/penumbra/evidence/opus-tiled-opaque-cyclic-precision.json).

### Whole saved scene with the private M2 connectivity candidate

The connectivity-only M2 candidate was applied to a **separate private
copy of the complete saved scene**, not to the authored asset. The copy
retains all vertex coordinates and all 50 filter triangles. Exactly 25
index rows changed; all but two archive members were byte-identical.
Outside the single changed content-addressed mesh reference, the
document metadata was byte-identical, including geometry assignments,
camera, lights, materials, and all 511 body identities.

Both native backends reopened the original and the copy using the saved
4K setup. The original still refused the internal glass cross. The
private copy moved past it and then refused an actual transverse
intersection between the glass toroid and its opaque support, in
agreement with the independent earlier geometry audit. The contact
validator now gives both zero-based render.scene body indices in its
error without changing optical admission, cancellation or resource
limits. A synthetic overlapping pair checks those indices, and all 32
prior native 50-glass PNG/EXRs were byte-identical. Neither full scene
rendered. No source/copy archive or private mesh data is published.

[Whole-scene comparison evidence](../../tools/penumbra/evidence/opus-m2-whole-copy-preflight.json).

### Copy-only repair witness for the crossed filter

The small mesh contains two identical five-point rims separated by 0.5 mm.
Its outer triangles go from the second-lowest plane back to the lowest
plane before rising, folding one strip over another. A narrowly validated
diagnostic produced two **separate copies** using the original 50 triangles
and preserving all rim coordinates and the bounding envelope:

| Candidate | Changed vertex positions | Result |
|---|---:|---|
| Reorder the two rims, retain the original underside center | 0 | Certified Float32 shell; no forbidden Float64 pair |
| Reorder the two rims, flatten the underside | 1 center vertex, 0.5 mm | Certified Float32 shell; no forbidden Float64 pair |

The first is the minimum-coordinate-change baseline, not a judgment that
the modeled underside is intended. Both were explicitly rendered in a small
native comparison using the same original IOR, extinction and closed-mesh
shadow request under the directional-only compatibility fixture. The original
crossed mesh was still refused. At 384×248 and 48 spp, both Vulkan backends
preserved identical coverage between the alternatives while their raw RGB
differed. This is not a render of the full Opus shot. No repair was applied
to the asset and no mode silently rewrites meshes.

![Actual Radeon renders of the two repair copies](gallery/opus-m2-filter-repair.jpg)

[Repair and native evidence](../../tools/penumbra/evidence/opus-m2-filter-repair.json)

[Aggregate audit evidence](../../tools/penumbra/evidence/opus-optical-shell-audit.json)

```sh
python tools/penumbra/prepare_opus_optical_audit.py ORIGINAL.sc INVENTORY.json SAVED_SHOT.json NEW_PRIVATE_DIRECTORY
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --synthetic
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- NEW_PRIVATE_DIRECTORY
# Append --world-pairs to preparation to stage verified placement probes.
# Read private-pairs.json, then run one candidate in both precisions:
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --pair-f32 PRIVATE_A.world32 PRIVATE_B.world32
cargo run -p solidcraft-gpu --example penumbra_optical_shell_audit -- --pair-f64 PRIVATE_A.world64 PRIVATE_B.world64
# To stage all remaining pairs, append --other-candidates to preparation.
python tools/penumbra/run_opus_optical_pair_audit.py AUDIT_EXECUTABLE PRIVATE_DIRECTORY PRIVATE_PAIR_RECEIPT.json
# Optional exact source witness: --witness PRIVATE_SHELL.tri64
```

Staged mesh payloads and private stable targets are not part of this PR.

## Acceptance checklist

1. **Keep the real shot whole.** Use the exact original stable-target inventory and saved appearance records. Capture hashes and an immutable CAD/shot receipt, and compare before and after the render. Do not substitute opaque surfaces, trivialize the transparent shadow model, lower geometry without explicit accounting, or replace scanned assets with generic colors.
2. **Make optical admission complete.** Lift the bounded host's optical slot and shell-size limits in a measured lane. Certify exact boundary winding, noncollapsed shapes, and robust entry/exit. Resolve AABB candidates by exact geometric separation where possible; distinguish contact from nesting and handle real nested media with ordered interfaces rather than silent overlap ignores.
3. **Carry the authored material/light features.** Exercise layered texture roles, coat and all seven aging layers on the original bodies. Validate the intended transmission/shadow behavior for the actual mixed emitters. Do not treat directional straight-through shadow compatibility as true refractive caustics.
4. **Prove whole-image quality and delivery.** Pass preflight unchanged, render the whole subject at modest resolution first, then qualify the original full 3840 × 2160 shot plus detail crops against a separate high-quality reference. Check coverage, shadows, optics, temporal stability, linear EXR and optional denoising with equal settings and no fallback. Stream or tile film accumulation if needed, while preserving cross-tile optical behavior and the authored camera.
5. **Catch architectural regressions.** Run native hardware and software diagnostics, test the exact saved setup after reopen, and keep the default Legacy renderer and CAD viewport untouched until the migration gates pass.

## Reproduce the audit and light regression

```sh
python3 tools/penumbra/audit_opus_contract.py INVENTORY.json SAVED_SHOT.json --full-opus
SOLIDCRAFT_GPU=hardware cargo run -p solidcraft-gpu --example penumbra_opus_punctual_lighting -- SAVED_SHOT.json ./opus-light-radeon all
SOLIDCRAFT_GPU=software cargo run -p solidcraft-gpu --example penumbra_opus_punctual_lighting -- SAVED_SHOT.json ./opus-light-software quick
python3 tools/penumbra/checks/check_opus_punctual.py ./opus-light-radeon ./opus-light-software
```

Generate the two JSON inputs from `render.scene` and `render.settings.get` on a separately obtained original Opus IV design. The experimental native example can also run `--full-preflight INPUT.sc "OPUS Master" NEW_RECEIPT.json`, which checks the untouched named setup without launching a render. See [the full-scene inventory audit](../../tools/penumbra/evidence/opus-full-original-audit.json) and [the verified native light controls](../../tools/penumbra/evidence/opus-punctual-native.json).

### Current canonical preflight: original body identified

The unchanged 511-body, 729,874-triangle original with `OPUS Master`
was opened and preflighted again on RX 9070 XT and forced llvmpipe using
the same current GPU source. Both refused before launch: optical body
**M2, five-sided smoked glass filter** (scene ordinal 381) still reports
a self-intersection or non-topological contact between retained
triangles 25 and 45. The error now names the owning body while
preserving the failure code and geometry checks. No archived bytes
changed. The separate raw-only 8K stream was validated on a synthetic
fixture and does not change this original-scene refusal.

### Copy-only clearance witness for the toroid cradle

A separate private derivative of the existing M2 connectivity copy tests
whether the curved toroid and cradle require transverse-contact handling.
The original thoroughly audited glass and the diagnostic M2 filter are
unchanged. An exact rational clipping test finds the portion of the
toroid below the original cradle top (including the intended clearance
margin). A top-access rectangular pocket was cut only in the 12-triangle
opaque cradle. The resulting 92-triangle support is consistently wound,
closed and retains the original envelope. An independent signed-volume
check accounts for all removed material (6.77% of the cradle). The
pocket has an intentional 0.05 mm construction clearance; this is a
gapped comparator, not a reconstruction of the authored glass–metal
interface.

Both Vulkan backends reopened the 511-body private derivative with its
saved master and no material or lighting substitutions. Native
preflight advanced beyond the toroid and stopped at the separate S2
phase plate and upper carrier shared interface (zero-based indices
284 and 285). This is not a successful full render. Preserve the
authored S2 bond rather than using the same clearance treatment for it;
the actual optical contact response remains a transport milestone. The
original archive and the earlier M2 candidate were unchanged.

### Native admission distinguishes the S2 bond from a crossing

On a rejected glass/opaque pair only, retained separation now checks
whether the same packed geometry proves a unique, outward, opposite-sided
support plane and a common patch of positive area. A successful geometry
certificate keeps the contact/clearance refusal and appends a **shared
support in packed traversal geometry** diagnostic, not a certificate of
authored contact. A failed certificate leaves the refusal unchanged.
Neither result admits the pair into ordinary shading. Resource errors
and cancellation retain their codes.

Radeon and forced Vulkan software identify the same 100 glass
primitives of S2 in the un-gapped private derivative. They still report
the toroid/cradle pair as touching or overlapping on the older
intersecting comparator. The synthetic CPU regression keeps paired
planes, a one-represented-ULP gap and a one-ULP penetration distinct.
The task did not substitute a material or write the original.

The saved carrier is labeled satin brass, metallic 1.0, roughness 0.32;
its authoring RGB and conventional dielectric UI value do not specify
measured complex optical constants. The phase plate uses IOR 1.51 with
per-millimeter attenuation. The remaining milestone is to combine the
proved interface and a separately specified rough in-medium conductor
in the real bounce path. Until then, no full optical frame is qualified.

### Explicit measured brass reference at the S2 medium index

The synthetic inset-bond executor now has an opt-in `--brass-reference`
case. It uses M. R. Querry's measured Cu70Zn30 optical constants
(CRDC-CR-85034, 1985) from the
[CC0 source table](https://github.com/polyanskiy/refractiveindex.info-database/blob/main/database/data/other/alloys/Cu-Zn/nk/Querry-Cu70Zn30.yml).
Six tabulated wavelength rows bracket Penumbra's three existing RGB-band
representatives. The reference uses the S2 glass IOR 1.51 and roughness
0.32 mapped to GGX alpha 0.1024. This is **a measured reference alloy,
not identification or alteration of the authored S2 carrier**.

Radeon RX 9070 XT and forced llvmpipe each exported six native images.
The index-matched comparison isolates the local Fresnel/GGX response
without slab entry, exit or internal returns. At normal and oblique
incidence the largest difference from independent hemisphere quadrature
was under 0.000018 in linear RGB. In the same comparison, treating the
reflection as occurring in air instead of glass changed a channel by
0.0687. In separate actual-IOR slab controls, introducing the saved
glass attenuation reduced all three channels without changing coverage.
Reversing the captures preserved native PNG and raw EXR exactly.

The checked render still uses a synthetic inset interface. It does not
shade the actual S2 bonded geometry or set a production material.

```sh
cargo run -p solidcraft-gpu --example penumbra_rough_bonded_contact -- NEW_OUTPUT_DIRECTORY --brass-reference
python tools/penumbra/checks/check_brass_reference_bond.py NEW_OUTPUT_DIRECTORY
```

### Exact S2 shared-face event and measured-reference closure in one dispatch

This diagnostic exercises the exact retained 6,728-triangle S2 plate and
12-triangle carrier. It independently certifies the positive-area support
and resolves the real primitive at the nearest GPU event before evaluating
rough reflection, in the same dispatch. The closure uses explicit measured
Cu70Zn30 optical constants, not inferred optical constants for the model's
alloy. Its incident IOR, Beer coefficients and roughness are the S2
parameters documented above. An f64 direct complex-Snell Fresnel/Smith/Beer
calculation checks each nonzero sample against the returned direction and
exact support-plane segment. A zero lobe sample is not redrawn. Loss of
certified samples and a collapsed lobe are rejected.

The RX 9070 XT and forced llvmpipe each checked 800 sample receipts (100
primitives × four incident directions × two traversal orders); each
recorded two zero-weight samples. Their maximum absolute linear RGB
errors were respectively 1.851e-7 and 2.583e-7 and maximum incident travel
error 1.363e-10 mm. Reversing input traversal preserved optical receipts
exactly. In each order 32 nonpatch rays and 16 nearer blocker rays emitted
no optical receipt; a glass-only scene also emitted none. Synthetic
control and prior explicit material renders were retested separately.

This completes a retained-geometry + closure microproof, not end-to-end
transport. No reflected ray was advanced through a full scene, no
material or project was changed, and the normal tiled renderer still
refuses this bonded contact. Production must tie the event to live ray,
material, queue and scene identity and retain the incident medium across
subsequent bounces. The overlapped toroid and other unresolved contacts,
finite-light curved refraction and the authored Opus full render remain
independent acceptance gates.

### Reflected S2 continuation within the original glass

The measured-reference probe now carries its sampled reflected direction
into another traversal of the same retained assembly while the incident
medium remains S2 glass. The axial coordinate starts on the exact retained
support plane, with the tangential coordinates represented in Float32.
Traversal includes every body in this two-body test; it does not select a
plausible glass exit by filtering other geometry. A result returned with
the wrong occurrence, an error, a miss, or a zero-weight branch continuing
a ray fails before any output is reported. The diagnostic currently stops
at the next outward surface; it does not shade that subsequent interface.

Each backend found the independently predicted next glass primitive for
all 798 nonzero samples; neither of the two zero-weight samples advanced.
The FP64 triangle replay over the retained glass agreed with the travel
distance within 1.593e-5 mm on RX 9070 XT and 1.178e-5 mm on llvmpipe.
Changing packing order preserved the per-ray continuation receipts on
both devices. The bounded replay uses the GPU's represented origin and
direction, not a certificate for every possible near-seam production ray.

This is not admission for other opaque contacts or for a job. The next
stage still must preserve a certified carried origin and uncertainty bound
through ordinary full-scene traversal and integrate exit Fresnel,
absorption and queue ownership in the renderer's real shade stage.

### Second real interface: exit shading and two-leg absorption

The same device dispatch now shades the next matched outward glass face
using Penumbra's smooth dielectric interface. It applies the second Beer
segment before either a refraction that clears the medium or an internal
reflection that retains it. The independent FP64 test derives the face's
outward normal from the authorized retained triangle, replays dielectric
Fresnel and Snell in the opposite normal convention, and compares final
RGB transport to both traversed lengths. Critical-angle/branch ambiguity
is refused by the diagnostic rather than containing an arbitrary branch.

Each backend checked 798 nonzero samples: 64 transmissions, 728 total
internal reflections and six sampled Fresnel reflections below the
critical angle. Deliberate zero-valued branch draws probe the latter;
these counts are not physical rates. The maximum direction discrepancy
was 5.461e-7 on RX 9070 XT and 4.837e-7 on llvmpipe; maximum two-leg
linear RGB discrepancy was 2.615e-7 and 2.830e-7 respectively. The two
zero-weight samples still emit neither continuation nor shade output;
reordered packing preserves the full receipt. Both backends pass the
synthetic control and retain the prior twelve output files per backend
byte-for-byte.

The scope is the exact retained S2 two-body test with the previously
explicit measured brass *reference*. It does not activate this path in
the desktop or perform subsequent scene-wide transport or finite-light
caustics. Preserve the still pending precision/ownership and production
admission gates.

### Reflected-leg opaque occlusion control

For the supported S2 diagnostic, insert one opaque witness at a time
between the measured-reference reflection and the independently verified
glass exit. The witness is synthetic; the underlying S2 glass and carrier
are the original retained geometry. A separate Float64 plane intersection
computes its travel on the exact represented reflected ray. The incident
ray must miss the witness, and the original bond event and sampled
reflection must stay unchanged. A nearer opaque occurrence must win in
both packing orders and emit no glass-exit direction or weight. This tests
the second leg, not the existing incident-leg blocker control.

RX 9070 XT and forced llvmpipe each passed four S2 and two synthetic
controls per packing order, alongside the prior 798 S2 exit comparisons,
two structural tests and twelve byte-identical image files per backend.
The witnesses exercise a local refusal, not optical shading of arbitrary
opaque materials inside a medium. Nothing is admitted to normal scene
transport, and this result does not qualify the original full render.

An isolated shader mutation relabeling the second-leg blocker as glass
failed the specific occurrence check on both backends. The mutation is
not part of the renderer.

### Native finite-rotor first-through receiver deposits

The isolated compensated rotor probe now accumulates device-path receiver
deposits in a separate compute pass. Each cell gathers ray receipts in a
fixed index order without floating-point atomics, retaining independent
counts and wattage for the two finite emitters. A 16 × 16 receiver grid
covers a half-open rectangle; rejected, direct, TIR, or outside branches
do not contribute to this refracted first-through ledger.

On RX 9070 XT and forced llvmpipe the deposit counts in all cells for both
emitters match the exact CPU-path reference. Maximum absolute per-cell
flux differences were 3.0e-10 W and 5.5e-10 W at one watt per emitter, and
the aggregate refracted first-through fractions were about 0.2069522 and
0.1980544 W/W. Reversing the packed face order leaves the complete ledger
byte-identical per backend. Three CPU controls check half-open edges,
wrong-bin or swapped-source counts, and invalid or incomplete flux.

This verifies a native deposit primitive on a bounded test, not a render.
It is intentionally not the multiply scattered caustic, a native
`Run` image input, or a full Opus scene pass. The original source asset
and finite source/receiver fixture are not distributed here.

### One real interior reflection: finite receiver exclusion

The same bounded rotor probe now follows a single interior Fresnel
reflection, including TIR, to a separately verified third interface.
It includes Beer attenuation over both internal segments. The exact
CPU oracle and both native Vulkan adapters agreed in both mesh
packing orders. Of 256 rays, 20 missed the rotor, 233 reflected and
exited toward the source, and three exited without landing on the
forward screen. The forward first-reflection ledger was exactly zero
on both backends. In the first-through control the 232 prior receiver
arrivals remain unchanged.

This is strong evidence against spurious forward energy in this setup,
not a positive forward multi-reflection caustic. The present diagnostic
does not add a generic branch sampler or enable this path in Final.

A separate virtual receiver on the source side (it does not intercept
the incoming panel rays) turns that zero-forward test into a positive
once-reflected control. Of the same 256 input paths, 233 deposit energy,
three miss the new receiver and 20 miss the rotor. Both adapters and
both triangle orders match the exact CPU classifications and per-emitter
counts. CPU flux is about 0.01108545 and 0.00838344 W/W from the two
emitters. The native maximum per-cell difference is 5.31e-10 W,
the Radeon position discrepancy is at most 2.50e-5 mm, and reversing
triangle input preserves each adapter's receiver bytes. This is still
one isolated branch, not image transport enabled in the renderer.


### Matched native preflight after the aging ABI change

On Dec 5 at 16:39 UTC, rebuilt the native document, IO, engine, GPU and
preflight harness with consistent dependencies, retaining the pinned
aging-capable render library. This is a focused reconstruction rather
than full upstream CI. In the unchanged private 701-body M2 connectivity
diagnostic derivative, the light-only, camera-only, camera-target-only
and camera-orbit-only cases all stopped at the same glass/support pair
on Radeon and forced llvmpipe. Verified all eight refusals, the
unchanged file bytes and a read-only session; no image job was started.
This restores the reproducible baseline after a mismatched library
prevented the prior harness from running. It does not repair the contact,
qualify a 981-body scene, bypass the original Opus IV M2 issue or claim
that any of the nine full-resolution regions passed.


### Crossing classification of the actual Opus V stop

The matched engine reopened the unchanged 701-body diagnostic file and
extracted just the two placed occurrences identified by the eight failures.
The exact surface classifier found 68 transverse face pairs in the
Float64 and separately centered Float32 representations on the same pair,
with no coplanar face area, coplanar boundary or unresolved boundary case.
This distinguishes a true crossing from a false positive introduced by
quantization, without publishing any source geometry or claiming to have
executed curved-glass native transport. The isolated compute gate handles
the opaque-before-glass and glass-before-opaque decisions, not the actual
live trace/shade integration. Admission and the original assets are unchanged.


### Chained physical attenuation on the authored crossing fixture

The isolated ownership readbacks from both Vulkan devices were checked
against the exact authored-pair replay before constructing the attenuation
dispatch. Each distance enclosure was keyed to the exact pending ray,
and each subsequent receipt identifies its previous owner and destination
facet. The visible branch counts are unchanged (33 opaque-first, 101
glass-first). Signed-forward physical distance is distinct from the
intersection parameter; no uncertain/omitted ray is forced into a
branch. Declared fixture RGB extinction—not a new calibration of coating
or conductor material—matched the independent Beer result to 1.76e-7.
This is a chained diagnostic, not yet Penumbra's ordinary shader path.


### Real deferred wavefront with a nominated support material

The earlier two-dispatch ownership/Beer diagnostics now have a separate
native resume/shade witness. A synthetic closed-glass fixture parks two
live rays after ordinary native intersect; exact CPU replay proves the
front-facing blocker before the glass exit. The qualification runner
installs the correct triangle and signed-forward travel, applies the
disjoint physical-distance Beer once, and consumes the typed claim
without executing ordinary opaque-in-medium lighting. Invalid or partial
replies do not publish paths or film.

An isolated retained replay on the real Opus V pair's 5,132 triangles uses
two authentic preceding glass rays and the actual support normals. With
declared absorber and explicit ideal-conductor controls, both Vulkan
adapters and mesh packing orders agree with independent attenuation/
Fresnel checks. Modeled conductor data was **not inferred** from the
original artistic material; no asset was edited or exported. The
reflective path restores split origin and keeps the dielectric on
enqueue. Full curved automatic ownership, subsequent tracking, authored
material and the high-resolution gates remain open.


### Controlled reflected return reaches real glass shade

Both native intersect passes in the controlled support replay now park
the exact retained rays themselves. The first takes rays after their
seeded glass entry and resolves the nominated actual support; the
second starts from that support's split origin produced by native
mirror shade. The exact CPU resolver considers the full retained pair
for both replies and consumes only the certified zero at the previous
support. A second glass hit, including a return to the original glass
face at positive travel, still reaches the usual dielectric shade.
Independent Fresnel and Beer checks match the two retained rays across
both pack orders and both adapters: one exits and one remains inside.
Stale second replies do not change either live ray or the film.
This controlled support test does not enable full curved optical scene
admission, or qualify production material/secondary caustic transport.


### Native first refraction in the test-camera rays

The isolated exterior runner no longer seeds the first refracted direction.
The two selected rays begin in air, and the actual native intersect and
shade stages enter the curved glass and choose transmission at the fixed
control seeds. The host checks the native result against exact first
mesh identity and independent Snell math before creating any support
reply. It then verifies support ownership and its controlled conductor
response, followed by the subsequent owner exit or internal reflection.
Both hardware and software agree. This still uses a two-ray test camera,
not a whole image crop or an admission policy for the original material.

## December 5, 19:09 UTC: native camera-grid and first exterior hit

`probe_deferred_wavefront.rs --camera-grid` allocates a bounded tile of at
most 4,096 rays and executes the real WGSL primary and exterior intersect
stages. It takes camera uniforms, never injected host rays. The host checks
every queue address and post-primary PCG state, then compares the first hit
against an independent exact CPU replay of the actual native f32 ray.
A separate native regional dispatch must match the corresponding full-grid
path and first-hit bytes. This qualification mode does not shade, produce an
image, change production admission or lower the precision requirements.

The retained Opus V pair had 5,132 facets. Two fitted test cameras
(orthographic and perspective), with two sample ordinals each, supplied 480
unique addresses: 394 misses, 78 first glass entries and eight opaque first
hits. Both packing orders and both adapters agreed on the event type at
every address: 1,920 full-grid ray checks and 560 regional checks. Replaying
the previously certified two-ray exterior/return fixture still rejected the
stale response and preserved its two actual reflection/refraction results on
Radeon RX 9070 XT and software Vulkan. Boundary suite: 267 passed, one skipped.

These are cameras fitted to the actual retained glass/support geometry, not
the saved Opus V camera, a shaded crop, material/lighting validation or the
complete scene. Next: use independently pinned saved camera uniforms and
carry mixed live and deferred addresses through native shading and exact
support return before attempting a real Opus crop. Do not publish private
shape, camera, sample or position data.
