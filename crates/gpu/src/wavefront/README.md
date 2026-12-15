# Render v2 native image host (experimental)

This module provides the native experimental ImageHost for callers to
register explicitly. The standalone command-Session fixture is part of the
separate native qualification change, not a Cargo example supplied by this
core slice.

For both preflight and start, pass `progressive: true` together with
`experimental_executor: "wavefront_v2"` for this image only. Omission leaves
existing executor selection intact. A typed saved `gpu_path` job remains on
the legacy executor, and accepts no experimental override. V2 requests refuse
an absent host or unsupported settings; they do not retry on a different
executor.

Supported subset: untextured opaque flat-normal meshes/face colors, pure
uncoated GGX conductor or genuinely diffuse authored material. Area lights or
one hard directional light and constant ambient, camera lens and Sobol;
raw native OpenEXR and display PNG through existing shared services. Unsupported
combinations are rejected before creating a job identity. Previously saved
native GPU method IDs are not aliased.

The crate/module work uses one sample per host quantum, maximum 1024 px per
axis / 524288 pixels, up to 512 samples and 16 bounces, with geometry and
readback admission. It is not a GPU/Vulkan RT path, a replacement for the
existing browser/CPU producer, or a full new Render workspace. Live previews,
glass, caustics, analytic CAD surface intersections, native materials beyond
this subset, and migration of saved render setups remain separate gates.
