# Boundary event precision contract

The native renderer must not infer the order of close surfaces from rounded
travel alone or infer the ray's medium just from a rounded continuation origin.
A detected medium mismatch is a refusal, not permission to flip a face, widen
a global epsilon, or continue an inconsistent path.

## One contract for mesh boundaries

1. **Capture.** Preserve body, face, triangle and surface provenance. Keep the
   locally expressed geometry and transform revisions in the certificate. Invalid
   overlap is not numerical uncertainty. A bonded contact requires a separate
   geometric certificate; two nearly equal hit distances do not make a bond.
2. **Intersect.** Compute in local differences, retaining an explicit two-word
   ray origin. Use a fast answer only when the sign and travel bounds certify it.
   Edges, grazing hits, parallel/coplanar lines and ambiguous closest-hit
   intervals take a precision path or are reported as unresolved.
3. **Order.** Choose the first candidate only when its upper travel bound is
   below the competitor's lower bound, or a more precise comparison proves it.
   Do not choose by normal orientation, BVH order, fixed slop, or primitive ID.
   Classify exact coincident candidates using certified topology. A closer
   independent blocker must remain visible to the arbitration.
4. **Continue.** Record the single oriented surface event, point and medium
   transition. A reflected ray retains its incident medium. Continue from the
   same mathematical point and consume the same event at exactly zero travel;
   this is not a minimum distance that can erase nearby distinct interfaces.
   An unowned coincident continuation requires classification, not suppression.

## Executable CPU reference

The [reference and tests](../../tools/penumbra/boundary-reference) are isolated
from the renderer. The rational oracle evaluates retained binary values without
rounding intersection parameters. A separate Rust model encloses results with
outward-rounded f64 intervals and explicitly defers undecidable cases. Its
arithmetic is a correctness model for a future WGSL fast/precision path, not a
claim that the GPU has a native f64 implementation or that these paths ship.

```sh
cd tools/penumbra/boundary-reference
python3 -m unittest -v
rustc --edition=2024 --test filtered.rs -o /tmp/penumbra-boundary-tests
/tmp/penumbra-boundary-tests
python3 crosscheck.py
```

Ten oracle tests include 500 constructed near-parallel cases, exact medium
ownership, a legitimate close exit, and duplicate/contact-edge refusal. Four
interval tests cover float-rounded distance ties, split origins, conservative
boundary decisions, and independently prescribed grazing travel. In 5,875
deterministic cross-checks the filter certified 324 hits and 4,542 misses, and
deferred 1,009 cases; there were no contradictory definitive decisions. This
sample is intentionally edge-heavy and is not a performance estimate.

## Native integration gates

- Feed identical retained inputs to the CPU oracle and candidate shader. Compare
  traversal order, orientation and consumed interface identity in both
  Radeon and software Vulkan, including forward/reversed primitive order.
- Preserve the exact topology of certified contacts and reject stale contact
  descriptors after geometry, transform, or material changes. Evaluate noncoplanar
  shared edges separately instead of assuming they are duplicate hits.
- Verify the original regression rays and a separate set of close but real
  interfaces. Then test image consistency and inspect the cost of the selective
  precision path. Native full-frame acceptance still requires zero unexplained
  boundary rejects and independent validation of PNG/EXR artifacts.

### Isolated WGSL interval probe

`filtered_probe.wgsl` uses conservatively widened f32 arithmetic, local
differences with carried origin words, and strictly disjoint distance bounds
for ordering. It intentionally defers uncertain cases; it neither forces a
normal orientation in a tie nor resolves exact topology inside the shader.
The input range is bounded and subnormal-sensitive intermediates are widened.
This is a stage-one probe, not the native precision fallback or production
shader. Reproduce with Python `wgpu` 0.33 and a Vulkan adapter (optionally set
`PEN_TEST_REQUIRE_SOFTWARE=1` for the CPU adapter):

```sh
cd tools/penumbra/boundary-reference
WGPU_BACKEND_TYPE=Vulkan python3 run_probe.py
```

On Mesa llvmpipe 25.0.7, the rational oracle agreed with all definitive
decisions: 306 hits, 4,527 misses, and 1,042 conservative deferrals among 5,875
cases. An additional 1,450 paired trials with reversed candidate ordering
certified 720 strict depth orders and deferred 730, with zero contradictions.
Hardware conformance, precision fallback, nearest BVH arbitration and complete
image integration remain separate gates. The synthetic defer rate is not a
scene cost estimate.

The same probe produced exactly those aggregate synthetic results on an AMD
Radeon RX 9070 XT (RADV, Mesa 26.3.1), using the small wgpu 30
`probe_native.rs` harness and `run_native_probe.py`. The harness expects a
`probe_native` binary beside the script (dependencies: wgpu 30 with Vulkan,
WGSL and std features, and pollster). It refuses a different hardware adapter
instead of reporting a software pass as Radeon. No full images or shaders in
the normal path run through this harness.

On the four retained Opus V incidents, five of eight triangle predicates
deferred and all eight candidate-order tests (including source-order
reversal) deferred. The filter found no contradictory definitive result;
it deliberately does **not** solve those ties. Those cases are the acceptance
set for a precision path with exact event/topology semantics, not grounds
for changing the current renderer default.

### Isolated exact dyadic WGSL fallback

`exact_probe.wgsl` interprets each retained binary32 word as an exact dyadic
rational, using only unsigned integer limbs and a signed base exponent.
Non-finite inputs, accumulator-capacity overflow, ray/face coincidence, and
unowned edge/origin hits defer. The comparison never divides: for two
interior hits with positive denominators, it compares
`numerator_a * denominator_b` against `numerator_b * denominator_a`.
A single certified hit wins against a certified miss, never against a
deferral. An exact tie is handed to topology classification, not settled
by arrival order. Carry and digit bounds are documented in the shader;
the 384-bit magnitude cap is a fail-closed probe limit, not a scene limit.

Rebuild the same native harness, then run
`PEN_NATIVE=1 python3 run_exact.py` from the reference directory.
Omit `PEN_NATIVE` to try the wgpu-py software Vulkan harness; this slower
reference has not cleared the software-backend performance gate. On the
RX 9070 XT (RADV, Mesa 26.3.1), the isolated exact probe matched the exact
CPU oracle on all definitive results: 324 hits, 4,542 misses, 1,009
deferrals over 5,875 lanes. It resolved 1,060 of 1,450 depth trials and
728 of 1,168 oblique pair trials; the remaining pairs were exact ties.
All 19 extreme-exponent/non-finite control inputs took the expected path.
It also recovered the closest genuine triangle in all four historical private
witnesses, in both candidate orders: the exterior in two thin opaque
pairs and the genuine forward re-entry in two already-invalid rounded
glass origins. No Opus geometry or raw ray contents are distributed.

This addresses **predicate and order**, not **origin reconstruction**. A
correct re-entry result from an already corrupted origin does not repair
that origin. The next integration gate is to retain previous event
identity, construct a two-word continuation with a certified error bound,
and demonstrate that candidate enumeration/BVH traversal conservatively
preserve every possible first event. A continuation can consume only its
certified zero-distance incident event; a different material or nearby
face must survive. Measure the fast-lane deferral frequency and precision
queue cost on real scenes before choosing this implementation for
production. The fallback is not registered in the image renderer.

### Surface-anchored continuation reference

`continuation.py` checks the same exact incident event against the incoming
ray and against the triangle's barycentric reconstruction. The outgoing branch
must be oriented to the correct side of the recorded face, and reflection must
preserve the previous medium. The resulting exact root is authoritative. A
triangle-local high/low f32 representation carries a separately rounded-up
Cartesian error radius; the rounded words alone are not the new path origin.
The enclosing rational slabs may reject geometry only when *every* origin
in that enclosure misses. A fast lane that cannot carry its bound defers.

A geometry revision token protects this reference contract against stale reuse.
At zero distance, only the complete list of immutable incident primitives
may be consumed. A matching body, material and plane are not permission to
erase another primitive. Both triangles of a known welded seam, and both
primitives of an authorized bond, must have been captured as part of the same
event. A different coincident hit, a changed primitive or a lost source
primitive is unresolved. The model uses a complete candidate inventory; it
does not assume the GPU BVH currently satisfies that requirement.

`python3 -m unittest -v` now runs 21 tests, including non-dyadic local
origins, subnormal residuals, stale and incomplete events, zero-distance
negative controls, welded and bonded cases, real interfaces separated by
2^-45 in scene units, and 1,000 deterministic forward orientations against
closed conservative slabs. This is a CPU qualification of the contract,
not production ray state, BVH integration, or a full-frame claim.

A controlled retained-geometry replay used two actual prior glass faces and
their recorded outgoing directions. The original rounded words produced an
inconsistent entry into occupied glass in each case. An independently
constructed incident ray on each face supplied a certified anchor; the same
outgoing direction then found a real positive-distance exit, unchanged under
candidate-order reversal. This is not a reconstruction of the unrecorded
incident rays and does not qualify the original full 8K frame.

### GPU broad-phase probe for an enclosed continuation

