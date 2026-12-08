# Retained toroid/cradle: native trace-only receipt

This report contains aggregate evidence only; it does not include CAD or retained-ray payloads. This experiment neither enables the crossing nor runs shade, film, denoising, or a full image. Its diagnostic dispatch uses production `pack`, packed Wavefront BVH, and `trace`, with explicit source-occurrence bindings already checked against separate scene manifests. Shader diagnostic emits nearest occurrence/facing/position; it does not authorize hits for optical shading. Inputs are exact retained Float32 meshes, not reconstructed primitives.

## Straight rays: two classifications of the nominal lattice

The committed exact-lattice CPU receipt and the represented-ray native
diagnostic each report 2,028 launches over 12 axis/sloped families. Their
aggregate classifications differ and are not interchangeable:

| Population | Definite empty | Unresolved | First hits | Interior opaque segments |
| --- | ---: | ---: | ---: | ---: |
| Exact-lattice CPU receipt | 64 | 134 | 1,830 | 71 |
| Represented-ray native diagnostic | 64 | 10 | 1,954 | 75 |

The represented-ray result accounts for 124 more first hits and four more
interior opaque segment pairs in aggregate. The public receipts do not
contain a matched per-launch classification table, so they cannot identify
which rays changed categories or isolate why. These are net differences,
not a verified crosswalk.

Only the 1,954 eligible represented-ray first hits and 326 inward second
queries were submitted to the native diagnostic (2,280 queries, not 2,280
unique launches). All 10 unresolved represented rays and all 64 empty rays
were excluded; the native diagnostic returns an error on misses, so these
categories were not validated on the GPU. For the submitted queries, native
hit owner and front/back orientation agree exactly with the represented-ray
rational reference on both input orders on RX 9070 XT and software Vulkan.
Worst hit-position errors are 0.000012753 mm and 0.000012384 mm respectively.
For the 75 represented-ray glass-first/opaque-inside segment pairs, the
maximum length discrepancy is 0.000012245 mm on either backend.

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
