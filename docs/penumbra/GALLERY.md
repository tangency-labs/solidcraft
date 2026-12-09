# Penumbra render archive

<!-- opus-v-native-4k:start -->
## Opus V — Native 4K

Rendered with headless Penumbra on Radeon RX 9070 XT. Select an image to open its full 3840 × 2160 JPEG.

### Overview

[![Opus V — Overview](gallery/opus-v-4k/01-overview.jpg)](gallery/opus-v-4k/01-overview.jpg)

[Render statistics](gallery/opus-v-4k/01-overview.md)

### Guitar detail

[![Opus V — Guitar detail](gallery/opus-v-4k/03-guitar-detail.jpg)](gallery/opus-v-4k/03-guitar-detail.jpg)

[Render statistics](gallery/opus-v-4k/03-guitar-detail.md)

### Oblique overview

[![Opus V — Oblique overview](gallery/opus-v-4k/04-oblique-overview.jpg)](gallery/opus-v-4k/04-oblique-overview.jpg)

[Render statistics](gallery/opus-v-4k/04-oblique-overview.md)

### Circuit

[![Opus V — Circuit](gallery/opus-v-4k/05-circuit.jpg)](gallery/opus-v-4k/05-circuit.jpg)

[Render statistics](gallery/opus-v-4k/05-circuit.md)

### Optical assembly, reframed

[![Opus V — Optical assembly, reframed](gallery/opus-v-4k/06-optics-reframed.jpg)](gallery/opus-v-4k/06-optics-reframed.jpg)

[Render statistics](gallery/opus-v-4k/06-optics-reframed.md)

<!-- opus-v-native-4k:end -->

The cards are made from archived actual renderer outputs or explicitly labeled external reference/denoise derivatives. No generative illustrations. Contact sheets preserve source color within JPEG display and may resize or crop for layout; keep linear EXRs for measurement. See the [milestone history](HISTORY.md) for what each experiment qualified.

## First images and reference checks

| Capture | What the image shows |
|---|---|
| ![First wavefront render studies](gallery/first-wavefront-prototypes.jpg) | Software Vulkan: the first gear studio, macro focus and punctual lighting pilots. |
| ![First native CAD image](gallery/first-native-cad-image.jpg) | First experimental native CAD image job on Radeon, before material and optical expansion. |
| ![Early analytic solid glass](gallery/first-analytic-glass.jpg) | Closed smooth solid glass, neutral versus selective absorption; native Radeon display. |
| ![Early lens caustic focus](gallery/lens-caustic-focus.jpg) | Three receiver positions around a 587.6 nm focus in software Vulkan. False color encodes the scalar result. |
| ![Early OIDN derivative](gallery/early-oidn-derivative.jpg) | Native prototype source at 32 spp before and after external filtering. This illustrates both noise removal and potential detail loss. |
| ![Roughness reference comparison](gallery/roughness-reference-comparison.jpg) | A Cycles CPU reference and a Penumbra software Vulkan diagnostic at the same requested roughness; no parity inference. |

## Material, assembly and geometry validation

| Capture | What the image shows |
|---|---|
| ![Glass roughness ladder](gallery/glass-roughness.jpg) | Polished, satin and frosted closed-mesh glass under matched lighting. |
| ![Glass torus polish and frosting](gallery/torus-frosted-comparison.jpg) | A certified Opus torus with polished and frosted mesh interfaces. |
| ![Walnut and ABS coat controls](gallery/walnut-and-abs-coats.jpg) | Native coat-on/off controls for materials which must not be treated as metals. |
| ![Opus mixed materials](gallery/opus-346-parts.jpg) | Authored 346-body subset, with 104 texture assignments and two glass parts, at 192 spp. |
| ![Opus seed and budget comparison](gallery/opus-seed-and-budget.jpg) | The same detail with 48 spp, 192 spp and a distinct seed; no filtering. |
| ![Machined finish controls](gallery/machined-finishes.jpg) | Isotropic, linear and concentric conductor response under one lighting rig. |
| ![Editable brushing](gallery/assembly-editable-brushing.jpg) | Rotate one occurrence while the other instance and its finish remain unchanged. |
| ![Brushing with an embedded normal map](gallery/embedded-normal-map.jpg) | Raw native display output from a saved embedded map and independent 90-degree edit. |
| ![FDM printed layers with an unmapped reference](gallery/fdm-native-scale.jpg) | Native Radeon: 0.20 mm along two orthogonal directions and 0.40 mm along one direction, all sourced from embedded CAD maps. |
| ![Measured native polymer finish lobes](gallery/polymer-finish-lobes.jpg) | Original Radeon swatches and measured EXR curves for matte/satin plastic, rubber, and bare/clearcoated paint. |
| ![Five material finishes in one assembly](gallery/five-finish-library.jpg) | The same portable CAD assembly contains polymer, print layers, rubber, coated paint and directional wood, with native macro crops. |
| ![Native render of scanned oak veneer at physical scale](gallery/scanned-oak-veneer.jpg) | Real CC0 oak veneer asset with three embedded maps on a 1.1 m CAD board. Not a matched side/end photograph. |

## Lights, color, optics and motion

| Capture | What the image shows |
|---|---|
| ![Directional transparency shadows](gallery/directional-glass-shadows.jpg) | Directional straight-shadow attenuation compared with unattenuated and Beer controls. Not refractive caustics. |
| ![Finite emitter extent](gallery/caustic-emitter-extent.jpg) | Two physical rectangular lamp sizes give different receiver patterns. |
| ![Caustic occluder controls](gallery/caustic-occluder.jpg) | One optical rig with an open path, an opaque stop before the glass, or an opaque stop after the glass. |
| ![Independent RGB light panels](gallery/two-panel-color.jpg) | Neutral and independent colored light panels with channel/placement controls. RGB, not spectral tracing. |
| ![Original Opus point and spot lights on a test receiver](gallery/opus-punctual-receiver.jpg) | Native Lambert test receiver for the complete authored eleven-light rig, with separate punctual and area controls. Not the full assembly. |
| ![Amber absorption through glass](gallery/amber-caustic-absorption.jpg) | Native receiver showing the attenuation change through tinted glass at fixed refractive index. |
| ![Wavelength-controlled receiver](gallery/spectral-receiver.jpg) | Three native receiver passes fed certified wavelength-specific flux. |
| ![Five Opus motion poses](gallery/opus-motion-pilot.jpg) | Real Radeon source frames for a camera/light/rotor pilot, not the final 4K sequence. |

The branch does not distribute proprietary builds, raw authored CAD projects, source texture archives, or scores containing private filesystem information.
