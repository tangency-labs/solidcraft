# Retained toroid/cradle: native trace-only receipt

This report contains aggregate evidence only; it does not include CAD or retained-ray payloads. This experiment neither enables the crossing nor runs shade, film, denoising, or a full image. Its diagnostic dispatch uses production `pack`, packed Wavefront BVH, and `trace`, with explicit source-occurrence bindings already checked against separate scene manifests. Shader diagnostic emits nearest occurrence/facing/position; it does not authorize hits for optical shading. Inputs are exact retained Float32 meshes, not reconstructed primitives.

- Primary straight cohort: 2,028 lattice launches, 12 axis/sloped families. Excluded 10 unresolved represented-ray cases and 64 definite empty cases. The native diagnostic currently returns an error on misses, so the 64 are **not** submitted or validated on GPU. 1,954 first hits and 326 inward second queries, combined 2,280. Native hit owner and front/back orientation agree exactly with rational reference on both input orders on RX 9070 XT and software Vulkan. Worst hit-position errors: 0.000012753 and 0.000012384 mm respectively. 75 glass-first/opaque-inside geometric segment length pairs; max discrepancy 0.000012245 mm on either backend.
- Refracted second leg: 322 CPU Snell continuations from actual exact first glass triangle face normals, explicit monochromatic test IOR 1.52. 0.0005 mm inward offset along transmitted direction; origins/directions uploaded to Float32. Independently validate represented origin glass occupancy 1 and opaque occupancy 0. Rational next-hit oracle uses a conservatively padded float64 shortlist then exact predicate and tie checks. Transmission angles differed by 1.7189–46.8021° from the straight continuation. Of 322, 33 next hit the cradle and 289 next exit the glass. 53 of the previous straight-contact rays now exit; 11 of the previous straight-exit rays now reach the cradle. Exact offset-to-cradle intervals on the 33 range from 7.1342 to 11.7335 mm. All 322 match on both native input orders and both Vulkan adapters. No Fresnel or Beer application, smooth-surface normal mapping, roughness, spectral transport, or complex material indices are claimed.
- Synthetic exact ties/edges are refused by the independent oracle; actual unresolved represented rays are not sent to GPU. No claim of production tie/refusal or arbitrary crossing admission. Next: compare actual Wavefront BSDF-produced continuations with independent Snell plus Fresnel, then integrate Beer on the correctly ordered native segment and test separated-vs-crossing paths before considering a guarded production gate.

# Retained toroid/cradle: production-function smooth-refraction replay

A private trace-only diagnostic ran the production WGSL `smooth_interface` on the first actual native packed glass triangle at explicit monochromatic IOR 1.52. It forced the transmitted branch for repeatable comparison, reproduced the production precise shell-origin construction (carried low bits, previous triangle excluded, no inward offset on the GPU path), then ran the same native Wavefront BVH traversal with the toroid as the incident medium. The source geometry and camera renderer remain unchanged.

On both the RX 9070 XT and software Vulkan, and for both mesh-input orders, all 322 transmitted directions matched independent CPU Snell, and all 322 next hits matched exact-reference owner and face orientation: 33 reached the cradle and 289 exited the toroid. Four dispatch pairs produced 2,576 checked records. Worst unit-direction vector discrepancy was 1.192e−7 on Radeon and 1.201e−7 in software. Worst next-hit position discrepancy was 0.0001985182 mm on Radeon and 0.0002061160 mm in software against the independent represented CPU reference ray, whose inward origin offset differed from the production-function GPU replay.

No work queue, conductor closure, Fresnel branch distribution, Beer attenuation, shade admission, pixel image, or complete scene render was validated. Production still refuses a general opaque hit inside a medium; that gate was not altered.

## Beer attenuation on the refracted segment

A further diagnostic used the production WGSL `homogeneous_attenuation`
function on the ray distance returned by the replay, using controlled RGB
extinction coefficients of 0.02, 0.12 and 0.37 per millimetre. An independent
Float64 exponential used the exact-reference entry and next-hit points,
including the full interior segment. All 322 next events and three-channel
attenuations passed on both mesh orders and both Vulkan adapters (1,288
checked segments total). Worst RGB vector error was 0.000003228 on Radeon and
0.000003279 in software. These coefficients are test inputs, not measured
properties of the Opus glass. This is still a diagnostic: the actual cradle
BRDF, Fresnel sampling, image integration and general crossing admission are
not qualified.

