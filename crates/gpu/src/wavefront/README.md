# Render v2 native image host (experimental)

The existing example/fixture CLI is useful for algorithm research. This separate
entry point exercises the real SolidCraft ImageHost and command Session with
a captured ProductScene. No desktop or browser bootstrap registers the new
executor automatically. Use the example only to opt in.

    SOLIDCRAFT_GPU=hardware cargo run --locked -p solidcraft-gpu --example render_v2_image_job -- NEW_OUTPUT_DIR

The smoke registers both the legacy GPU image host and Wavefront V2, then
builds an authored CAD solid and executes preflight, start, status and export.
For both preflight and start, pass `progressive: true` together with
`experimental_executor: "wavefront_v2"` for this image only. Omission leaves
existing executor selection intact. A typed saved `gpu_path` job remains on
the legacy executor, and accepts no experimental override. V2 requests refuse
an absent host or unsupported settings; they do not retry on a different
executor. The example verifies these cases, compares both exports with
retained bytes, and checks that rendering did not replace the CAD document.

Supported subset: untextured opaque flat-normal meshes/face colors, pure
uncoated GGX conductor or genuinely diffuse authored material. Area lights or
one hard directional light and constant ambient, camera lens and Sobol;
raw native OpenEXR and display PNG through existing shared services. Unsupported
combinations are rejected before creating a job identity. The example uses its
own Session, and previously saved native GPU method IDs are not aliased.

The crate/module work uses one sample per host quantum, maximum 1024 px per
axis / 524288 pixels, up to 512 samples and 16 bounces, with geometry and
readback admission. It is not a GPU/Vulkan RT path, a replacement for the
existing browser/CPU producer, or a full new Render workspace. Live previews,
glass, caustics, analytic CAD surface intersections, native materials beyond
this subset, and migration of saved render setups remain separate gates.
