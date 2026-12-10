# Runtime dielectric overrides

The GPU runtime adapter uses the shared optical contract agreed in #1655. Its wire
adapter is isolated in `crates/engine/src/cmd/render/transmission.rs`. This raw
runtime API does not save an appearance or binding. The separate common Glass
editor and `RenderSetup.optics` provide stable saved assignments for CPU/GPU jobs;
see [workspace optics](render-workspace.md) and [renderer parity](render-parity.md).
The earlier experimental `pbr.transmission` proposal is removed.

Pass this request to `render.preflight` or `render.start`:

```json
{"progressive":true,"raytrace":{"dielectrics":[{
  "body_index":0,"body_name":"Glass","ior":1.5,
  "absorption_per_mm":[0.022314355,0.005129329,0],
  "boundary":"closed_mesh","thickness_mm":0}]}}
```

At most **eight** overrides are admitted. Both captured body ordinal and exact
name from `render.scene` must match; duplicate ordinals are rejected. An override
means a full dielectric interface, with no fractional transmission-weight field.
It replaces optical metalness only in the captured job. Saved appearances,
engineering properties, meshes, undo history and navigation do not change.

IOR must be finite in [1,3]. `absorption_per_mm` contains finite linear RGB
extinction coefficients in [0,100] per mm. Beer attenuation is
`exp(-sigma * geometric_distance_mm)`, using unshifted geometric hit endpoints,
not the distance after a numerical ray-origin offset. A colour authoring UI can
convert transmittance T at a stated distance d with `sigma = -ln(T)/d`; no such UI
or implicit sRGB conversion is added here. Zero sigma means no absorption.

Boundary is one of:

- `"thin_sheet"` with a sibling `"thickness_mm":3`: thickness in [0,10000] mm. An ideal
  parallel sheet with no interior medium or lateral ray displacement. Absorption
  uses thickness divided by the refracted cosine. Incoherent internal reflections
  are summed separately for s/p polarization, then averaged. Zero thickness is
  admitted and has no absorption, but retains the two-interface optical response.
  The exact index-matched, zero-thickness grazing limit has unit transmission.
  Positive thickness at an exactly tangent, index-matched interface has no finite
  traversal distance and refuses through the existing transport diagnostic.
  CPU Path sheets use a charged exact planar/manifold tessellation certificate;
  the legacy CPU route keeps its one/two-triangle domain.
- `"closed_box"` with `"thickness_mm":0`: strict axis-aligned bounding-plane check (1e-6 mm tolerance),
  followed by the GPU's closed, outward two-manifold topology validation.
- `"closed_mesh"` with `"thickness_mm":0`: general closed meshes under the selected
  producer's certificate. GPU uses its captured-f32 certificate. Explicit CPU Path
  uses the distinct exact-f64 [general Glass certificate](render-cpu-general-glass.md).
  CPU without Path retains the strict box subset; the shared enum does not widen it.

The GPU certificate matches topology representatives within 1e-6 mm Euclidean distance,
searching neighboring spatial cells so a rounding boundary cannot split a valid
CAD seam. It does not alter uploaded geometry or join chains beyond a representative's
tolerance. Weld scratch is bounded and budgeted for the largest closed dielectric
body being validated; opaque and thin-sheet bodies allocate none of it.
Preparation requires paired opposite edges, exactly one edge-connected shell, positive outward volume, and requires
one homogeneous IOR/medium over a closed body's faces. Without explicit GPU nested-media mode, selected closed-body bounds must be
disjoint. This conservative rule can reject separated curved shapes whose boxes
overlap. Explicit nested mode uses the hierarchy/origin policy in
[closed-glass boundaries](render-glass-boundaries.md); touching/overlapping media
are not repaired. Thin sheets can overlap each other's bounds. Default mode
requires outside camera/pupil origins. Unclassifiable crossings use the existing
medium diagnostics and failure policy.
Multiple shells in one body are refused with a connected-component check and a
negative two-shell fixture. Self-intersection of an otherwise oriented manifold
is **not certified**; such geometry is outside the supported input contract and
may not be detected. Edge counts and signed volume are not a proof of embedding.
The hole, inward-winding, disconnected-shell, nested/overlapping bounds and
camera-inside refusal paths have negative fixtures. GPU accepts the three named boundaries under that certificate. CPU without Path
uses the stricter [bounded dielectric preview](render-raytrace-dielectrics.md);
CPU Path uses [general Glass](render-cpu-general-glass.md). Preflight metadata must
describe the selected request, not infer arbitrary geometry from a generic
Refraction flag. The Glass follow-up reports the actual CPU Path boundaries.
Each strict prepared job carries its own certificate into the renderer; a
separate Start prepares fresh captured intent. Its qualification is separate
from historical CI7 in [renderer parity](render-parity.md).

Raster previews retain independently saved scalar opacity. CPU ray tracing has
its own conditional optical contract and [physical lens](render-thin-lens.md);
these controls are not inferred from the GPU runtime adapter.
CPU raytrace still requires surface opacity one, including for dielectric bodies.
Scalar alpha is never inferred to mean physical glass, with one stated exception:
the GPU path tracer's default for [see-through looks](#see-through-looks-without-glass-settings)
below. Old opaque PBR appearances still require opacity one. Unknown keys, nonfinite
inputs, invalid ordinals and out-of-range values are errors.

## See-through looks without glass settings