## Controlled conductor at the actual cradle hit

The diagnostic evaluated the existing complex-conductor Fresnel WGSL function
on each of the 33 actual glass-to-cradle events, using the native hit normal
and the refracted incident direction. It compounded the return with Beer
attenuation on the preceding segment. An independent Float64 complex-amplitude
reference used the exact-reference event and a specified conductor with
test-only RGB `n = (0.20, 0.65, 1.10)` and `k = (3.10, 2.40, 1.90)`.
The 33 comparisons passed in both body orders on both Vulkan backends
(132 checks); maximum RGB vector error was under 0.00000049. This is
single-event arithmetic with a test material, not proof of the authored
cradle material, physical BSDF sampling, continuation inside the medium,
or rendered image. Production shading keeps its fail-closed contact guard.

## Rough support continuation, including the next glass event

The mixed 128-slot diagnostic proves the first opaque contact on the
actual retained toroid/cradle pair, then uses the renderer's existing
visible-normal GGX conductor sampler instead of a perfect mirror. It
preserves the two-word hit position and the incident glass medium,
applies Beer attenuation once per traveled segment, consumes exactly
two random draws for a rough hit, and never queues a below-horizon
sample. A surviving support bounce is taken through a third certified
event only after the independently owned support zero is consumed.
The separate proof binds the new epoch, sample, full-film pixel, source
triangle and occupied medium. A stale final proof row in a multi-ray
return batch is rejected without changing any retained path.

On Radeon and llvmpipe with both BVH triangle orders, the five Sobol
ordinals 0, 1, 3, 6 and 7 produced identical outcome counts. Per
combination, 105 second events covered 72 glass exits, 26 internal
glass reflections, five rough support reflections and two rough null
draws. The five live support returns reached a proved glass boundary;
the next draw exited glass once and reflected inside four times. The
null draws never reached that queue. Direction and compounded weight
matched the separate f64 oracle. The glass uses its saved 1.54 IOR and
extinction coefficients. The cradle's roughness 0.53 is used, but the
RGB conductor indices are controlled synthetic values, not inferred
from its artistic appearance. These are native shading events, not a
full image, ordinary executor admission, or a claim that the real
metal spectrum is known.

An exploratory ordinal-11 control additionally reproduced an unrelated
entry precision problem at fitted-film pixel 29. First refraction
estimated a transport anchor 0.000078201 mm (Radeon) and 0.000080083 mm
(llvmpipe) away from the independent exact entry point. The qualification
guard refused these results before the rough continuation; the tolerance
was not changed. The ordinary executor still needs a certified entry
handoff and general ownership/optical-material admission before full
Opus V can run with the actual contacts and lighting intact.

## Grazing entry regression fixed in the wavefront shader

Sample 11, fitted-film pixel 29, exposed a first-entry error before the
rough support code ran. The old fast path used a distance from the F32
triangle hit and a projection onto the triangle's plane whenever the
projected point was well inside the three edges. Barycentric margin
does not bound longitudinal ray error at a grazing angle: plane
projection can land on the correct facet yet be off the incident ray.

Entering mesh intersections now always use the existing compensated
ray/plane refinement and store both high and low origin words. The
existing bounds on the correction are unchanged. The ordinary exit
shortcut and analytic primitives were not changed. The strict replay
(`check_glass_entry_anchor.py PROBE GLASS.world32 SUPPORT.world32`)
compares the represented ray with a separate exact intersection, and
its 1e-8 mm regression limit is not a renderer acceptance tolerance.
The previous shader fails and the corrected shader passes on both
Vulkan backends and both BVH triangle orders:

| Backend | Previous error (mm) | Corrected error (mm) |
| --- | ---: | ---: |
| RX 9070 XT | 7.8201017855e-5 | 6.0411984597e-13 |
| llvmpipe | 8.0082923413e-5 | 6.0731078870e-12 |

The corrected shaders also pass the seven-ordinal retained continuation
set (0, 1, 3, 6, 7, 11, 12) on both backends in both packing orders.
Per adapter/order, 145 second events and eight subsequent rough return
events match the independent ownership, direction and energy checks;
the stale-batch, null-return and legacy two-slot checks remain intact.
The 294-test boundary suite passed with one skip. This is a real fix in
the shared wavefront shader for the reproduced entry failure, not a
claim that the scene now clears general support-contact admission or
that the full Opus V image has rendered.