`enclosed_slab.wgsl` uses each local high/low origin and its separate residual
radius, then computes strictly enclosing forward-box intervals in the
triangle's anchor frame. It can prune only when the interval is empty. A
parallel axis with an uncertain origin is kept if that origin range overlaps
the closed slab, including a zero-distance face. Invalid, non-finite,
subnormal, or out-of-range retained input defers rather than becoming a
miss. This probe cannot certify a mesh hit or authorize a medium transition.

Rebuild the same native test harness and run
`PEN_NATIVE=1 python3 run_slab.py`, or omit the environment assignment to run
the wgpu-py llvmpipe harness. On RX 9070 XT / RADV the rational CPU oracle
found 900 possible forward intervals among 5,004 supported trials. The
shader retained all 900, bounded both endpoints, retained 130 additional
overlapping/uncertain cases, certified 3,974 misses and refused five
invalid/unsupported controls separately. There were no false prunes.
The control with a perpendicular offset is retained only when the
nonzero origin radius is included. This is not a calibration of
production BVH/node bounds or a claim that the path is already integrated.
The separate llvmpipe 25.0.7 software Vulkan run matched every aggregate and bound check.

### Precision queue and nearest-event arbitration

The reference arbiter in `candidate_queue.py` is deliberately separate from
the box and triangle tests. Among conservative candidates, a certified
positive hit contributes an upper travel bound. A different candidate can
be dropped only when its proven lower bound is **strictly** beyond that
upper bound. Exact equality and unavailable bounds reach precision
arbitration. A single certified hit can take the fast route only when
every other candidate was certified absent or strictly farther. The same
rules retain a third independent surface and don't infer a bond from equal
distance. A full precision queue is reported explicitly, never treated as
a miss or filled with an invented representative hit.

Twenty-eight reference tests now include 1,100 deterministic multi-candidate
sets compared against exhaustive exact first events with reversed candidate
order, plus explicit equal-distance seams, bonded/refused contacts, unknown
lower bounds, malformed records and queue overflow. This describes the
required semantics of a future native precision queue, not its capacity,
memory layout, traversal integration or performance.

### Admission must distinguish touching from shared volume

A backface in a ray's current medium is not necessarily a bad nearest-hit
choice. In private retained scene replays we separately recovered a rounded
continuation on the wrong side of glass, and genuine paths whose prior
dielectric boundary and outgoing origin both lie strictly inside a closed
opaque carrier. For these latter paths the positive opaque backface hit was
the true exit of that carrier. Better traversal precision cannot authorize
two occupied materials at the same point.

`box_contact.py` is an exact reference for complete axis-aligned box meshes.
It validates outward winding, positive volume, corner and edge incidence,
and full rectangular-face coverage. Then it distinguishes strict separation,
zero-area touches, face-only contact, and positive-volume interpenetration.
An authorized dielectric-to-opaque bond needs immutable revisions and an
oppositely oriented face patch with a strict interior; coincident edges,
stale approvals and overlapping volumes are not bond certificates. A
sub-ULP gap or overlap in source exact coordinates does not become an
authored bond just because binary32 rounds it to zero. General CAD solids
need an independently certified policy and complete carrier classification.

The 35-test reference suite includes 480 exact pair comparisons with reversed
orientation/ownership, plus rejection controls for missing, duplicated,
misoriented and mixed faces. This is classification, not a Boolean repair
of a design and not an implementation in the app. A permitted opaque-vs-glass
material partition needs separately verified geometry and preserved boundary
provenance; a permissive contact probe does not establish one.

### Reference conforming partition with explicit opaque priority

`box_partition.py` constructs an exact common cell arrangement for two
certified, axis-aligned material solids. With explicit revision-bound
opaque priority, the opaque volume is unchanged and the glass is the
set difference. Outer planes remain traceable to their source; a new
cut surface is labeled as an interface and carries the same face key
on both material sides. The opposing triangulations have the same
diagonal. Surfaces between cells of the same material are not emitted.
Both material shells must validate as closed and oriented. The
reference refuses zero-area nonmanifold contacts, stale authority, and
any partition that would remove an authored occurrence entirely.
It does not promise persistent CAD face names at newly cut boundaries.

The 40-test exact suite includes 270 deterministic box arrangements
and independent signed triangle-volume checks, a hollow region, separate
fragments, and a valid glass-to-opaque boundary event that is rejected
without contact authority. The separate `box_partition_engine.rs` fixture
exercises SolidCraft's native analytic CAD tool, not the renderer:
`solid.combine` cut with tool retained changes 8 mm³ of glass to 7 mm³,
leaves the 2 mm³ opaque tool unchanged, and removes exactly one
interference without leaving any unchecked pair. Both analytic faces
contain the same point with opposing outward normals. The former
overlap point classifies as outside glass and inside metal. The Rust
fixture uses the workspace's `solidcraft-engine` and `serde_json`.

The tests do not reauthor the Opus models or claim native Penumbra
contact support for arbitrary cuts. Imported faceted shells, conforming
tessellation of coincident trimmed surfaces, stable material/face
provenance and revision invalidation still require qualification.

### Enclosed-origin triangle predicate and actual incident-ray replay

`enclosed_triangle.wgsl` extends the determinant filter to take a primitive
anchor, two local position words and three independently enclosed residuals.
It applies the residuals before testing triangle and travel signs. Closed
zero/edge intervals and unsupported word ranges defer. The source primitive
needing consumption is not silently discarded in this kernel. The input
bits are checked before subnormal values can be mistaken for exact zeros.

Run `PEN_NATIVE=1 python3 run_anchor.py` with the rebuilt native harness,
or omit that variable for the llvmpipe Python harness. AMD Radeon RX 9070 XT
and software Vulkan returned the same 1,662 misses, 352 hits and 588 deferrals
over 2,602 inputs. An independent exact rational center-and-corner check
made 12,408 comparisons with zero contradictions. The positive-near-hit
control keeps its certified depth; expanding the residual across zero
explicitly defers.

A separate private instrument retained both adjacent bounces at the original
camera ordinal for two real failure cases. Using the **recorded incoming**
ray, an interior point on the preceding facet, and the recorded outgoing
direction, the exact reference avoided a false glass re-hit in one case
and recovered a previously skipped positive glass entry after reflecting at
metal in the other. The Radeon interval probe rejected the false glass
candidate with the anchored origin and certified the recovered entry. It
properly deferred zero-travel source faces. A farther genuine exit can still
be certified; traversal must choose the earlier entry rather than suppress
the farther exit by identity. This is a local retained-geometry replay, not
an integrated continuation, camera render, or fix for overlapping materials.

### Hybrid next-event fixture

`hybrid_trace.py` joins the immutable exact anchor, conservative CPU BVH,
GPU interval triangle probe, strict depth arbitration, and exact unresolved
replay. A new accepted hit becomes the next anchor with the correct medium.
The source facet enters the exact queue for zero-event ownership; it is not
discarded from the scene by ID. Vertices or directions that cannot be
losslessly packed as binary32 bypass the GPU predicate. Stale revision,
lost source identity, a foreign coincidence, and queue overflow fail closed.

Run `PEN_NATIVE=1 python3 run_hybrid.py` with the native harness, or omit
the variable for llvmpipe. In both tests a finite gap of 2^-36 scene units
after an opaque bounce survives: first glass entry, then glass exit. The
result and receipts agree under reversed primitive order. The independent
non-dyadic near-blocker control remains a distinct closer surface after
exact replay. There are four negative controls.

For two actual private retained bounces, a conservative full-inventory
mesh search fed the hybrid arbiter and reproduced exact next events in
both retained candidate sets. One ray correctly reached another opaque
object after avoiding a spurious same-shell boundary. The other hit the
previously skipped dielectric entry. Both reduced to two exact primitive
evaluations (including the incident facet) after conservative traversal.
These two isolated scene rays are not a throughput estimate or proof of
production GPU traversal, light visibility, contact meshes, or full-image
quality. Neither the installed renderer nor the design was changed.

### Native storage split before any origin-policy change

The wavefront path state now carries a dedicated continuation low word
and a distinct shadow origin. The shadow segment represents only
direction and range, so a sentinel in a visibility payload no longer
decides which low components intersection will read. The effective
shadow and transport positions remain as before; this commit does not
remove an offset, certify an edge, or enable the new anchor policy.

The Rust allocation/admission and report estimates include the 32-byte
increase per active sample. Naga confirms a 176-byte shader path stride
with non-overlapping shadow segment, shadow origin and transport low.
Before and after the change the Radeon renderer produced byte-identical
13 PNGs and 13 linear EXRs on the disjoint-optics suite, including
receiver shadows, a rectangle light and large placement. An additional
private authored 4K-lattice tile gave identical validated raw float
samples. These are storage/addressing regressions, not a claim that the
previous offsets correctly handle every optical contact.

The native storage regression also completed under software Vulkan:
all 13 PNGs and all 13 linear EXRs were byte-identical between the two
layouts on llvmpipe, and the fixture's guarded negative cases passed.

### Native faceted import isolation control

