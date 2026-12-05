# Opt-in Penumbra rendering from a saved setup

A typed saved SolidCraft `gpu_path` shot can now opt into the registered experimental Penumbra executor without clearing its job or recreating a looser transient approximation. The selector is request-only; it is not saved and it does not change the default.

```json
{"setup":"Penumbra Material Library","experimental_executor":"penumbra"}
```

`penumbra` is the canonical selector and executor identity. Existing
`wavefront_v2` requests remain valid as an input alias; responses use
`penumbra`. This does not select Penumbra by default or rewrite saved
designs. The wavefront scheduler is still an implementation detail.

Use the request with `render.preflight` or `render.start`. The named saved job owns the camera, frame size, samples, seed, depth, lighting, export options, textures, and coats. The equivalent inline typed GPU setup is supported as well. A second runtime value such as `samples` is refused; edit and save the shot to change it. Raster and CPU raytrace jobs cannot opt into this selection. Without the selector a saved GPU path job still uses the legacy GPU path executor. If the experimental host is missing or refuses a feature, the request fails explicitly rather than quietly using a different engine.

The opt-in Render Workspace's Render and Preflight controls now use the saved samples, max depth, and seed for a clean persisted GPU-path shot when Manual is unchecked. Previously that case used the transient draft's seed, 144 samples, and depth 8. Dirty and manual views retain the transient route. SolidCraft's default renderer is unchanged.

## Reproduce the native transport check

First generate the [material-library demo](MATERIAL_LIBRARY.md) and its portable CAD file. Then run the saved-setup adapter per device:

```sh
SOLIDCRAFT_GPU=hardware cargo run -p solidcraft-gpu --example penumbra_saved_material_setup -- ./library-radeon/material-library.sc ./saved-radeon
SOLIDCRAFT_GPU=software cargo run -p solidcraft-gpu --example penumbra_saved_material_setup -- ./library-radeon/material-library.sc ./saved-software
```

The example exercises schema validation, preflight, retained job preparation, start, completion and PNG/EXR export with the saved shot. Expected evidence is that named and inline setup requests resolve identically, saved settings and embedded appearance data survive, and explicit refusal never turns into a fallback. Testing the native command pipeline does not substitute for a live desktop UI acceptance run.


## Verified result

The actual six-finish CAD scene was accepted on Radeon and software Vulkan from the retained preparation path: 3 saved texture bindings, 1 saved coat, 24 samples, depth 3, seed 121. Named/inline preflights matched, untouched settings and document ownership were verified, and PNG/EXR exports matched the completed frame. Six refusal cases per backend included missing Penumbra, duplicate runtime sample controls, raster and CPU saved jobs, legacy missing, and unsupported denoising with the legacy host still registered. A saved request without the selector still resolves to legacy GPU Path. See [the recorded checks](../../tools/penumbra/evidence/saved-workspace-native.json). The desktop control is wired but still requires a live UI acceptance run.
