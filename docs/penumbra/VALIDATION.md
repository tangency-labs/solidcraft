# Validation and limitations

## Reproduced checkpoints

| Check | Evidence | Limit |
|---|---|---|
| Machined assemblies | Native silicon/software: linear brushing, concentric turning, orientation edits, unaffected-body exactness and PNG/EXR equality after reopening. | Only certified opaque assigned bodies; turned caps must have one exact planar face. |
| Embedded normal maps | Two-dimensional linear residual distinguished normal shading from anisotropy; map and part rotate together; no external PNG was needed to reopen; strength zero is byte-identical to no map. | Normal-only map admitted for an explicitly brushed body, with matching positive U. Combined roughness, metallic, and coat maps not established here. |
| Certified glass and optical scenes | Tests include analytic and mesh shells, refracted transport, Beer–Lambert thickness, directional shadow compatibility and controlled finite-panel receiver cases. | Directional straight-shadow is not a caustic. Complex authored glass, shipping defaults, and general overlapping media remain gated. |
| Spectral reference | Wavelength-specific CAD passes and CIE observer integration to XYZ; focused Opus result separates 480 and 660 nm centroids by about 1.06 mm versus about 0.00012 mm with fixed index. | The displayed focused image is a native receiver seeded from a certified flux case, not upstream native transport in that view. No claim of broad-area visible rainbow. |
| Sequence durability | RX 9070 XT native, five 408 × 312 frames at 384 spp. Pause after two; resume three; no renders on verified replay. All PNG/EXR pairs identical to the uninterrupted run. Missing, stale, untracked and concurrent-writer cases fail. | Proof covers pass-boundary pause and per-frame commit admission, not system power loss or production queue integration. |
| OIDN | External derivative tests showed error reductions on some scenes but sometimes lost calibrated edge contrast and leaked RGB under alpha zero; temporal holdouts did not justify enabling it by default. | Keep raw EXR immutable; edge-protection and temporal qualification pending. |
| Nonmetal families | Acceptance distinguishes reflection width, build pitch and direction, grain, rubber response and coat shoulder. Archived Radeon walnut/ABS preserve spatial clearcoat differences. FDM 0.20/0.40 mm survived CAD packaging and were recovered from native Radeon and software Vulkan renderings at the expected directions. | Complete matched native qualification across all five families and additional FDM views remains pending. |

## Checkpoint lineage

The native source was developed against upstream `0cd36f5a03a9a826bc1e9e6dffa4e7153f618ef4`. Experimental historical patches record alternative baselines and some mutually exclusive ideas. The exact combined draft and current upstream main still require their own CI and compatibility runs. The gallery was generated from previously captured results, not from an unverified claim that this exact combined revision passed the production suite.

## How to verify

1. Review the [source index](../../tools/penumbra/README.md) and build the desired native example using the repository Rust toolchain.
2. Run both a physical hardware Vulkan lane and software Vulkan. Keep the two results distinct. For each, save the scene, renderer settings, sample budget and actual device metadata.
3. Compare raw EXR and tone-mapped derivatives separately. A same-image claim means exact bytes or a recorded numerical tolerance, not visual inspection alone.
4. Start with self-contained CAD examples. The legacy Opus probes which accept a user-supplied authored project or flux directory do not grant rights to any external content.


## Native FDM checkpoint

Three independent 8 mm square PLA-style CAD coupons use the same material and lighting; only the embedded tangent-space normal map or its orientation changes. The test reopens the saved designs after removing the original PNG from its import location. The Radeon lane used 64 spp, and the software Vulkan lane used 12 spp at 256 × 256. At 0.025 mm/px in the central crop, the renderer recovered 0.20 mm along each axis and 0.40 mm along X. In each backend all unmapped controls were identical and alpha was unchanged. Three wrong-output controls (missing map, wrong pitch, wrong rotation) were rejected from the rendered EXRs.

This is normal-only shading on a planar sidewall, not displaced geometry, sub-surface behavior, or a full print-material library. The reference derives pitch from the image, independently of the CAD setup label. [Machine-readable results](../../tools/penumbra/evidence/fdm-native-controls.json) and [gallery example](gallery/fdm-native-scale.jpg).


## Native molded plastic, rubber, and paint checkpoints

On each Vulkan backend, 129 native frames sweep incident angle at a fixed view; seven editable CAD coupons share the same geometry and a black substrate to isolate the reflected lobes. Plastic and rubber controls vary only roughness within each pair. A clearcoat is bound to the exact saved paint target as a separate layer. A separate colored studio pass confirms the saved look: its PNG and raw EXR are byte-identical after reopening.

- **Molded dielectric:** 23.49° matte versus 5.81° satin full width at half maximum.
- **Rubber surrogate:** 33.08° matte versus 6.24° smooth; the matte peak is 4.22% of the smooth control.
- **Paint:** the clearcoat increases the center-to-shoulder ratio by 30.19× on the black-substrate calibration. The shoulder itself rises only 6.48%; global brightening does not pass.
- Each uncoated lobe matches a separately evaluated double-precision GGX scalar reference to less than `3e-7` relative L2 in this fixture. Both backends reject three wrong-finish controls.

These are deliberately chosen bounded model presets, not measured optical constants for all real formulations; pigment, flakes and microstructure still require dedicated validation. See [the image and angular curves](gallery/polymer-finish-lobes.jpg), [the numeric report](../../tools/penumbra/evidence/polymer-native-controls.json), and [how to run it](../../tools/penumbra/README.md).


## Integrated CAD material library

A single new setup captures five material families across six finished bodies and leaves an extra body unassigned. It stores two unique embedded assets and an independent paint clearcoat. Both native backends reproduce beauty PNG and raw EXR exactly after reopening. The wood macro crops show orthogonal grain with equal observed dominant spacing (1.47 mm in the discrete crop), and the FDM layer pitch is recovered as 0.203 mm from the mixed scene. A duplicated wood direction and a missing PLA map both fail the image checker. Stale or duplicate CAD targets and an ignored wood-pigment override are refused; the command preserves source bytes, does not overwrite existing output, and does not deliver a failed batch.

[Run the library](MATERIAL_LIBRARY.md) · [numeric and negative controls](../../tools/penumbra/evidence/material-library-native.json) · [native captures](gallery/five-finish-library.jpg).