The separate `box_partition_import.rs` fixture starts with a synthetic
document containing two closed triangle-mesh imports, not pre-existing
analytic CAD solids. Inspect refuses to certify interference for those
original meshes and lists both as unchecked. In an independent working
copy, `mesh.convert` at a specified tolerance makes editable solids,
the native overlap test confirms one interference, and the same retained
tool cut removes it. Certified analytic quantities are 8 to 7 mm³
for the converted glass and 2 mm³ unchanged for the opaque carrier.
The shared analytic contact point has opposed outward normals. The
original document still reopens with both meshes intact.
This qualifies the rectangular closed-mesh workflow, not mesh conversion
of arbitrary curved Opus assets or render-ready contact tessellation.

### Live native anchor injection control

A private experiment supplied the independently reconstructed origin to
the new native transport fields at two original camera ordinals. It required
the retained origin and direction bits, previous face identity, and occupied
medium to match the recorded tape before replacing anything. The usual
native triangle traversal then selected the same opaque hit and the same
close dielectric entrance as the independent full-inventory hybrid check.
The returned distances were within one binary32 step of the reference.
The run captured the next event and deliberately refused image export.
This establishes that the new ABI can carry a correct anchor through the
live path. It does not construct general anchors inside the production
renderer or correct an interpenetrating design.

The live negative control deliberately supplied a wrong prior primitive
and was refused without replacing the origin. Independently, the same CAD
procedure succeeded on an isolated private curved glass/metal pair cloned
from retained scene geometry. The imported closed glass and opaque meshes
were initially marked unchecked; converted solid measurements matched the
retained signed mesh volumes to within 1.3e-11 relative in that pair.
The native cut reduced one checked interference to zero while retaining
the full opaque carrier and keeping the source mesh document unchanged.
This verifies an initial curved-case CAD partition but not matching
renderer tessellation, material transfers, or a full design derivative.

### Portable bounded anchor construction

`filtered::make_anchor` computes a continuation enclosure from the
retained incident origin, direction and triangle, without moving along
its normal or accepting an externally chosen point. The strict incident
test supplies travel and orientation. Outward-rounded f64 intervals
independently enclose local coordinates via barycentric reconstruction
and the incoming ray; the intersection of those enclosures constrains
each component. The binary32 high/low output carries a conservative
per-axis radius, including the packing residual. Exact edge, zero or
ambiguous events return no fast constructor result rather than guessing
a previous surface. It still needs immutable topology/provenance checks
and access to exact refinement.

`rustc --edition=2024 -O anchor_f64_cli.rs && python3 run_anchor_f64.py`
from the reference directory cross-checks the constructor against exact
rational incident hits. Across 7,579 axes, oblique, grazing and degenerate
trials it produced 2,024 certified anchors and 5,555 non-admissions, with
zero enclosure/orientation contradictions. 1,885 certified records had
a nonzero low word. The maximum tested local radius was 3.91e-10 scene
units. The non-admission rate in this sample is not a render rate: it
includes misses, parallel rays, and deliberate edge cases. This is a
portable precision-lane producer, not a GPU hot-path constructor.

Both actual incident tapes from the live control also passed this producer
without supplying a saved intersection point. Loading its generated words
into the private native control selected the same opaque and dielectric
events again. This test passes words through the current live path but
does not yet use the residual to drive live ambiguity handling.

A follow-up private tessellation test on the curved cut produced two
individually closed, oppositely facing mesh boundaries. The CAD contact
faces were close in binary64, but independent conversion to the retained
binary32 layout produced **no identically keyed shared contact triangles**
among the preliminary pairs. That does not measure a physical gap;
the faces can have different diagonals and coverage. It explicitly rules
out treating the independently tessellated pair as one welded event
without shared topology or an independent common-footprint certificate.

### Bounded GPU candidate reduction

The isolated `select_packet` Vulkan entry point reduces up to eight
candidate lanes over one bounded continuation. It discards a candidate
only on a certified miss or when its lower travel bound is strictly above
a certified hit's upper bound. An interval overlap, a zero candidate, or
an unbounded deferred candidate survives. Unenumerated slots are never
treated as misses: an incomplete packet reports overflow. Different
origin, direction or error-bound words in one packet produce an invalid
receipt. The caller must enforce stable unique primitive IDs and an
immutable geometry revision; the shader does not resolve prior event
ownership. The fast status is **packet-local** and cannot commit a medium
transition or arbitrarily discard candidates from another packet.

`python3 run_candidate_packet.py /path/to/probe_native` compares the fused
interval and reduction stage against individual GPU certificates and an
exact CPU oracle. The RX 9070 XT and Vulkan llvmpipe both reported 1,248
packets: 41 misses, 831 single certified candidates, 278 refinements, 95
overflows and 3 invalid packets, with zero contradictions. The tests include
reversed order, oblique rays, exact distance ties, a possible zero event,
unknown enumeration and malformed packets. Both backends also kept the
correct next event on two privately retained Opus V witness rays out of a
799,032-triangle scene. After a conservative inventory pass reduced the
sets to 92 and 23 candidates, packet-local reduction plus exact comparison
required replaying 23 and 4 candidates respectively, not counting the
independent exhaustive control. A prior source triangle was retained for
exact ownership. The experimental reducer does not yet traverse the
production BVH or resume shading; these counts do not measure throughput
or qualify an Opus frame.

### One planar contact mesh, with explicit uncovered regions

The exact `face_overlay.py` reference intersects two opposing triangle
sets in a common rational chart. It checks exact support, winding and
same-side overlap first. On that support it partitions positive-area
intersections, splits shared edges at every junction, and emits one
canonically ordered set of contact facets plus separate uncovered regions
for both shells. Area must close independently on each side. Equal total
area is not enough to certify equal footprints, and approximate support
alignment is not accepted. The common facets are lifted once; the second
side consumes the opposite winding. This is a planar reference, not a weld
for independently rounded meshes or a replacement for CAD face identity.

Eight unit tests include 125 independently subdivided and 100 partially
overlapping exact oblique footprints, order invariance, opposite
diagonals, and rejection of thin offsets, overlap, holes, and exhausted
budgets. The full boundary Python suite reports 48 passing tests.

A private diagnostic examined the 12 preliminary opposed face pairs on the
retessellated curved glass/carrier cut. All 12 had a positive projected
intersection, and each intersection almost entirely covered the smaller
face, but covered only 0.43% to 98.76% of its larger partner. None of the
12 passed the exact common support test on the independently tessellated
binary64 meshes. Those ratios are projected diagnostics, not distances,
and do not certify a contact. The result rejects welding whole face pairs
under a tolerance. The CAD preparation must instead transfer the shared
trimmed patch explicitly, tessellate it once, and preserve each shell's
remaining exposed area. Quantization and neighboring shell topology must
also be validated before the renderer can consume such a patch.

### Native Boolean fixture: two closed shells after patch transfer

`box_partition_engine --mesh` exports the tessellations of a real
SolidCraft Boolean cut on the planar box fixture. The checked analytic
fixture supplies five authoritative plane supports, not a match inferred
from approximately coincident triangles. Four contacts occupy only part
of the carrier face. The reference `run_native_contact_overlay.py`
transfers the once-generated patch to both shells, retains exposed
remainders, and splits neighboring shell edges at each shared breakpoint.
The Python tool takes the JSON emitted by that command as its argument.

After one shared quantization, both binary32 shells were closed with
consistent edge incidence, the two volumes remained 7 and 2 mm³, and 150
paired triangle keys were identical. The rational renderer reference
classified an interior normal ray at each paired facet identically in
both triangle orders (300 replays) and refused all 150 when their bond
authority was absent. Five control rays confirmed that four remainder
surfaces still reflect from air and an exposed glass surface still exits
into air. This certifies the fixture-level topology and contact selection,
not its shading or the ability to extract and tessellate arbitrary
curved shared CAD surfaces. It does not update the Opus scene.

### Contact provenance from the Boolean result

The native planar fixture now exports the checked Boolean face lineage:
each cut face includes the originating carrier face recorded by the
operation. The overlay requires those identities as well as independent
analytic support and area checks. A missing pair or a swapped carrier
face refuses before that patch can be admitted. This is a separate
condition from intersection and closure, not a way to widen a tolerance.

A read-only trial on a private copied curved glass/carrier cut recovered
native lineage for all 89 result faces: 77 derived from the glass and
12 from distinct carrier faces. The authoritative carrier pairs matched
the 12 independently proposed geometric candidates in this fixture.
This identifies where to extract the shared trims without guessing
which faces pair up; it neither reconciles the independently rounded
samples nor stitches the real curved assembly yet.

The private cut also exposes the exact surface representation for all 12
lineage pairs. Its contact patch has one closed rim, with 32 exact edge
records and degree two at each of its 32 vertices. Each rim edge is used
by one contact face and one non-contact face of the glass result. The
native planar fixture now verifies the same rim condition on its four
edges before overlays. This provides a concrete trim boundary to carry
into the second shell; it is not evidence that the carrier is stitched.

### Expanded retained-scene continuation replay

