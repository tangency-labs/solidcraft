# Penumbra development history

This record follows the implementation from the first software Vulkan prototype to the native Opus and CAD qualification experiments. The [expanded gallery](GALLERY.md) shows genuine output from those runs. A result from a bounded experiment does not imply support in the released application.

## 1. Establish a renderer and comparison lab

- The initial wavefront prototype processed intersection, shading, shadow, continuation and accumulation in separate work stages. The first gear study showed area lighting; separate examples exercised lens depth of field, punctual lighting, emission and diffuse bounce.
- An early Sobol pilot reduced alpha edge-coverage error by about 54% at 16 spp versus PCG on the selected software Vulkan fixture. Two object-mask planes reconstructed the beauty coverage exactly; the raw linear EXR remained separate. Other renderer branches showed regressions with Sobol, so this is not universal superiority.
- A five-scene reference pack covered thin emissive edges, metals, glass, indirect interiors and macro depth of field with independent Cycles frames. Only matched exposures and geometry support meaningful comparison. Early material or OIDN wins are not broad Cycles parity.

## 2. Bring the pilot through the native CAD image path

- Submitted an opt-in experimental image job from an authored SolidCraft part. The native path could produce PNG and linear EXR without modifying the saved CAD design; a controlled save/reopen reproduced the original image bytes.
- The renderer became **Penumbra Render**. The project goal is one final-image renderer once saved projects, fallback, previews, cancellation and exports qualify. The interactive CAD viewport is separate; no shipping default was switched here.
- Planar map packing, explicit material role validation, exact occurrence identity, and cache/layout tests allowed the prototype to reuse more data without broad scene assumptions. Duplicated triangle and bad geometry cases were traced separately rather than silently accepting it.

## 3. Materials, cleaner shading and a stronger Opus test

- Added authored CAD normals, linear and concentric anisotropy, and conductor roughness checks. A controlled rough white reflector experiment increased retained reflectance from roughly 30.6% to 99.9%; that one setup must not be generalized to all materials. Glossy MIS improved the aligned source test but some off-axis controls regressed.
- Qualified some scalar clearcoats and tested wood and ABS against coat-off reference arms. The old Opus subset reached 346 parts, 104 original texture assignments, six finishes and two glass objects; a detail view was re-rendered at 192 spp with independent seeds. That is not full original Opus IV.
- A separate synthetic Opus Extreme geometry run reached 732,924 triangles. The original Opus IV benchmark has 511 authored bodies, about 730k triangles and 30 glass bodies; similar triangle counts do not imply optical, material or animation parity.
- Later editable CAD tests covered 90-degree rotation of one instance, exact no-change in its neighbor, spatially concentric lathe finishes, and normal maps embedded in the design. Plastic, printed layers, wood, rubber and paint have distinct acceptance checks. Native FDM coupons reproduced 0.20 mm, 0.40 mm, and the 90-degree change after reopening the CAD container without the original PNG. Broader native qualification remains incomplete.

## 4. Glass, spectral behavior and caustics

- Started with analytic, closed smooth solids, Beer–Lambert thickness and colored absorption; progressed to certified polished and rough closed meshes, grazing rays and a 5,120-triangle glass torus. Exact-crossing and oriented-face checks are correctness gates, not just image tuning.
- The directional straight shadow fixture checks transparent attenuation but does not bend rays. Separate caustic tests qualify finite rectangular panel size, partial blockage before or after refraction, multiple panel colors and tint inside the glass.
- Independent lens and prism references established wavelength behavior. The native optical work includes 41 monochromatic passes from 380 to 780 nm with CIE XYZ integration, and a distinct focused receiver fixture. In that case the blue/red centroid difference was about 1.06 mm; a fixed-index control was near zero. The receiver panels visualize certified incoming flux, not a fully general spectral path tracer.
- Larger media combinations, general caustics and complex original Opus glass remain gated. RGB panel tint and spectral dispersion are different experiments.

## 5. Sampling, denoising and motion qualification

- Hidden experiment arms cover light proposals, atlas packing, adaptive budgets and precision. Adaptive and proposal improvements were not automatically promoted: lower noise at equal samples did not necessarily beat uniform rendering at equal wall time.
- OIDN runs kept the scene-linear EXR as the immutable master. Some color-only filter controls substantially reduced error, while hard-edge contrast, transparent emissive leaks and temporal holdouts failed quality gates. Denoising stays an optional derivative, not a new default.
- Independent camera, light and rotor controls changed native linear pixels. The resumed five-pose, 384-spp Opus capture rendered two frames before pause and three after; its EXR/PNG results matched the uninterrupted batch byte for byte. The verifier detects missing, frozen, substituted and partial deliveries.
- The current milestone is a small, reproducible pilot (not the final 4K video). Full workspace integration, temporal and delivery-scale checks, fallback and migration remain product gates.

See [implementation status and qualification](VALIDATION.md), the [product roadmap](ROADMAP.md), and the [research patch index](../../tools/penumbra/README.md).
