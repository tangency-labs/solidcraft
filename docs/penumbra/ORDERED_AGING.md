# Ordered surface aging

Penumbra evaluates the seven existing layer types (rust, patina, dust, grime,
scratches, paint chips and fading) in the native surface closure, not as a
grading or background effect. It reuses the saved/runtime layer contract and
the original GPU mask functions, including world-millimeter anchoring, upward
bias, seed and the precise scratch period. The wavefront BSDF is not the legacy
engine's integrator, so this is not a byte-identical cross-engine beauty claim.

Layers use the captured occurrence and original surface class. Layer order
controls the resulting color, roughness, metallic mixture and remaining
clearcoat. Non-targeted parts and passive render stages are not directly aged;
they can still receive bounced light from aged parts. Global layers leave glass
unchanged and explicit glass/stale occurrence targets are rejected by the
existing scene validator. Explicit brush overrides and fixture caustics are
not qualified in combination with aging. Matte guide capture remains separate
and rejects active aging.

## Native qualification

```sh
cargo run -p solidcraft-gpu --example penumbra_aging -- /tmp/penumbra-aging
python tools/penumbra/checks/check_aging.py /tmp/penumbra-aging
```

On RX 9070 XT and software Vulkan, all seven types changed only their targeted
part under direct-only lighting. Reversing two active layers changed all 299
pixels of that target. Exact repeat, disabled, zero-strength, zero-coverage
and mismatched material-class controls were byte-identical to their respective
controls. Global application changed both working parts without aging the
passive stage; alpha was unchanged in all 16 arms on either backend. A separate
three-bounce run shows energy from an aged neighbor can change a few pixels
on the passive stage even though the direct-only stage was bit-identical.
[Machine-readable acceptance](../../tools/penumbra/evidence/ordered-aging.json).

## Follow-up

Retest all saved targets by cold-reopening a real CAD document, including a
body ordinal change. Verify the complete authored Opus stack once its other
geometry, optics and material admission gates pass.

Add physically purposeful masks without changing the existing enum values,
presets or saved world anchors. To avoid a noise preset masquerading as CAD
wear, edge wear should follow a stable signed-dihedral/curvature and distance
field; cavity grime should come from a separately validated occlusion/cavity
mask with controllable radius in millimeters. Later layers can include water
streaks, fingerprints, and mineral scale, with mask preview, ordering, and
per-occurrence overrides.