Four more source tapes were captured from failed native 8K sample paths.
Over the full retained triangle inventory, independent exact traversal
and interval filtering followed by exact refinement agreed on both glass
exits, one opaque reflection, and one close glass entry. The isolated
conservative inventory pass retained 39, 10, 25 and 14 triangles
respectively (including each source event). The opaque hit required
checking the scene beyond the original two owners; restricting the
candidate search to the original pair would have incorrectly reported
no further event. This is diagnostic replay of retained rays, not a
production region render.

The four expanded hybrid receipts agreed across RX 9070 XT and Vulkan
llvmpipe. In guarded live Radeon controls, the portable constructor
supplied the bounded origin for all six retained numerical witnesses
(two previous and four additional). The ordinary native intersection
returned all six exact reference primitive IDs without a diagnostic
flag and with maximum distance discrepancy of one binary32 step. An
additional live control allowed the closest glass entrance to proceed
through normal native BSDF evaluation. It entered the expected medium
with positive weight and its following native query completed without a
diagnostic flag. The sampled opaque bounce in the original far-witness
control terminated with zero weight and no diagnostic, so no additional
opaque continuation is claimed.

All controls were non-exporting and retained their native error checks.
They pass for specific rays with a separately verified anchor, not for
complete tiles, automatic correction or the final image. The three
remaining failed witnesses concern interpenetration or uncertified
shared ownership; they are not addressed by changing the origin alone.

### A shared trim on the cloned curved assembly

SMLib imprinted the curved carrier using the cut glass as a tool. The
carrier remained one valid solid; both the imprinted topology check and
native export passed. The measured carrier volume changed by less than
1e-12 mm³ compared with the unmodified copy. The imprint exposed 12
lineage-bearing internal patch faces and left 486 exposed faces. The
native patch areas on opposite shells agreed within 8e-12 mm².

The new `rim_lineage.py` reference matches the two ordered mesh rims by
the cyclic sequence of originating CAD faces. The lineage must define a
unique rotation; geometry alone cannot break a tie. A separate motion
bound can refuse a proposed match but never authorize one. Here all 32
rim vertices matched uniquely, and the maximum movement in the carrier
copy was 7.37e-12 mm. The carrier reuses the glass patch with opposite
winding, so both packed shells have the same 34 contact triangles and
retain closed, oriented, nondegenerate topology in binary64 and
binary32. The 798 exposed carrier triangles remain present; only the 38
incident on corrected rim vertices change coordinates. The mesh proof
operates on the isolated private cut and does not alter the scene.

The rational reference accepted all 34 isolated contact facets in both
primitive orders, continued each resulting reflected control without
consuming an unrelated surface at zero, and refused all 34 without
authority. Radeon and Vulkan llvmpipe kept both opposing candidates on
all 68 interval-packet probes, without guessing a winner. This does not
exercise native contact shading, general curved CAD extraction or any
full Opus tile. Treat the proof as a way to prepare one real assembly,
not an exemption from whole-scene admission.

### Second real pair: toroid and carrier

A second private cloned assembly, the toroid and its carrier, passed
SolidCraft's checked Boolean cut and produced one carrier-derived face
on a 66-edge closed rim. Imprinting the carrier with the cut glass
produced a matching native patch with no reported topology defects; the
measured patch areas differed by less than 6e-14 mm².

This rim lies on a single source face, so lineage alone cannot choose
one of its 66 cyclic rotations. Instead, the separate
`exact_rim_identity` check requires byte-exact rational coordinate and
lineage equality for every corresponding directed edge. The pair passed
without moving a vertex. Graded negative controls refuse even a small
nonzero displacement, wrong lineage or an incomplete cycle. The
resulting pair had 184 identical binary32 contact triangles and both
shells were closed before and after quantization. All 142 exposed
carrier triangles remained coordinate-identical.

Independent rational replay reported 368 ordered contact and subsequent
crossing checks, and 184 refusals without authority. Radeon and Vulkan
llvmpipe kept both coincident candidates in all 368 GPU packet probes.
Neither real pair changes the authored scene or grants permission to
skip ordinary material, topology and region-level validation.

### Native-predicate admission reference and full-inventory staging

`check_native_contact_pair.rs` links the renderer's native adaptive
contact and winding predicates. It requires two previously oriented
outward closed triangle shells and an exact, matched, opposite-winding
CAD patch. It allows coincidences only at paired facets or at the exact
vertices and edges of that patch. For each exposed connected component,
an unshared point must classify outside the opposite shell. The checker
refuses a translated or misoriented mate, missing facet authority,
an unrelated touch, and even a fully contained component that does not
cross the outer triangles. `run_check_native_contact_pair.py` runs seven
synthetic controls against the compiled reference. This is diagnostic
admission, not a way to turn off general separation checks.

In a private staged copy of the complete Opus V geometry inventory, the
two real certified patches passed 3,880 and 1,096 conservative candidate
pair checks, with 184 and 34 opposite facet pairs respectively and two
exterior components on each check. All 701 occurrences remained; 697
had byte-identical retained geometry, and the original source was not
written. The four replacement shells changed the inventory from
799,032 to 799,618 triangles. Independent checks of their eight nearby
external occurrence pairs found no new contacts; the same unrelated
opaque pair already met in the baseline.

This staged copy is geometry, not a render job. The owning occurrences
and uniform authored material fields can be retained, but per-facet
normal and optical ordinal data must be rebuilt by scene preparation.
The native engine still needs to consume the certified seam during
traversal and BSDF evaluation. No tile or 8K image has been qualified
by this staging.

Both replacement glass shells subsequently passed the existing tiled
native closed-mesh and exact plane-key checks in their retained local
coordinates (an exterior diagnostic camera was used). They rebuilt
5,085 and 139 plane keys from 5,268 and 160 triangles respectively.
The private staging code then rebuilt the 144-byte native geometry
records with those plane keys and preserved the original material
values and deliberately unmapped normals. All 793,032 unaffected
records compared byte-for-byte, and 218 opposite pairs are tracked in
an explicit sidecar. The sidecar refers to staging ordinals, not BVH
slots; the renderer must carry those stable identities through BVH
reordering and positively prove the optical event before shading.

### Stable interface identity through native BVH layout

The opt-in bonded-layout qualification path in the native packer binds
both material occurrences, ordered exact binary32 vertices and glass IOR
to the capture identities. It reapplies the same BVH permutation used
by the renderer, checks reciprocal mates, and returns a sorted sparse
16-byte record per contact facet. The ordinary render route is unchanged
and does not consume this test sidecar. A stale material role, duplicate
mate, invalid permutation or a changed face rejects.

The full staged inventory of 799,618 triangles produced 524,287 native
BVH nodes and 436 reciprocal records in both forward and reversed
capture orders. A Vulkan probe ran 3,054 lookup controls per order on
each of Radeon and llvmpipe: 436 valid ordered records and 2,618 refusals
for wrong medium, wrong mate, missing facing/identity proof, missing
slot, or a mutated reciprocal record. The lookup consumes, rather than
manufactures, a geometric witness. It still needs an exact witness from
live traversal and a separately qualified conductor closure before
native contact shading or tile qualification.

The opt-in bonded packer also writes the reciprocal slot plus one to
the reserved fourth component of the third corner normal. The value is
an exactly representable positive binary32 integer; zero retains its
ordinary unbound meaning. This uses the existing 144-byte stride and
does not change ordinary rendering or the corner-normal vector.
A WGSL probe read the full native geometry buffer, checked both actual
stored IDs, exact opposite vertices, material role and declared medium.
For each capture order, Radeon and software Vulkan agreed on 436
authorized reads and 2,180 refusals. The probe tests the ABI; it does not
synthesize the exact geometric witness that production traversal needs.

### Smooth dielectric-to-conductor reference

The independent `conductor_in_glass.py` closure requires absolute
complex index `n+i*k` per evaluated wavelength. It accounts for Beer
loss on the preceding glass chord and divides the remaining energy
between reflection in the same medium and absorption in the conductor.
It neither transmits a ray through the conductor nor identifies an
unknown alloy. Five tests include 3,072 randomized per-polarization
checks against a separate real Fresnel formula and power conservation.
Two synthetic conductors with equal air F0 give different reflectance
in glass, so matching an air F0 alone cannot qualify this interface.
Roughness, multilayer coatings and the actual Opus material data remain
separate integration gates.

### Earlier opaque ownership in the three remaining tapes

Replaying the complete retained inventory with the two reconstructed
patches uncovered a common earlier defect in the three non-numerical
failure tapes. Each saved air continuation starts on the inside of a
closed opaque carrier, with its outgoing direction pointing farther
into that same carrier. For the two repaired assemblies, that stale ray
then sees the now-proven pair from the metal side, not a glass-side
incidence. The third pair still has no applicable contact certificate.
The repaired topology therefore does not legitimize these tapes or
qualify their regions. Restart from before the earlier wrong-facing
opaque bounce rather than adding an opaque-to-glass transmission.

The opt-in bonded packer distinguishes exposed facets of an externally
certified closed carrier with a negative sentinel in the reserved slot
lane, outside its positive mate encoding. A guarded shader path can
refuse a non-front or unresolved impact before an ordinary two-sided
opaque bounce. The corresponding orientation probe passed 6,000
binary32 test cases on each of Radeon and Vulkan llvmpipe with no false
front admissions against the exact dyadic result; 208 exact but
insufficiently separated fronts were conservatively refused. The
ordinary shader has this guard disabled. It is not a change to open or
two-sided materials, a runtime exact retry scheme or a tile pass.

