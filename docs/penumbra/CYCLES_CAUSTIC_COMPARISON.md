# What Cycles does for shadow caustics, and what to borrow

Source snapshot: official Blender mirror at
[`2c94f41737bf3ff16f6394531acf0f08b454b936`](https://github.com/blender/blender/commit/2c94f41737bf3ff16f6394531acf0f08b454b936).
This is a source review, not a render in Blender or a reuse of its source.

## Observed implementation

1. A separate [receiver kernel](https://github.com/blender/blender/blob/2c94f41737bf3ff16f6394531acf0f08b454b936/intern/cycles/kernel/integrator/intersect_mnee.h#L14-L77)
   samples one endpoint from an enabled light. It excludes triangle
   emitters and the transmission hemisphere at the **receiver**. The
   intermediate glass surfaces can still refract. The three roles are
   explicit: shadow-caustic light, receiver and caster.
2. [The initializer](https://github.com/blender/blender/blob/2c94f41737bf3ff16f6394531acf0f08b454b936/intern/cycles/kernel/integrator/mnee.h#L883-L1008)
   traces a straight seed toward the endpoint, selecting smooth-normal
   triangle casters with compatible refraction/glass closures. The pinned
   implementation bounds the scan at ten intersections and six caster
   vertices; its projected Newton solve is bounded at 64 iterations.
   Smooth normals matter because the solver uses their local changes.
   The final legs are revalidated; ignoring an occluder to seed a solver
   does not authorize light transmission through it.
3. [Transport](https://github.com/blender/blender/blob/2c94f41737bf3ff16f6394531acf0f08b454b936/intern/cycles/kernel/integrator/mnee.h#L658-L865)
   includes the source probability, interface factors and the manifold
   geometry conversion. The code bounds that conversion. A successful
   result supplies the [direct-light branch](https://github.com/blender/blender/blob/2c94f41737bf3ff16f6394531acf0f08b454b936/intern/cycles/kernel/integrator/shade_surface.h#L295-L383)
   for that sample; ordinary direct sampling is used when the walk is
   absent. The path tracer's normal continuation still handles other
   paths. The MNEE branch is not exhaustive root enumeration, and a
   missed seed is not proof of no caustic. The original implementation
   was introduced as [approximate shadow caustics](https://archive.blender.org/lists/bf-blender-cvs/2022-April/171807.html).

## Design decision for Penumbra

Adopt the **separate directed GPU queue and explicit path ownership**,
not the assumption that one successful walk is enough. Compare the
Cycles-style straight seed as a baseline for preview with independently
budgeted, weighted [SMS proposals](https://rgl.epfl.ch/publications/Zeltner2020Specular)
for punctual two-interface paths. Keep the CPU finite-detector ledger
and all-root reference independent. On a certified polygonal facet pair,
the bracketed convex Fermat solution is a higher-confidence reference
than a smoothed normal field; a Blender comparison should explicitly
separate matched smooth normals from faceted CAD normals rather than
silently change the glass.

A known narrow path must be positively exercised even if the global
ledger closes. The new bounded receipt gate independently checks
closure, ambiguous power, tail budget and a declared first-through
control. Neither an unobserved branch nor a failed proposal can become
an apparent zero-energy solution. Both real forward sweeps fail that
control; the lower-absorption material case also fails the illustrative
2e-6 tail budget. Passing these checks alone would still not prove
angular completeness.

A fair visual spike in Cycles would mark the toroid as caster, use
the same analytic lights and a separate diffuse receiver card with
caustic reception enabled, and render paired caustics-on/off raw linear
EXRs at identical exposure, time budget and geometry. Do not equate
that receiver with the rough, intersecting metal support or silently
replace the complete authored eleven-light setup. General Final stays
unchanged pending correct weights and visibility on the real fixture.
