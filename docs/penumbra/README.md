# Penumbra Render: experimental development

Penumbra is SolidCraft's developing **image renderer** for product visualization and CAD optics. This desktop candidate proposes Penumbra as the default for new unsaved Render setups, with initialization on the normal Render or Check action. Explicit older methods are still available as alternatives, and no unqualified request falls back to another renderer. This is an engineering checkpoint, not a published release. The interactive CAD viewport is separate. Start with the [product roadmap](ROADMAP.md), [implementation and evidence](VALIDATION.md), and [experiment index](../../tools/penumbra/README.md).

For the full development story, see the [milestone history](HISTORY.md) and the [expanded render archive](GALLERY.md): 26 contact sheets from the first software Vulkan experiments through native Radeon Opus tests.

## Current review scope

- Native progressive wavefront executor, preview and full-image export, EXR masters and a separate denoising derivative.
- CAD-aware material and geometry capture; rough and polished conductors and dielectrics; bounded planar texture and layered-surface workflows; analytic and mesh optical qualification.
- Offline and native tests for transparent dielectrics, thin films, controlled dispersion and refractive caustics; draft performance experiments remain opt-in.
- Native repeatable Opus animation and guarded sequence export. Camera, light and object motions were measured separately. No final 4K video is included.
- Selective history of alternatives, including rejected proposals. Patches are experiments, **not** an apply-all recipe.

Explore the [editable five-finish material library workflow](MATERIAL_LIBRARY.md) for a single scene and exact CAD-target assignment. Read the [scanned wood preparation](WOOD_MATERIALS.md) and [denoising qualification gate](DENOISE_QUALIFICATION.md) for separate end-grain maps and reversible image-quality checks.

See the [full original Opus IV qualification gates](OPUS_FULL_QUALIFICATION.md) for what still prevents the untouched master from rendering.
The [tiled final film](TILED_FINAL_FILM.md) is a separate native path for UHD EXR and true supersampling.
The [ordered aging path](ORDERED_AGING.md) carries the existing seven layer types into Penumbra.
The [HDRI workflow](HDRI.md) documents native studio lighting, rotation and the source previews.

### Preview gallery

| Captured case | Source and scope |
|---|---|
| ![Isotropic, brushed and concentric finishes](gallery/machined-finishes.jpg) | Native RX 9070 XT, 192 spp. Identical setup with three conductor finishes. |
| ![Brushed steel with directional normal maps](gallery/embedded-normal-map.jpg) | Native RX 9070 XT, 192 spp. Explicit embedded normal map and rotation of the part. |
| ![Five poses from the Opus optics test](gallery/opus-motion-pilot.jpg) | Native RX 9070 XT, 384 spp, 408 × 312 source frames. Opus rotor and receiver qualification, not the full Opus scene. |
| ![Wavelength-specific light on the Opus receiver](gallery/spectral-receiver.jpg) | Native receiver renders of precomputed 480, 560 and 660 nm flux. The images represent scalar pass intensities, not a color photograph or a general spectral path tracer. |

The images are genuine experimental Penumbra outputs shown as labeled contact sheets. The raw EXRs, large project files and restricted third-party textures are not distributed in this branch.

## Non-goals for this draft

No old-renderer removal, published release, promise of Cycles or Substance parity, universal optical transport, or full OpenPBR conformance. Upscaling/interpolation and the final clip are deferred. The draft must not be merged as a release.