The separate `precision_replay_gate.py` reference stamps the immutable
captured ray, associated sample and scene revision; it authorizes a
bonded lookup witness only after an exact matching prior and certified
opposing facets. Native misses inside glass, unrelated equal-depth
candidates, stale or widened receipts and wrong ownership refuse. The
focused oracle is not a whole-inventory production BVH.

### Rewind to the first missed opaque entry

The three remaining failures now have full native bounce tapes from
their original 8K sample positions, not just captures after the path
was already invalid. All three rays were outside their opaque carrier
at the first bad decision. In two cases the ordinary f32 test skipped
a strictly positive front hit near a triangulation edge and instead
selected a farther back face. The third skipped a distinct front hit
at approximately 0.00000204 mm in the retained coordinates, below
the private fixture's fixed 0.00001 mm ray cutoff. This is a retained
geometric distance, not a measured physical gap. The next old bounce
in all three started inside opaque material while its state still
described air.

The exact `closed_carrier_path.py` reference now validates a continuous
outward opaque path, reports the earliest bad bounce and preserves
the last exact recoverable incoming ray. A refusal does not correct a
ray in place or flip the sign of a carrier normal. The numerical
distinction between correctly ordered neighboring triangles and
ownership of a true zero event remains essential. For background on
the shared-edge issue, see Woop, Benthin and Wald's
[Watertight Ray/Triangle Intersection](https://jcgt.org/published/0002/01/05/).

On Andrómeda, three additional one-ray live controls now use the same
native BVH and previous ray tape at the first incorrect opaque decision.
They used a qualified focus on the observed carrier and input ray words,
rather than forcing the expected triangle. Compensated intersection
recovered the three correct closest front primitive IDs within one
binary32 distance step of the independent reference, with no error
flag. A second run let each selected hit enter the unmodified native
opaque shading, preserving its RNG input. All three continuations
had positive finite weight, pointed outward and kept the air medium.
The renders intentionally refused export. This does not yet supply
an automatic fallback for arbitrary rays or a pass on the nine tiles.

### Conductor transport on both Vulkan backends

An isolated WGSL conductor probe exercised 4,116 valid and 30 refused
inputs on each of RX 9070 XT and software Vulkan. Radeon maximum power
error against the independent CPU reference was 5.28e-6 and the maximum
energy closure residual 2.30e-7. The probe calculates transmitted heat
from the actual interface admittance and does not continue a ray into
that material. It still requires real optical data and validated
production coupling to finite-light and rough-surface transport.

### First whole-tile diagnostic and sealed scene binding

A new private Radeon run lifts the fixed-ray focus for three previously
failing 8K regions. Each ran all 64 samples over the full tile. One had
valid native raw-film readback and no optical diagnostic; two retained
new first failures, one optical ownership and one medium transition.
The experiment uses the finite-light compatibility geometry, stops
without export, and does not issue the approved region receipt. It is
evidence that the carrier recovery can extend beyond a hand-picked ray,
not a cleared nine-region or full-frame gate.

The repaired scene bundle is also independently bound to the exact
original sorted geometry and to the captured camera bytes; only the
tile origin/dimensions are normalized. `verify_bonded_bvh.rs` checks
the actual staged native buffer structure: every geometry slot is
covered exactly once, every leaf and parent encloses its children,
and every packed mate belongs to one reciprocal record. The original
and reversed staged layouts both traversed 524,287 nodes, including
262,144 leaves, with 436 reciprocal entries. Three synthetic tests
also exercise stale bindings and missing primitives. These checks do
not assert optical energy or supply a shading model.

The new exact boundary dispatch reference refuses false misses,
expired capture/sample authority and unowned ties. It retries only
when required, without epsilon offsets or manufacturing a zero hit.
The optical references cover two separate building blocks, finite
rectangular light through a planar absorbing slab and GGX rough
dielectric-to-conductor reflection, including energy agreement under
independent integration. Neither currently qualifies curved caustics.

### Sealed repaired geometry consumed by the native runner

The three diagnostic tile launches were repeated against the actual
staged replacement geometry and rebuilt BVH, not just against a separate
static packet. Before upload, the driver compared the original packed
geometry byte for byte and verified the complete camera contract,
masking only the native tile origin and clipped dimensions. A single-bit
change outside that camera allowlist refused in an independent check.
Each load preserved 701 occurrences and installed 799,618 triangles,
524,287 nodes and the 218 prevalidated reciprocal facet pairs.

In all three sealed launches the first observed refusal was the
deliberate marker at a paired face whose optical scattering is not yet
qualified. The run did not fall back to an air-F0 conductor or
misrepresent that as a finished tile. This confirms that native
traversal can reach the staged repaired interfaces. It does not show
that they can yet scatter correctly, that later diagnostics are absent,
or that any tile has passed the full region receipt gate.

### Native per-pixel sample counts on a diagnostic tile

A private experimental build reserves a third film plane for sample
observations, independent of RGBA and presentation guides. The
`tile_sample_audit` shader records the actual accumulation invocation
count, sticky path flags, and nonfinite/coverage/ordinal validation.
The Rust decoder refuses incomplete, malformed or undocumented data.
No counters are copied from requested settings.

The previously clean Radeon diagnostic region produced 32,768
pixel records, each with 64 completed native observations (2,097,152
total), zero path/optical flags, and zero invalid radiance, alpha or
ordinal values. The native raw film independently passed readback.
This is meaningful per-region evidence, but remains an unexported
compatibility probe, not part of a qualified whole-frame build. It
does not by itself prove every internal shader address was checked,
provide the official nine-region manifest, or permit the denoiser.

A second region served as a real native negative control. The same
per-pixel lane still observed all 64 passes on all 32,768 pixels but
reported one optical-failure pixel. The ordinary film readback refused
the tile independently. A passing count therefore cannot conceal a
failed optical event.

### First-diagnostic replay and admission evidence

A third native 8K-lattice diagnostic tile completed all 2,097,152
sample observations. Four pixels failed in the glass ownership branch:
a second read-only shader witness showed all four rays would exit the
same glass while carrying the air medium, across three distinct triangle
slots. This identifies the violated invariant, not the earlier missed
or misowned event. No numerical, coverage or sample flags were present. The fourth audit lane retained four distinct first
failing sample ordinals; re-running with this lane preserved every one
of the existing three statistics for all 32,768 pixels. The raw tile
was independently refused. An ordinal is a reproducible sample index,
not a bounce count or a completed region.

The host bridge qualifies captured counters only when film, sample audit
and independently observed bounds share the matching submission, tile,
scene/camera and device identities. An absent bounds observation blocks
qualification, even when the per-pixel counts have no flags. Six Rust
tests and a tiny software Vulkan audit probe cover separate clean and
negative cases; the bridge is not yet attached to the full renderer.

The positive-front runtime fixture uses the real enclosed-triangle WGSL
on software Vulkan with exact host fallback and generated closed carriers.
Across 256 rays it checked 6,144 leaf rows and found no contradiction
with the independent oracle. It preserved 48 very short positive front
hits, routed 60 planar shared-edge events through exact refinement and
refused four noncoplanar corners. This does not yet qualify the in-renderer
BVH hot path.

A separate typed admission fixture for smooth bonded glass/metal requires
explicit absolute n/k in the glass wavelength band; neither air F0 nor
an already attenuated path is admitted. On software Vulkan four admitted
synthetic chords agreed with an independent analytic one-Beer-factor
calculation to 7.59e-8 absolute error. It establishes neither source-alloy
constants nor rough bonded shading in Opus V.

### Rewind of the four same-glass ownership faults

The read-only native tape recorded all four histories without changing any
sample or fault field relative to the controls. All four started with an
actual glass entry and then an actual exit. The whole retained inventory
was independently queried with outward-conservative AABBs and exact rational
triangle tests, and closed-shell winding classified the later origins.
Three post-exit origins were already inside the glass while the direction
pointed outward. In the fourth, the glass exit initially remained outside,
but the next, opaque reflection's displaced origin went into the glass.
For all four paths the exact opaque hit point was outside the glass, while
its displaced reflected origin was inside. The final ownership refusal
was therefore correct; changing its acceptance rule would hide the defect.
Conservative unbiased transport and independently guarded shadow origins
must be qualified before trying another complete Opus V 8K frame.

### Native unbiased-anchor replay

Eight authentic next-event inputs were selected by their archived sample,
prior slot, medium and exact retained incoming coordinates and direction.
For each, an independent exact CPU reconstruction found the earlier point
on the source triangle, verified its single consumed zero-distance face
against the whole retained scene, and found the first positive event from
that point. The two-word encoding of the anchor differs from the exact
point by at most 3.98e-13 mm per coordinate in this set.

A read-only query on RX 9070 XT supplied those anchors to the existing
native traversal and selected all eight exact expected triangles: four
opaque front faces after the glass and four lawful glass entry faces
after the opaque reflection. Positive distances matched within one F32
ULP, with no error flags in the side queries. The unchanged regular ray
paths, ownership audit and four original failures were byte-identical to
the archived control. An origin-high-only control selected the same eight
triangles on these witnesses. This proves root-cause direction on these
inputs, not that the live renderer can construct or transport these
anchors for every ray, or that any production 8K region is qualified.

In a separate guarded Radeon run, the four exact reconstructed re-entry
anchors were allowed to continue through the ordinary native shading path,
not just the side query. The test only substituted the origin for the four
captured sample/previous-face/direction packets. All four expected entry
faces were selected. The full 32,768-pixel diagnostic tile accumulated
2,097,152 observations (64 per pixel), all four prior optical failures
cleared, and the other 32,764 sample audit records were byte-identical to
the unmodified control. The native raw film independently passed readback;
no image was exported. The earlier path through the opaque carrier was not
regenerated. This is a replay of externally reconstructed anchors for four
known rays, not a general in-renderer origin fix or a production-qualified
region.

### Computing the continuation anchor on the GPU

The diagnostic shader in `tools/penumbra/boundary-reference/transport_anchor_probe.wgsl`
reconstructs the incident point from the selected triangle, compensated
local ray and two-word travel quotient. A Radeon side pass reconstructed
all eight authentic anchors (four glass exits and four opaque reflections)
from live incident data without supplying the CPU coordinates to the shader.
The largest per-coordinate difference from the reference CPU two-word
point was 5.69e-14 mm. Original tape and audit were unchanged in this pass.

A separate guarded replay carried four of those GPU-computed anchors into
the ordinary next intersection and shading pass. All four expected entry
faces were selected, and all four prior optical failures cleared. The raw
film independently passed all 32,768 pixels at 64 observed samples each;
the other 32,764 audit records were unchanged. This used the authentic
capture to select already verified source faces but did **not** inject CPU
anchor positions or a target face. It remains a non-exporting compatibility
diagnostic: the general renderer still needs source/candidate certification,
condition/error bounds, and separate shadow state for all paths. This test
does not certify the full image, original Opus compatibility or denoising.

### Generalization within one audited opaque carrier

The next private Radeon experiment no longer selected individual archived
rays. It reconstructed eligible outgoing anchors throughout one 64-sample
region, scoped only to a declared closed contact carrier, with separate
transport-carry and shadow-origin storage. It constructed 45,103 anchors
across 9,499 pixels; 16,227 eligible continuations also had a scheduled
shadow query. The 2,097,152 per-pixel accumulation observations were
complete and the four original glass faults disappeared. The remaining
32,764 audit records were unchanged and the native raw film independently
passed readback. This is not a production or full-region qualification.

Adding the stricter retained-coordinate front-triangle interval accepted
44,984 continuations but refused 54 others and blocked the same tile from
publication. One original fault pixel now failed closed at the interval
rather than silently continuing wrong ownership. The smaller total number
of attempted continuations in the strict variant is expected: rejected
paths do not run later bounces. The isolated candidate packet control on
software Vulkan still matched the exact oracle for 1,248 packets. The
interval certifies a supplied local triangle, not the global first
boundary. A deferred candidate must receive an exact, scene-wide fallback
rather than have its interval widened to make a tile pass.

A different previously clean Radeon tile exercised 26 automatic carrier
anchors (14 with scheduled shadow queries). All 32,768 sample audit
records remained byte-identical to the clean control, with the same 64
observations per pixel and a valid internal raw film readback. This is
an additional control, not a byte-equivalence claim for the radiance.

Instrumenting the interval deferral branches reproduced the same 54
refusals: 53 inputs could not establish strictly interior barycentrics;
one could not establish a strictly positive travel lower bound. None of
these deferrals is evidence of a wrong normal, corrupt color, non-finite
film, or excessive recorded travel. The next comparison needs the actual
incident packets and whole retained inventory, with an exact source-group
check for edge and zero-travel cases.

### Exact replay of the strictly deferred carrier packets

The native capture reproduced the same 54 interval deferrals and preserved the
sample audit byte-for-byte. The exact CPU replay conservatively enumerated
the complete retained scene for every incident ray, including the previous
primitive at every **positive** distance. Thirty-five selected fronts were
indeed the uniquely nearest exact hit. The remaining nineteen were different:
an earlier back-facing hit belongs to the previous primitive at a strictly
positive distance (15 glass, four opaque). The upper travel bound cannot turn
such a hit into an owned zero; refusing it is correct until the original
source anchor is reconstructed on the correct side. If the previous
primitive is suppressed merely by slot, all 54 look valid, a demonstrated
false acceptance. The one positive-travel deferral is in the latter group.

The exact replay/reference dispatcher now treats the finite upper endpoint
as exclusive, matching the native `t < end` rule. A zero event is not hidden
by the upper-bound change. Tests distinguish a boundary exactly at the
endpoint from a closer event on either side of the finite gate.

In a controlled native replay, only the 35 CPU-certified incidents were
allowed to continue after matching the authentic pixel, sample, previous and
selected identities, incident high/low coordinates, and direction. The GPU
still computed the outgoing anchors and shaded them normally. Exactly those
35 refusal pixels cleared, the other 32,733 pixel audit records were byte-
identical, and the same nineteen uncertified paths still refused. This is a
capture-guarded validation of the decision, not a shipping per-ray fallback;
no image was exported. Next reconstruct the previous hit for those nineteen
paths and qualify the complete chain without captured sample exceptions.

### Rewinding the nineteen previous-face cases

The complete native history capture preserved the prior refusal census and
recorded the actual bounces of all 19 paths. A single-predecessor rebuild
certified the source and next selected face in 17 paths. The two remaining
opaque paths already carried an earlier positive return to a previous
back-facing face, so inspecting only their last hop would be unsafe.

A chained exact replay then started from each recorded primary ray,
classified the nearest event against the complete retained scene, consumed
only its proved zero-distance source on continuation, and retained the exact
anchor for the recorded outgoing direction. All 19 histories then matched
all 92 selected faces, with consistent medium changes and branch sides.
This checks the recorded directions; it does not recompute the BSDF,
certify native BVH completeness, or constitute a qualified region.

A separate automatic Radeon glass-exit experiment exercised 588,189
continuations on one audited shell. It changed eight of the original 15
matched glass prior-face cases into valid exact first opaque faces. In the
seven matched remainders it reduced the positive prior-face distances, but
did not certify them as exact zero. The stricter local pipeline still
refused 55 records (up from 54), including a newly exposed different case.
It must not be promoted or used to export a frame. The next step is a
production-grade carried source certificate and conservative candidate
refinement, not just a more accurate position or a looser comparison.

### Source ownership inside the native traversal

A private Radeon side query checked all 92 events from the 19 independently
replayed histories against the same uploaded triangle inventory. It bound
the host-proven source receipt to the native scene epoch, previous facet,
owner, medium and direction side. In this variant it disabled the broader
same-plane suppression for the query; only the declared source facet was
excluded. All 92 first faces matched the independent exact reference
(69 F32 ULP worst distance discrepancy, 0.000278 mm maximum absolute error).
For the 73 successors each stale epoch, wrong facet, wrong medium and
opposite direction-side control refused: 292 native negative checks.
Original tape, per-pixel audit and raw geometry were unchanged; the
ordinary strict run still failed closed. This establishes that verified
source ownership can narrow the exclusion on these captures. It does not
make a reported GPU hit authoritative, prove interval completeness or
qualify the whole production region.

In a second guarded native diagnostic, the verified captured receipts were
allowed to continue into ordinary shading. The nineteen history paths were
matched by actual scene, previous facet, medium and incident direction;
eighteen completed without their original refusal and the remaining path
did not match the recorded anchor/direction at its unresolved event. The
separate 35 exactly certified front decisions were then combined with the
history replay in one build. The same 64-sample diagnostic tile went from
54 refusals to **one** without introducing a new failure. All unaffected
pixel audit records remained identical. The last event stays refused rather
than using a receipt for a different ray. This is a captured proof with
host-supplied reference anchors, not permission to move on to a production
8K render or an image export.

### Re-issuing the source receipt for the changed ray

The final refused path was not exempted from the source check. Its newly
observed directions were replayed against the complete retained inventory:
all nine exact events and their medium/side transitions agreed. Relative to
the previous receipt, the direction first changed at the fifth recorded
event. The last receipt was rebuilt from the new physical history and the
next native run matched it without changing the prior controls. At 64
samples per pixel the scoped Radeon diagnostic had zero flags across
32,768 pixels and 2,097,152 accumulation observations. All audit records
outside the original 54 remained identical. The raw film was accepted by
the diagnostic readback and intentionally not exported.

This closes the captured region as a reproducible diagnostic. Its source
receipts and reference anchor points were supplied by the independent
replay. A production run must generate appropriate receipts for new paths
and qualify all regions in a common build, with complete ownership and
bounds coverage. This result is neither a complete frame nor proof of
automatic receipt regeneration in production.

A separate executable WGSL fallback fixture now checks a retained exact
positive-hit ratio against a **half-open** upper limit using integer dyadic
arithmetic, without a rounded distance or a larger epsilon. Radeon matched
the rational oracle on 637 cases, including exact endpoint, neighboring
positive distances down to 2^-72 mm, both facings, exact zero, and an edge.
A zero or ambiguous candidate still requires source ownership; the check
is per primitive, not a proof of candidate enumeration or production cost.

Separate Radeon integer comparisons used the two retained triangles from
each of the 54 live incidents, in both input orders. All 108 decisions
agreed with the rational first event between those two candidates: 70
selected the incoming front and 38 selected the earlier prior facet.
This does not certify whole-BVH candidate enumeration. The new half-open
window probe did not finish in the 95-second software Vulkan harness; no
software parity or production cost claim is made for that path.

### Complete BVH enumeration for a CPU fallback

The read-only capture stopped before native passes and retained the actual
ordered GPU buffers. A new conservative CPU verifier checked 799,032 packed
triangles and 524,287 nodes: contiguous complete leaf coverage, exactly one
parent for each non-root node, outward enclosure of every leaf vertex and
child, and a digest over both immutable buffers. Its exact slab traversal
uses a half-open far endpoint, keeps touching/zero candidates for source
ownership, and refuses over-budget work rather than returning a prefix.

Against an independent scan of the same entire retained geometry it
matched the complete exact intersection set on 186 independent queries:
54 captured deferrals, 92 chained native rays, 32 perturbed directions not
in the receipt archive and eight exact finite endpoints. The largest
candidate packet held 1,452 triangles, but this count is not a timing
or memory benchmark. In the 54 and 32 exterior groups the exact resolver
independently agreed with the scan on 35/54 and 20/32 first opaque hits,
respectively. The remaining 19 and 12 queries refused on exact ownership
or orientation, rather than committing a later putative front. The API
takes a ray and certified buffers, not a nominated triangle.

This is a callable offline CPU fallback reference, not the native BVH
shader or a shipping scheduler connection. A real submission must export
its immutable BVH and geometry identity, enqueue the deferred ray, and
validate the corresponding output receipt before continuing. Bonded
co-hits still require separate optical authority.

### Bounded deferred-ray queue and readback boundary

The host reference now leases an immutable BVH and camera for each native
job/tile epoch. It binds each exterior request to the sampled pixel, sample
and bounce, and keeps the original scene lease until an in-flight worker
has actually returned. A late or forged claim, duplicate address, foreign
geometry/medium or changed camera cannot publish to a different tile.
Capacity and completed-address history are bounded; exact traversal
budget exhaustion requests a retry, never a miss.

The readback decoder has a fixed 168-byte little-endian exterior-ray
record and validates both the geometry and camera digests, the complete
job scope, finite origin high/low and direction words, and the optional
exclusive endpoint. It refuses untyped medium or source authority. The
decoder and submit gate both check the lease, including a rotation between
those operations. It does not yet authenticate that a physical GPU queue
compaction and its readback belong to that same submission.

This path processed 54 actual retained deferrals and 32 newly perturbed
directions through the wire format and exact BVH resolver, issuing outcomes
in reverse of request order. All 86 returned to their original request:
55 qualified hits and 31 correct refusals. An old captured worker released
its lease without publishing after a simulated camera/tile rollover. The
wire bytes in this test were assembled from captured F32 lanes on the host;
the production WGSL producer and continuation resubmission are not wired.
The 155 boundary tests include cancellation, in-flight worker release,
duplicate delivery, out-of-budget retry and expiry.

### GPU producer and guarded result return

An isolated WGSL producer now emits the same 168-byte exterior ray record
directly into a capacity-bounded buffer. The host checks a complete batch
and atomically admits all or none under the immutable tile lease. A partial
or stale batch, a malformed record, and a duplicate address cannot leave
a prefix ready to shade. Software Vulkan and RX 9070 XT both exercised
normal records, 16 requests against a five-slot capacity, malformed values,
and changed/duplicate job ownership.

The isolated GPU return gate compares the full pending key before
claiming a ready slot: job/tile scope, scene and camera digests, sampled
address, request nonce and retry attempt. A valid exact hit may claim the
waiting cell once; mismatched, duplicate, non-hit and malformed responses
do not modify the pending ray. Positive and negative cases passed on Radeon
and software Vulkan. Production still has to attach these stages to a
single trusted wavefront submission, implement medium/source authority
for non-exterior rays, and continue the real intersection/shading
scheduler. Marking a microprobe slot ready is not native image shading or
a qualified Opus tile.

A separate end-to-end **microprobe** used the actual retained Opus V
geometry: 54 captured deferred rays and 32 newly perturbed directions.
Radeon wrote all 86 exterior wire records. The CPU resolved them against
the certified BVH and returned decisions in reverse order. Radeon marked
exactly the 55 valid hits ready in their original slots and left all 31
refused rays unarmed. This is a true shader/host/shader handoff, but it
stops before regular wavefront shading, film accumulation and export.

### Real shading after a CPU-certified exterior hit

`probe_deferred_wavefront.rs` assembles Penumbra's real primary, intersection,
shade, shadow, and accumulation entry points with an isolated pause fixture.
The host leaves the path and its RNG in the original GPU buffer, fences and
reads the parked exterior primary, and sends that ray (not a candidate face)
to the independent exact BVH in `run_deferred_wavefront.py`. A separate compute
dispatch installs the approved hit using the same `install_intersection` helper
as ordinary traversal. Shade is not dispatched until the same slot is ready.
The matte control enters the actual ping-pong queue and completes a second
bounce. Refusals leave both the parked path and film untouched.

Dedicated tests on RX 9070 XT and forced llvmpipe:

- Ordinary and paused/resumed emissive and matte controls produce bitwise
  equal path buffers and linear RGBA, including the two-bounce matte case.
- Five replies (stale epoch, wrong sample, invalid primitive, NaN distance,
  and wrong path slot) cannot release the parked ray.
- An exact opaque hit at 2^-20 mm, which ordinary traversal discards at its
  intersection epsilon, reaches the real shader and film when the fixture
  pauses that slot. The unselected neighboring path is byte-identical.
  This is a scale control, not a proposal to lower the production epsilon.

The fixture selects one ray deliberately, uses one opaque triangle, and does
not certify emitter, secondary-source ownership, or inside-glass events.
It does not activate the general producer or CPU dispatcher in the app.
The next integration gate is an actual interval-triggered pause in
`Run`, with scene/camera leases, a bounded batch, and replay for certified
secondary transmission. Neither this control nor the earlier Opus slot
round trip proves an 8K region or exports an image.

Reproduce from the source tree by linking the standalone Rust probe with
the workspace's built `wgpu` and `pollster` libraries (edition 2024), then
pass the executable to `run_deferred_wavefront.py` (Python with NumPy).
Set `PEN_TEST_REQUIRE_SOFTWARE=1` and select the llvmpipe Vulkan ICD for
the software check; the hardware check explicitly requires RX 9070 XT.

### Automatically deferred closed-mesh exits

The next qualification uses the actual WGSL primary, intersection, shade,
shadow, and accumulation stages, with a test-only hook after traversal.
Two paths enter an oriented closed glass mesh through the regular shader.
A bounded interval tests each *nominal* interior exit; it parks a path when
its travel cannot be proved rather than inferring a miss. This is not a
complete native candidate classifier: it does not prove that the fast
nominal path wins over all possible alternatives in a production scene.

For a parked path, the host replays the camera-to-source prefix over the
same immutable, completely certified packed BVH and uses the observed
post-shade direction. The exact ray must leave the occupied medium through
a unique oriented boundary. A GPU reply is bound to the paused slot's
epoch, global pixel, sample, previous face, and medium. A bad reply or
capacity overflow releases no path. Real shading runs only after the
whole batch has been accepted.

On RX 9070 XT and forced llvmpipe the thick glass control did not defer.
The two exits through the 2^-22 mm closed mesh deferred without a selected
pixel list and produced the same linear RGB/alpha bitwise as the thick
control at matched Beer optical depth. Reversing the packed triangles
preserved the result. A stale reply in the second slot, a wrong source
face, crossed replies, and a one-slot capacity limit could not commit
a partial pass. This uses synthetic axis-aligned geometry and a strict
scalar hit lane; it is not a statement about normal material thickness,
mixed contacts or arbitrary refraction.

On the retained real Opus V history set, packed-BVH replay re-attested all
92 direction-driven first events across 19 paths: 22 entries, 21 exits and
49 opaque events. The next reported event in the 19 targeted chains is
opaque. All 21 glass exits require a corrected source origin; maximum
native anchor error was 0.000303865136 mm. The exact origins can be enclosed
by split binary32 high/low words plus a residual no larger than
4.431300e-13 mm in this set. This is CPU evidence; none of those 21 exits
was sent down the scalar test lane as if its origin were exactly owned.
The absence of exact anchor transport and mixed contact shading in the
production dispatcher still blocks a full Opus V render.

### Compensated continuation through actual smooth glass shade

The bounded probe can now upload the CPU-proved source and exit as
high/low pairs with a canonical outward remainder, plus split physical
travel. The GPU checks the offered endpoint against the ray and both
loaded planes. A bad second-slot distance, an off-plane endpoint or an
inflated enclosure cannot shade the first slot. The frame-level overflow
rule is unchanged. For accepted exits, Beer uses the high and signed low
travel terms, and the next origin is the certified exit rather than a
newly rounded reconstruction. A per-path experimental sidecar retains the
outward residual across clearing the completed bounce's reply. Oblique
non-dyadic controls preserve all three components into the next bounce;
both Radeon and software Vulkan results were checked.

The 21 captured real Opus V glass exits were each proved by exact CPU
replay over the complete retained BVH and then fed to native Radeon
shade using their actual incident directions and packed source/exit
facets. The compact shade replay preserved every high word, low word and
outward residual; it took 11 transmission and 10 reflection branches
with its diagnostic RNG. Maximum per-channel weight discrepancy from an
independent Beer and scalar transmission control was 2.16e-7. The
diagnostic does not claim that those are the original stochastic branch
choices, or that its compact GPU upload traverses Opus interference.
Further work must bind an immutable source history and full conservative
candidate enumeration to the production GPU dispatch and preserve the
enclosure for all subsequent scattering and contact cases.

### Complete small-inventory guard before smooth exit

`run_glass_inventory.py` drives the native wavefront fixture through the
actual primary and intersection stages with an optional 16-triangle ceiling.
Unlike the nominal-exit control, the guard considers every packed triangle
before accepting an apparently ordinary inside-glass hit. Outward padded
swept bounds and an interval triangle test may exclude a strictly later
facet; equality or numerical uncertainty cannot exclude it. The recorded
source index alone grants no permission to consume a zero-length event.
Capacity overflow stops the batch without partial shade or film.

An opaque triangle 2^-22 mm after the entry plane is the first event along
both tested rays. In both packed orders the old nominal control selects the
back face of the glass, a quarter millimeter away, while the inventory
guard pauses both paths. Exact CPU replay over the independently certified
fixture BVH refuses to authorize that exit. Rejection also holds for a
coincident opaque/back-face pair; a later blocker is excluded from that
exit's candidate range. With no competing surface, the certified source
fallback reaches actual smooth shade and matches the nominal control's
linear RGBA bitwise. Reducing the ceiling to twelve for a thirteen-triangle
upload leaves film untouched. The controls ran on RX 9070 XT and forced
llvmpipe Vulkan; the existing thin-glass and invalid-reply controls passed
again on both.

This is a full inventory only for the bounded synthetic scene. It is not
a production traversal, does not shade opaque-in-glass blockers, and does
not certify Opus or enable a runtime mode. Replace the linear guard with
a conservative BVH traversal for an actual submission lease before testing
large scenes. Keep source uncertainty and the first boundary decision
separate; falling back on a later glass exit is not safe.

### Bounded traversal of the certified packed tree

The same fixture can now walk the packed BVH instead of scanning the
triangle array. The host checks complete disjoint leaf ranges, child
ownership and bounds against the same immutable bytes uploaded for
native intersection. A swept interval of the split origin and transport
direction is computed once per ray and shared by the tree and linear
controls. Bounds reject only strictly separate nodes; leaf tests still
keep tied and uncertain surfaces. Exceeding the node visit or stack
budget aborts the pass without committing any shade.

The replay interleaves a 13-facet glass/opaque arrangement with
192 spatially separated distractor facets. A 32-visit budget is less
than the total node count and still recovers the first-boundary decision
for both packed orders; a one-visit budget does not commit film. The
test also rejects a modified leaf that omits an uploaded vertex before
GPU dispatch. No-rival fallback reaches native smooth shade with
bitwise agreement against the original linear RGBA control. These
checks cover straight and oblique rays on RX 9070 XT and forced llvmpipe.

This is still a two-ray, bounded qualification fixture, not a production
submission lease or a measured speedup. It deliberately pauses for an
unproved source and leaves opaque-in-glass shading unimplemented. Next:
bind the traversal and source evidence to the production submission,
then trace retained Opus regions before enabling image export.

The bounded qualification now emits separate flags for invalid layout,
node-visit exhaustion and live stack exhaustion. A complete certified
tree with a deliberately deep near spine exhausted the 16-entry
diagnostic stack even though its 512-node visit allowance was sufficient.
A distinct control exhausted only the node budget. RX 9070 XT and forced
llvmpipe both isolated the corresponding flag and left every film byte
untouched. No capacity problem may fall back on the nominal glass exit.
This still does not activate the experimental dispatcher in production.

## A general contact pipeline

See the [contact literature and qualification plan](CONTACT_RESEARCH.md)
for original papers, proposed experiments, and the scientific scope of
the compatibility fallback.

The first production refactor distinguishes five kinds of geometric
evidence in retained separation: certified exterior-only separation,
exact surface conflict, insufficiently proven clearance, a certified
interior component, and unresolved membership. The same guard still
admits only exterior-only separation (or the previously separately
certified, explicitly scoped witness). Cancellation and budget exhaustion
remain errors, not a kind of geometry. A separate packed shared-support
witness remains only evidence, never authority to infer a bond in the
saved model or opt into a contact shader.

The target pipeline has three owners:

1. **Geometry evidence.** Enumerate candidate occurrence pairs from a
   bounded broad phase. Prove an open gap, opposed shared patch,
   transverse crossing, nesting, or unresolved event. Use stable CAD
   and packed facet provenance, check both sides after packing, and
   distinguish exact contacts from surfaces whose positive gap simply
   rounds away. An overlapping bounding box is only a candidate.
2. **Interface ownership.** Freeze the proven patch or event with a
   geometry/placement identity, side and occurrence identifiers,
   reciprocal primitive mapping where appropriate, and scope. Trace a
   bonded interface once, preserve the current medium at an opaque
   support reflection, and use entry/exit for a separated closed shell.
   Multiple dielectric volumes require declared topology/ownership;
   arbitrary penetration is not an implicit material-priority rule.
   Ambiguous edges, coincident unrelated faces, stale captures and
   out-of-budget proofs must refuse rather than perturb geometry.
3. **Transport law.** Independently resolve bulk IOR and extinction,
   conductor optical constants, coatings or roughness as supported by
   that interface. A geometric certificate cannot manufacture a BRDF
   or turn on unsupported transport. Once the law is qualified, use
   the same event for camera visibility, indirect transport and
   finite-light visibility rather than three pair-specific branches.

The next qualifying test should put the real toroid/support crossing
and the real bonded support in **one frozen scene** with a separated
gap control. Check nearest event, front/back and zero-travel
consumption, invariance to body/BVH packing order and alternate
placements, and preserve the original finite lights and finishes.
Only then lift the corresponding refusals in normal Tiled Final.

### Exact-first policy and quiet fallback

| Relation | Preferred treatment |
| --- | --- |
| Positive gap, including near-coincident finite gaps | Keep the air segment; reconstruct with compensated coordinates or use exact predicates in a bounded retry. |
| Opposed and authored bonded faces | One reciprocal interface event, no artificial air gap and no double Fresnel. Check the patch and its boundary separately. |
| Transverse dielectric/opaque crossing | Prove nearest valid opaque event inside the dielectric, keep the incident medium on reflection, and use that interface's qualified conductor/opaque closure. |
| Intentional nested dielectric volumes | Prove surface ownership and ordered entry/exit. Use the actual medium pair at the transition. |
| Point or edge touch | Never infer a common face. Resolve a unique event from the previous ray/side, or leave it unresolved. |
| Multi-body junctions, conflicting dielectric overlaps, ambiguous placement | Retry with stronger predicates; require authoritative topology or an explicit material ownership rule if more than one physically meaningful interpretation remains. |

Prefer automatic equivalent retries first: more stable coordinate
frames, a bounded adaptive/exact predicate fallback, and fresh
interface evidence. Equivalent substitutions do not need a toast,
dialog, or output warning. Never use a wider global epsilon, fill a
tiny gap or mask a bad value as a supposed exact solution.

If those routes are exhausted, a future compatibility profile may
select a bounded **local** approximation while retaining original
bodies, lights and materials elsewhere in the image. A first candidate
is ordinary local visibility with no refracted caustic term for the
unresolved event, *only* when its surface ownership and basic
visibility are independently known. It does not repair ambiguous
ownership. If even that cannot be established, the compatibility
job must fail rather than assume an arbitrary material or erase a body.
No automatic approximation is implemented by this refactor.

Do not interrupt the user just because compatible work took a different
route. Record approximation class, affected contacts/regions and count
in the render report and export provenance for later inspection. A
strict fidelity job continues to refuse any unresolved event that
would need approximation. A compatibility image can be useful and
exportable, but it does not qualify as the exact Opus master.

Verification of this refactor: 20 focused Rust shell, membership and
separation tests passed, including pair reversal, true intersection,
insufficient clearance, nested geometry, cancellation and query
exhaustion. The retained toroid/support native Radeon witness still
lights all 6,336 probe pixels and reproduces the previous linear EXR
byte-for-byte in both body orders. This is not a new whole-scene
admission result.
