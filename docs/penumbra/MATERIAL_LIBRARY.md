# CAD material library: experimental batch workflow

This is one native, runnable block for five editable starter finishes. It applies all assignments to a copy of the input design, stores one named setup, and writes a new self-contained SolidCraft container. The experimental renderer opens that container without any external texture dependency. It does not activate Penumbra in the shipping UI.

| Profile ID | What the batch authors | Specific limits |
|---|---|---|
| `plastic_matte` | Opaque dielectric with a matte molded-plastic starting roughness and optional pigment. | Not a measurement of a particular formulation; no subsurface transport. |
| `printed_pla` | Opaque PLA-style surface and embedded planar normal map with explicit layer pitch in mm. | Shading relief, not displacement or arbitrary nonplanar projection. |
| `matte_rubber` | Opaque rough dielectric with a subdued matte starting finish. | No elastic, translucent, or abrasion model. |
| `coated_paint` | Editable base pigment and a separately saved clearcoat layer. | No metallic flakes or multilayer spectral pigment model. |
| `wood_satin` | Embedded procedural grain in a chosen grain frame, on an opaque dielectric base. | Procedural rather than scanned wood; no end-grain switching or physical pore displacement. The base-color map owns the pigment. |

## Run the whole material block

```sh
python3 tools/penumbra/generate_finish_assets.py ./finish-assets --pitch-mm 0.20
SOLIDCRAFT_GPU=hardware cargo run -p solidcraft-gpu --example penumbra_material_library -- demo ./finish-assets ./library-radeon all
SOLIDCRAFT_GPU=software cargo run -p solidcraft-gpu --example penumbra_material_library -- demo ./finish-assets ./library-software quick
python3 tools/penumbra/checks/check_material_library.py ./library-radeon ./library-software
```

The example writes one scene containing all five finishes, a second wood coupon at 90 degrees, and an untouched control body. The beauty render and linear EXR repeat exactly after reloading the saved document. The test verifies both wood directions, unchanged dominant wood pitch across orientations, and the print pitch directly from the rendered EXR. These controls check that different finishes reach the native renderer together, not just that they have different labels.

## Apply to your own design copy

```sh
cargo run -p solidcraft-gpu --example penumbra_material_library -- apply INPUT.sc plan.json ./finish-assets NEW_OUTPUT.sc
```

The demo produces a complete reference `material-plan.json`. Its target IDs belong to the demonstration only. For a different design, use SolidCraft’s `render.scene` inventory to populate each exact body `name` and `stable_target`. Set the intended `kind`; only FDM and wood take a `frame` with `origin`, `u` and `v` in scene millimeters. The FDM U span must cover four physical layer periods (0.80 mm at 0.20 mm pitch). The wood frame spans one tile and controls the grain direction. A `pigment` override is optional for the scalar finishes and rejected for wood because its base-color map is authoritative.

The tool refuses stale targets, duplicate assignments, incompatible overrides, optical/per-face replacements, altered asset digests, and existing destination files. It does not overwrite the source project. It checks untouched bodies and visible geometry before export. Continue to treat this as a qualification path until the same behavior is exercised from the application’s renderer selector and on representative production designs.

## Authored scalar metallic under one clearcoat (opt-in)

The experimental `tiled_final_host_with_layered_metallic` preserves an
authored scalar metallic value without snapping it to pure metal or
diffuse. The existing per-triangle opaque/optical word uses a negative
sign for this checked opaque mixture; positive IOR still means optical
and zero still means the prior opaque route. The base combines the
dielectric and conductor closures; an optional shared isotropic coat
is evaluated once. The normal bounce samples cosine, base VNDF and
coat VNDF using the full mixture PDF and does not retry null events.

A directional one-bounce fixture renders 16 linear masters per adapter.
Six exact PNG/EXR control pairs preserve zero-coat, stock endpoint and
body/face provenance. Three intermediate weights with and without coat
match independent linear combinations of the rendered pure endpoints:
maximum error 1.91e-7 Radeon and 1.61e-7 software Vulkan, with exact
alpha and visible coat response. The stock host still rejects authored
mixtures; this host still refuses transmission, texture maps, aging,
flakes and metal-energy compensation. The native controls do not yet
qualify multibounce statistical convergence, broader PBR combinations
or the desktop. No change to a default or saved material.

The experimental layered host advertises PBR but not refraction; the
ordinary host still advertises its independently qualified refraction.
The native fixture verifies the capability distinction on both devices.

A second, non-distributed CAD assembly passed unchanged full preparation
and an initial 480 × 320 Radeon still with all 1,317,152 triangles. This
is a small visual regression case for the geometry budget and authored
opaque finishes, not a dense 4K/8K, animation, or optics qualification.
