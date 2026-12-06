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
| Nonmetal families | Acceptance distinguishes reflection width, build pitch and direction, grain, rubber response and coat shoulder. Archived Radeon walnut/ABS preserve spatial clearcoat differences. FDM 0.20/0.40 mm survived CAD packaging and CPU-profile validation. | New native rendered FDM and complete matched native qualification across all five families remain pending. |

## Checkpoint lineage

The native source was developed against upstream `0cd36f5a03a9a826bc1e9e6dffa4e7153f618ef4`. Experimental historical patches record alternative baselines and some mutually exclusive ideas. The exact combined draft and current upstream main still require their own CI and compatibility runs. The gallery was generated from previously captured results, not from an unverified claim that this exact combined revision passed the production suite.

## How to verify

1. Review the [source index](../../tools/penumbra/README.md) and build the desired native example using the repository Rust toolchain.
2. Run both a physical hardware Vulkan lane and software Vulkan. Keep the two results distinct. For each, save the scene, renderer settings, sample budget and actual device metadata.
3. Compare raw EXR and tone-mapped derivatives separately. A same-image claim means exact bytes or a recorded numerical tolerance, not visual inspection alone.
4. Start with self-contained CAD examples. The legacy Opus probes which accept a user-supplied authored project or flux directory do not grant rights to any external content.