A look with opacity below one on a body or face that has no glass settings (an
imported STEP file's transparent colours, a library look such as Glass - Clear) has
no optical meaning by itself. The GPU path tracer renders it according to the job's
`see_through` (`render.start`, `render.preflight`, and saved in a `gpu_path` setup's
`options`; in the Render workspace: Sampling, Glass transport, See-through looks):

| `see_through` | What such a look renders as |
|---|---|
| `thin_glass` (default) | A thin sheet of glass tinted by the look, per the rule below; a look with opacity above 0.5 keeps its colour, opaque |
| `opaque` | The look's colour with opacity one |
| `refuse` | Nothing: the request is refused, and the error names the first such body, counts the others and gives the ways out |

The rule for `thin_glass`, per linear RGB channel, with the look's sRGB colour
converted to linear `c` first and its opacity `a`:

```text
T     = 1 - a * (1 - c)          transmittance at normal incidence
sigma = -ln(T) / d,  d = 1 mm    clamped to the admitted [0, 100] per mm
```

The surface becomes a smooth `thin_sheet` of thickness `d` and IOR 1.5 with
`absorption_per_mm = sigma`, straight shadow transmission on as for any thin
sheet, and no optional model. `T` is what a layer of the look's colour and
coverage lets through of white light: everything at opacity 0, the colour itself
at opacity 1. A channel with `T = 0` is held at sigma 100, which passes `e^-100`.
A metallic, clear-coated or flaked finish under such a look is not kept: glass is
a plain dielectric.

**Opaque above one half.** A look of opacity `a` shows `a` of its own colour and
`1 - a` of what is behind it. Thin glass has no colour of its own, only the tinted
view through it; an opaque surface shows only its own colour. `thin_glass` traces
each look as the one that keeps its larger share: glass up to `a = 0.5`, the look's
colour with opacity one above it. A tinted cover at 0.25 is glass; a solder mask at
0.83 stays the colour it has in the viewport. As glass, a blue 0.83 look on the top
face of a board renders as near-black glass over the inside of the board.

It applies per body and per face, so a body with one see-through face keeps its
other faces opaque, and it never touches a body or face that has glass settings:
explicit optics always win. Opacity outside 0..1 is an error in every mode.

**Not certified as a glass boundary.** Authored glass is held to exact boundary
rules (no contact with other glass, no triangle that collapses at upload
precision, at most 128 dielectric bodies). Nobody made the surface of a
see-through look to be glass, so its sheet is traced as the mesh gives it, as an
opaque surface is: on a body that has no glass settings, touching, crossing or
sliver triangles do not refuse the job, and such a body does not count toward the
128. On a body that also has glass settings on some face, the whole body is
checked as before, its other faces included, whatever their look. Photon caustics
are not aimed at these sheets.

This is an approximation with known limits:

- The glass has no diffuse colour of its own. A coloured look near the cut-off
  shows what is behind it multiplied by `T`, so it is darker and less saturated
  than the raster preview's alpha blend, which adds the look's own colour. Choose
  `opaque` for such a design, or give the body glass settings.
- The sheet has no real thickness: a solid block with a see-through look does not
  refract as a solid. Light crosses its front and back faces, 1 mm of glass each,
  whatever the block's size. A see-through look on only some faces of a body shows
  the inside of that body. Glass settings with `closed_mesh` are the way to a real
  solid.
- CPU ray tracing does not have this fallback: it still refuses any look with
  opacity below one. The experimental Wavefront executor refuses them too.

`render.preflight` and `render.start` report the fallback when it is used, as
`see_through_looks: {rendered_as, body, others}`: `thin_glass`, `opaque` or
`thin_glass_and_opaque`, the first such body and how many more there are. The
Render workspace shows it in the status line.

## Transport and validation

GPU transport uses geometric winding for entering/leaving media, exact s/p Fresnel
including total internal reflection, Snell refraction and Beer attenuation. It
includes the squared IOR ratio for radiance transport. Glass without an optional
material model remains smooth. An explicit `model` adds isotropic GGX rough
reflection/transmission, bounded Abbe/Cauchy dispersion and one lossless coherent
thin-film coating. These use three representative RGB wavelengths, not dense
spectral integration. Fractional opaque/transmitting mixtures remain absent.
See [Glass material models](render-glass-material-models.md) for the wire fields,
models and finite-radius photon caustics. Runtime [glass shadow connections](render-glass-shadows.md)
are enabled by default for thin sheets and opt-in for solids; the latter are explicitly
straight-through NEE-only approximations, not caustics. The maximum path depth remains 16.
The existing bounded per-path stack is retained. Default mode rejects nested
entries; explicit nested mode requires the separate containment certificate.

`crates/render/src/dielectric_oracle_tests.rs` is an original self-contained f64
fixture module prepared for sharing with #1659: normal/oblique/Brewster s/p,
Snell and critical-angle/TIR cases, Beer attenuation, lossless and absorbing slabs,
and zero-thickness sheets. Its provenance and numerical tolerances are explicit.
GPU tests additionally cover sphere furnace, actual-mesh ball-lens focus, and
absorbing slab transport with deliberately large ray offsets to detect undercounted
absorption distance. No test tolerance was relaxed for a backend.

Secondary-ray epsilon remains max(1e-5 mm, scene extent * 1e-7). Intersections use
original f32 dominant-axis projection and conservative bounds; they do not claim
universal exact watertightness. The shared-edge regression at pixel171, sample357,
seed1948 remains covered by the furnace. The general coordinate-transform idea is
from [Woop, Benthin and Wald (2013)](https://jcgt.org/published/0002/01/05/paper.pdf);
no external shader code was copied. See [thin-lens notes](render-thin-lens.md) for
CPU draft convention differences. The default lighting remains the legacy studio; explicit area, sun, sky and bounded
Radiance HDR inputs are described in [environment lighting](render-environment.md).