## Measured titanium reference and authored bulk finish

The explicit conductor packet now carries absolute n and k plus the
GGX alpha from the nominated finish. Opus's CAD appearance stores
perceptual roughness 0.53, not the metal's complex refractive index.
The reference option interpolates the room-temperature polycrystalline
titanium measurements at the same C, d and F wavelengths as the
three-channel optics fixture. See [Johnson and Christy, Phys. Rev. B
9 (1974)](https://doi.org/10.1103/PhysRevB.9.5056) and the [CC0 data
transcription](https://github.com/polyanskiy/refractiveindex.info-database/blob/master/database/data/main/Ti/nk/Johnson.yml).
This is a three-wavelength thin-film measurement reference, not a
claim about the alloy, oxide, or coating of the saved prop. It is
chosen explicitly, never inferred from the body name or artistic RGB.

The same descriptor layout now works in the native certified inset-box
contact executor with a real authored opaque bulk finish rather than
only an ideal-black geometry tag. It binds the existing roughness and
refuses a mismatch, a partial metal, a coating, flakes or an
unsupported residual lobe. The 48×40 native reference rendered at 16
samples on Radeon and llvmpipe. EXRs were byte-identical across mesh
reordering per backend; between backends the maximum linear RGB
difference was 2.98e-7 and alpha was exact. A changed roughness was
rejected before dispatch. These images show the certified inset fixture
only, not Opus V.

In the retained real toroid/cradle diagnostic, the measured reference
ran through the seven-ordinal test on both backends and both packing
orders: 145 second events and eight proved rough returns per
combination. A different roughness in the uniform while reusing the
same contact proof correctly refuses the entire batch. The ordinary
interpenetrating-mesh guard remains enabled: the next step is to
bind the authorized material to the exact stable support occurrence
and route the certified interpenetrating events through the tiled
executor. No replacement material was saved into Opus V.

## Frozen capture identity and explicit support ownership

The wavefront host now has a reusable SHA-256 identity type for the
immutable camera, packed geometry, BVH and lighting bytes plus the
unique launch identity. The native contact qualifier computes its
identity from the actual upload in Rust. An independent host
implementation stamps the reply; the GPU checks the 64-bit wire tag
together with the full-film pixel, sample ordinal, epoch, material and
independently proved geometry. The compact wire words occupy padding
and do not change the reply size. This detects accidental cross-job or
cross-input reuse; the full identity belongs to the host, not a claim
of hostile-shader authentication. The diagnostic has fixed lighting
and an empty light payload; the ordinary executor must bind actual
packed lights when it adopts the lease.

The rough lane also checks that the nominated glass and opaque
support match the exact runtime occurrence pair. No other metal with
the same roughness can claim the support proof. Controls send the same
otherwise valid late reply bearing a different launch, material or
geometry capture, nominate a different support, and reuse a stale
identity at the subsequent return. No portion of a bad batch may
install or shade. The probe now links the same `sha2` crate that the GPU
host already uses. This change qualifies the identity handshake; it
does not remove the ordinary tiled executor's interpenetrating-
geometry or original finite-light guards, or render an Opus image.

Radeon and llvmpipe agree in both packing orders. The final three-
ordinal subset exercises 62 second events and six rough returns per
backend/order, and all 40 malformed-batch checks reject atomically.
A focused Rust test checks sensitivity to launch, camera, geometry,
hierarchy and light changes independently. The boundary suite remains
at 296 passing tests plus one skip.

## Registered tiled dispatch provenance

The opt-in native tiled audit now receives the admitted job identity
and scene generation directly from ImageHost at execution time.
Preflight remains identity-free. At GPU upload, the audit hashes the
actual packed triangle and BVH bytes, finite-light uniform, and any
texture and HDRI buffers. The same camera bytes consumed by each tile
provide the full sampled raster and tile origin; the capture binds the
ordinal exactly as the queue overwrites it immediately before dispatch.
Static buffers are hashed once per audited job, the camera once per
tile, and the per-sample step finalizes a short digest. A process-local
launch serial prevents reuse even for otherwise identical submissions.

The observer keeps just the latest synchronized compute pass. It does
not certify pixel values, which are validated separately at readback.
Neither the standard tiled path nor raw scanline streaming enables this
audit. It is not yet a deferred optical reply producer or consumer.

Run `cargo run -p solidcraft-gpu --example penumbra_tiled_prepared_lease
-- --dispatch-audit` on each backend. Radeon RX 9070 XT and llvmpipe both
passed the native 271×29 output, 2× supersampling, three-sample receipt
and verified that auditing leaves PNG and EXR byte-identical to normal
rendering on each adapter. The edge tile ended at sampled window
`[542, 58, 512, 0]` and ordinal 2 with the host's exact JobId and scene
generation. A replacement with identical render inputs produces the
same image but a distinct capture. Four Rust tests cover changed lamp
bytes, optional buffer slots, ordinal and camera normalization, rejected
truncated windows, and launch counter overflow.

This is a finite-area-light **test fixture**, not a render with the
original Opus lighting. The actual Opus V preflight still rejects the
toroid/cradle pair (indices 233 and 238); all 30 original transparent-
shadow settings are kept. Reply execution for curved contact and
physical visibility with the authored finite lights are separate gates.

## Repeated glass/metal transport

Test the retained toroid and cradle with the native owned camera grid
using the bounded chain mode. After the first rough conductor return,
the CPU keeps the exact previous surface witness and the GPU supplies
the actual outgoing direction. The exact BVH oracle consumes only the
owned zero, finds the next strictly positive event, and binds it to the
same geometry capture, owner, sample, full-film pixel and bounce epoch.
It can authorize a different glass face or a second hit of the same
explicit conductor. It does not hand ownership to an unknown opaque
body, invent a metric distance from a rounded origin, or count an
unresolved event as an exit.

In the fitted actual-geometry camera grid, at sample ordinal 12 one
path returns to the titanium-reference support at event 10, and then
stays inside the toroid at events 11 and 12. The reference checks the
rough draw and RGB attenuation at each segment rather than assuming
that one metal hit terminates the path. Depth-exhausted paths are
reported separately from escapes. Tests also refuse a foreign
capture, wrong support, shifted certified origin, and wrong side; a
stale last reply after the next internal reflection cannot install
even the preceding valid replies in that batch.

On RX 9070 XT and llvmpipe the seven ordinals agree in both packed
orders: for each adapter/order 145 second events, eight first
rough-return legs, three later repeat hits on the same rough support,
and four paths still inside at the 12-event diagnostic limit. All
44 malformed-batch controls (both adapters and orders) fail atomically.
The CPU boundary suite has 298 passes and one skip.

The diagnostic compiles separately from the registered tile-audit
types; its optical capture tag remains the existing self-contained
wire implementation. This is a staged transport proof on authentic
retained geometry with an explicit optical material reference, not
general interpenetrating-mesh admission, a test of the full Opus
lighting, or a full image.

## Registered tiled curved contact

The opt-in registered `tiled_final_host_with_curved_contact` projects a
single explicit contact declaration onto two unique names in the
frozen scene. The nominated glass still passes the ordinary closed-mesh
audit. The support must be an outward 12-triangle homogeneous opaque
box, have the exact declared bulk GGX finish, and cross a glass facet
strictly transversely without sharing a support plane. Only this
certified pair gets an exception to the separation check; every other
pair is unchanged. The production tiled kernels use the same
rough-conductor closure as the separately checked wavefront replay.
They retain the current glass owner after a reflection at the support,
and apply the extinction of that segment once. Close glass/metal
candidates are compared with compensated parameters and unresolved
simultaneous events fail rather than follow BVH order.

A 768×480/24-SPP captured-pair run exposed an independent issue:
sample ordinal 1 at full-raster pixel (573,243) exited the toroid, then
reached the support through a real air gap of about 0.000077 mm of ray
travel. The ordinary opaque EPS offset moved the reflected ray back
through the glass. The correction transports both outside and inside
support rays from their split, compensated contact point rather than
offsetting across the gap. A direct, unmodified-kernel replay now
passes all 24 ordinals at this pixel. The same 768×480/24-SPP render
completes on Radeon with byte-identical linear EXR when the two bodies
are reversed. Changing the explicit complex index changes the EXR,
so this is not an environment-only render.

Run `cargo run -p solidcraft-gpu --example penumbra_tiled_curved_contact
-- OUT_DIR [RETAINED_GLASS RETAINED_SUPPORT]`. The public no-input
fixture uses an octahedral subdivision and a crossing box; the private
retained fixture uses the actual toroid and cradle vertices, an
isolated camera, an environment light and a declared titanium optical
reference. Do not equate that reference with a measured alloy from
the saved project. The default host rejects the overlap and the
qualification host rejects ambiguous identity and unsupported
transparent shadows instead of disabling those flags. Arbitrary
curved contacts, texture/aging integration in this lane, and
physical visibility with the authored finite lights remain outside
this qualification. The full Opus V shot has not been rendered.

## Authored finite rectangle subset and delta-light reference

The experimental tiled host can now honor the saved mesh-glass shadow
intent with a rectangle-only finite rig. It selects a physically bent
BSDF continuation, not the directional compatibility approximation:
a straight receiver-to-light visibility sample stops on glass, while
a separately sampled reflected/refracted path can reach the same
rectangle only through its actual boundaries. Legacy/default behavior
is unchanged; point/spot emitters with the saved transmissive intent
still refuse rather than silently produce opaque shadows. This slice
does not qualify HDRI + authored transparent shadows.

The native rectangle receiver test isolates the refracted contribution
using an absorptive closed mesh between the rectangle and the receiver.
With all straight connections blocked, subtracting a black receiver
control leaves positive linear RGB with wavelength-dependent
extinction. Both adapters match numerically (maximum aggregate-channel
difference below 3e-8), double emitted radiance doubles the result,
and the zero-light result is exactly black. Selecting the physical path
with the saved flag gives the same linear master as the corresponding
explicit path-only control.

On the retained real toroid/cradle geometry, a private 480×300/16-SPP
Radeon fixture renders with the four original Opus rectangles copied
without moving, recoloring or scaling them. It keeps the captured
glass shadow intent; it is not the whole scene or original camera.
The original rig and archive are unchanged. Reintroducing the saved
five point and two spot lights is refused before tracing.

The separate CPU delta-light reference solves stationary optical
length for a supplied, ordered pair of glass facets, differentiates
the solution for the source area/receiver solid-angle conversion, and
applies polarized Fresnel, RGB Beer extinction and the authored spot
cone. It passes a closed-form parallel slab, index-matched inverse
square, wedge reciprocity, finite-difference Jacobian and invalid
geometry tests. Independent forward/reverse paths using the retained
toroid and its support agree for all five original point sources to
within 4e-12 mm in both BVH orders; the finite on-axis receiver probes
are qualification geometry, not authored receivers. The two spot
cones miss the toroid's enclosing sphere on a direct path; that does
not exclude illumination elsewhere or indirect transport. The renderer
still needs candidate enumeration, complete visibility, and sampling
weights before the full original shot can be qualified.

## Native two-facet delta solver

The same numerical problem now runs in WGSL: bounded stationary
optical-length iterations, a positive-definite Cholesky solve, an
implicit source-area Jacobian, and Fresnel transmission with the
polarization bases rotated between interfaces. The final Hessian
factorization is shared between both Jacobian columns. A stationary
point on or outside the nominated triangle, invalid ownership sides,
or ill-conditioned Jacobian is refused, not clipped to a facet edge.

The production shader uses this core for point and spot transport in
the existing prequalified finite planar slab lane. The two parallel
faces and unobstructed footprint are certified by that lane before
dispatch. The cone evaluates the final outgoing direction toward the
light, not the straight source-to-receiver direction. The finite slab
lane alone enables a static shader specialization, so unrelated
ordinary jobs do not compile that compute path into their hot shader.

A separate native probe extracts the exact production solver. Radeon
and llvmpipe qualify 96 controlled paths and 10 retained paths (five
original light positions in each of two packing orders); both refuse
the five invalid cases, including a stationary point on a facet edge.
Across the batch, maximum anchor discrepancy is below 1.2e-5 mm and
the relative source-Jacobian discrepancy is below 1.1e-6 against the
independent f64 reference. The finite slab renderer separately checks
point, spot, outside-cone, rectangle, mixed and index-matched output.
The independent finite-slab radiance oracle agrees to within 5.2e-9
mean linear RGB for the point and 4.2e-8 for the spot across the two
adapters. An emitter outside its cone contributes exactly zero.

The retained toroid validation uses nominated candidate triangle pairs
and isolated receiver probes. It is not integrated curved point/spot
lighting for arbitrary camera pixels. The native producer cannot yet
find all contributing facet pairs, validate every bent segment against
the full scene, and weight multiple solutions. The actual Opus V job
therefore still refuses the original mixed rig.

## Automatic facet discovery and scoped material admission

The delta qualification no longer receives the face IDs from the
reference. A bounded scout traces from each endpoint, follows Snell
refraction, and ranks candidate face pairs by their miss distance.
The stationary solver can also step across the exact adjacent edge
when its point is outside a candidate triangle. It then projects the
converged points onto their exact retained planes and checks every
leg against the complete **test** BVH, including the real support:
entry and exit must be unique, exactly owned events, and the final
air segment must be clear. No epsilon crosses a surface. Tests insert
an opaque blocker independently in each leg and validate refusal.
A search budget is not proof of no additional physical branches.
The retained toroid/cradle fixture discovers one exact-visible path
for each of the five saved point-light positions, independently in
both BVH orders; the same discovered packets are then sent to the
Radeon and software Vulkan solver. Batched broad scouts nominate
faces only; any candidate they miss remains outside the proof.
The native replay keeps its 96 bounded fixtures, ten retained
connections and five refused controls. The CPU boundary suite has
309 passing tests plus one skip.

The curved-contact producer now scopes its homogeneous-finish
restriction to the two nominated bodies. Texture and aging layers on
unrelated opaque bodies remain in the job and are evaluated by their
normal shader passes. An active scene-wide layer, a map or aging
layer on either contact body, and global metal compensation still
refuse because the interior contact closure has not qualified those
material changes. Radeon and llvmpipe both render independent texture
and aging controls and refuse changed contact-body materials.

This preserves the option to carry the seven body-targeted original
Opus V aging layers rather than dropping the whole stack to admit a
contact. It is not a full scene render. The facet scout is an offline
qualification of freely placed receiver probes with the actual retained
toroid and its support. Runtime candidate enumeration and weighting for
authored receivers, other contacts and the mixed original rig are still
outstanding.

## Native tiled curved delta witness

A registered, opt-in Tiled Final witness now discovers candidate faces
for point and spot light when shading a nominated matte receiver.
It solves the two facet crossing on the GPU and checks all three
segments against the native BVH. Ambiguous close competing surfaces
fail rather than following leaf order; a shadow test never advances a
ray arbitrarily through a boundary. This specialization is not
enabled in ordinary jobs.

A 264×24 native fixture gets a contribution at all 6,336 pixels for
both subdivided planar glass and the bounded curved mesh. The planar
image agrees with the existing analytical slab to within 1.4e-8
mean linear RGB. In the curved fixture, an opaque screen on either
air leg gives exactly zero contribution; an off-cone spot is also
exactly black. Unknown opaque geometry inside the glass is refused
at preflight; it is not interpreted as transparent.

The same job path has rendered a 264×24 receiver from one of the
saved Opus V point-light positions, using the retained toroid and
its retained metal support. For this harder fixture, a per-light
spatial scout from the CPU proof initializes the GPU search; no
facet IDs are supplied to the shader. The unseeded fixture misses
that path. On Radeon every receiver pixel gets a contribution and
reversing the captured body order gives the identical linear
master. This is a local receiver probe and an explicit material
reference, not the saved camera/lighting rig or a full image.
The witness visits a bounded seed set and reports the first verified
through-branch, not all solutions or a general caustics estimator.

### Bounded automatic scouting

The opt-in witness now falls back to 512 deterministic samples of the
glass AABB projected onto a plane facing the source. It chooses the
projection axis by the light's largest separation from the bounds; a
grazing or interior projection is skipped. These rays only nominate
facets. They cannot contribute without the unchanged two-interface solve
and the three BVH visibility checks. The original short search runs
first, and the normal Tiled Final shader does not use this fallback.

For five retained 264×24 receiver probes using the original point-light
positions and the exact toroid/support geometry, removing the spatial
hint gives one complete positive frame at this budget (formerly zero
out of five). All 6,336 pixels are positive and reversing the packed
body order gives the same linear EXR; the four other probes return
no verified branch. The receiver probes are deliberately placed
diagnostic surfaces, not the saved Opus V shot.

A separate broad forward/reverse trial (up to 8,192 scouts per endpoint)
found four of the five probes and exactly reproduced the previous
seeded EXR on one. On the fifth, the Radeon driver timed out a graphics
ring and lost its context; smaller film tiles did not resolve it.
Those shader budgets and experimental tile changes are not shipped.
Search completeness remains a separate problem from path verification:
a practical next step is a pre-shade candidate stage with bounded
submissions, reusable facet-pair candidates, and per-receiver exact
verification. A missed candidate must not be interpreted as physical
occlusion or a production estimate of zero caustic energy.

The 512-scout experiment passes the analytic slab, curved receiver, two
opaque screens and off-cone spot controls on Radeon and llvmpipe (maximum
mean linear RGB slab error 1.38e-8). The same retained probe lights all
6,336 pixels on each adapter; body-order reversal is byte-identical
within each adapter, not between different adapters.

The offline reference now reuses only the fixed light-to-glass scout
legs. Its per-facet-index LRU holds eight light/IOR/budget entries; the
receiver-directed ray, endpoint scores, Snell solve and exact visibility
remain per receiver. No cached entry certifies an optical connection.
On the retained 5,120-facet toroid, six receivers at 1,024 scouts each
produce exactly the same ordered pairs and scores in both BVH orders.
Transport and ranking take 0.44–0.45 s cached vs 2.37–2.56 s uncached
(5.45–5.72× for this CPU stage, not a render speedup). Boundary suite:
310 passed, one skipped.

### Bounded-submission scouting spike

The 512-scout experiment improved coverage but left four of the five
retained point-light probes unresolved. A first broad experiment put the
whole bidirectional search in a single shade pass. It found four of the
five but provoked a driver timeout on the hard fifth probe, including
with smaller film tiles. Neither that dispatch shape nor increasing
shader loop limits without splitting submissions is viable.

The diagnostic now has a distinct pre-shade pass. Each native submission
advances at most 128 scouts per live receiver path; the host waits and
checks cancellation between submissions. The witness tile is bounded to
1,024 sampled paths, irrespective of supersampling. Each path stops after
the first verified branch or after the 8,192 scouts per endpoint and the
small initial search. An outgoing queue header serves as a temporary
pending-work flag in this pass only. It is cleared between scouts and
cleared again before it resumes its normal role in shading, so inactive
tiles and already solved paths cannot enqueue phantom continuations.
No path is accepted from a nomination without the same Snell and
three-segment visibility checks. The experiment is restricted to exactly
one punctual light and is not enabled for ordinary Tiled Final jobs.

**Decision:** choose bounded submissions as the diagnostic execution
model. To make candidate discovery scale, move reusable light-side legs
into a bounded prepass and rank only a conservative shortlist at each
receiver; do not cache receiver-dependent visibility. Per-pixel scoring
of all candidates is too expensive at 4K. A light-side shortlist can
reject a candidate only with a conservative tile bound; overflow falls
back to the bounded reference or reports unknown. Local refinement may
be added after broad seeds, but cannot replace them: at equal 512
projected scouts per endpoint the retained CPU comparison found 0/5
with local replacement against 1/5 with global scouting. None of these
first-branch diagnostics is an unbiased multi-branch production caustic
estimator.

The retained CPU alternative comparison used the exact 5,120-facet
toroid, original support, both projected endpoint directions and the
same five frozen receivers. Every success required the exact Snell and
visibility verifier:

| CPU proposal strategy | Verified probes | Proposal/verification time per probe |
| --- | ---: | ---: |
| 512 global projected scouts per endpoint | 1/5 | 0.325–0.381 s |
| 512, replacing part of global coverage with local facet subdivision | 0/5 | 0.412–0.482 s |
| 512 global plus up to 96 exact neighbor-pair refits | 1/5 | 0.301–0.409 s |
| 2,048 global scouts per endpoint | 3/5 | 1.04–1.23 s |

A successful pair on the hard CPU probe was nominated by a scout that
missed its receiver by 3.37 mm; a small distance-to-scout cutoff is not a
visibility or refraction proof. Reusable light-space candidates remain
the scaling design: for five point lights and 1,024 scouts, setup uses
5,120 scout rays once instead of 32.4 million reverse scouts for a
6,336-pixel frame. This is a work-count comparison, not a measured
GPU speedup. At 48 bytes per candidate the raw short-term storage is
240 KiB for 5×1,024 candidates before spatial indexing.

The initial staged Radeon run completed all five original point-light
probes without another graphics-ring timeout. Four receivers had
6,336/6,336 positive pixels and the previously timing-out probe had
3,858/6,336. The raw EXR was byte-identical between the two body orders
for every probe. The overlap in positive results was also byte-identical
to the earlier unpartitioned first-branch trial. This confirms bounded
discovery in the retained witness, not complete coverage of the fifth
receiver, support for the mixed scene, or an Opus V master image.

The pending-work optimization reproduced the hard probe's staged EXR
byte-for-byte in both body orders. On Radeon the complete two-order
fixture took 54.45 s including both renders and output writes; this is
an intentionally slow diagnostic, not a practical full-frame solver.

The final pending-work build subsequently reproduced both body orders
for all five probes, with the same per-probe EXRs as the initial staged
run and no Radeon reset or ring timeout. Two-order end-to-end fixture
times ranged from 4.00 s to 54.45 s. The synthetic slab, curved glass,
occluders and off-cone spot also passed on Radeon and llvmpipe; slab mean linear RGB
error remained below 1.4e-8.

### Automatic per-light candidate cache

The diagnostic reuses the 8,192 fixed light-to-shell facet nominations
through a job-local 65,544-byte GPU buffer. It stores ordered packed
facet pairs or MISS, never visibility, a finished optical path or
radiance. Native receiver-specific source/receiver scouts, the exact
refraction solve and all three visibility checks remain live. Immutable
geometry, BVH and light data are owned by the Run; its frozen optical
record must match on tile reset. A new light, material or geometry
snapshot creates a new Run and cannot see stale candidates.

The fast prefix attempts live scouts first. Only an unresolved receiver
triggers the lazy prepass; its 128-invocation submissions are bounded
and cancellable. The extra binding and bytes are checked against the
adapter and reserved in admission. A six-storage-binding device
automatically keeps the uncached staged implementation with unchanged
candidate order. The ordinary renderer, other profiles and saved
defaults do not change.

The two-order Radeon suite reproduced all five uncached EXRs exactly,
including the partially covered hard crop. Across these five small
probes the cached wall-clock suite was about 49 s versus 149 s for the
earlier staged uncached run; on the hard probe a same-session uncached
repeat took 52.19 s versus 27.30 s cached. These are isolated job times
including preparation/export, not whole-scene or 4K speedup. With the
same Radeon artificially limited to six storage bindings, the fallback
produced the exact reference image in both packing orders. The native
synthetic slab, curved glass, occluder and off-cone controls pass. No
driver timeout was logged during this pass. A full-size solution still
needs spatial candidate reduction and unbiased multi-branch weighting.

### Spotlight branch acceptance

The experimental witness now accepts a branch only if the verified
path contributes positive irradiance after the authored spot cone,
the receiver cosine and medium attenuation. A geometrically valid
out-of-cone branch does not end the search. Black and zero-power
sources need no scout work. This is still a first-contributing-root
witness, not a sum over all roots or a production caustic estimator.

Run `penumbra_tiled_delta_mesh OUT_DIR --two-roots` for the native
regression. Its two wedge prongs are connected outside the optical
paths so the registered job sees one watertight shell. Each spotlight
deliberately seeds the valid but outside-cone prong first. Before the
fix both Radeon renders were black (0/576 pixels); after the fix both
light 576/576 pixels and each linear EXR is byte-identical across the
two body orders. The ordinary slab, curved glass, blocker, and inside/
outside-spot controls also pass on Radeon. No generic mixed-light
admission or default renderer settings changed.

The two-root positive and packing-order checks also pass on software
Vulkan. The boundary suite passed 311 tests with one skip.

### Faithful Opus V resolution check

Reopened the 701-body winding-verified Opus V derivative with the
registered Tiled Final admission checker, then repeated on a private
160×90 copy of its 1280×720 shot. The only document changes in that
copy were width and height; the saved camera, 4 area lights, 7 points
or spots, 30 transmissive-shadow intents and appearance settings were
unchanged. All 702 other ZIP members were byte-identical by SHA-256
and the original file was unchanged. Both sizes reject the same
touching/overlapping surface pair (render.scene indices 233 and 238)
before tracing. Lowering resolution or changing the framing cannot by
itself make this full-scene preparation succeed. No authored crop or
master was produced. The isolated spot regression uses a separate
native witness, not a bypass for that scene-admission gate.
