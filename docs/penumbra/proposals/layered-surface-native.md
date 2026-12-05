# Penumbra: shared layered-surface transport inputs

The accompanying [original candidate](layered-surface-native.diff) is now
integrated in the opt-in renderer source. The candidate no longer applies to
that updated source and remains here for review provenance. It does not change
any profile or admission limit. It seeds the material's working metallic scalar
from the packed authored value, and passes the single scalar after projection
and aging to direct evaluation and BSDF continuation. Its legacy-only
mixed-closure predicate preserves the authored path's RNG draw count.

Two separately compiled variants exercised 16 native direct, seven uniform
sky continuation, and five HDRI witnesses per adapter. On Radeon RX 9070 XT
and software Vulkan, all 56 same-adapter pairs had bit-identical linear RGB,
alpha, EXR and PNG, with no RGB leak into uncovered pixels. These are existing
supported witnesses, not combined textures/aging/layered or glossy HDRI MIS.

For HDRI, only Lambert next-event estimation owns the immediate sky escape
today. The candidate makes that ownership explicit and excludes authored
layered lobes. This does not claim layered HDRI importance sampling or glossy
MIS. To add glossy HDRI next-event estimation later, evaluate the same resolved
BSDF and a matching full-mixture directional PDF for both strategies; retain
camera-visible environment separately from lighting so backplate changes
cannot alter EXR illumination.

## Qualification before unlocking combinations

1. Preserve raw EXR/PNG for pure endpoint shaders with identical seeds; verify
   the existing layered analytic and sky witnesses and per-face overrides.
2. Stage textured/weathered inputs as an immutable hit-local finish. Classify
   weathering masks against the projected substrate, not earlier layers'
   metallic changes. Preserve dielectric F0, mapped roughness, normal handedness,
   and coat tilt/roughness/attenuation. Apply coat attenuation once per mask, then
   share the chosen lobe weights and shading frame across evaluation and
   sampling. Do not slot unsupported lobe classes into this scalar mix.
3. Add real mapped 0/.5/1 metallic swatches, two opposite-order aging layers
   straddling .5, body/face variants, coat-weight zero, geometric-mask tests, and
   2+ surface bounce tests. Include a rotated two-color HDRI, energy and
   alpha checks, and software plus Radeon runs. Exercise supported and refused
   combinations in preflight before changing admission.
4. Only then extend the qualification host. No default-engine or full-app
   compatibility guarantee follows from this fixture.

Initial validation on a temporary copy: the candidate passed
`git apply --check`, the five CPU surface contract tests, and Naga WGSL parse
plus module validation for the eight combinations of textured/untextured,
HDRI/off, and aging/off. Shader module validation is not pixel or GPU validation.
