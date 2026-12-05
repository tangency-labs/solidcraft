# Opus V 8K region and raw-master qualification

Run `qualify_opus_regions.py` against a **private** receipt directory. Do not
copy real pixel coordinates, diagnostic logs, design data, artifact hashes,
device receipts or raw EXR data into a public PR. Use a protected local
directory outside the repository. This gate is read-only and prints only
aggregate results and safe refusal categories.

1. Copy the original rejected census into the private directory. Freeze a
   manifest **before** dispatching any region. Its schema is
   `penumbra-opus-v-regions-v1`; fields are `required_origins` (all nine
   original failed tile origins, not witness pixel coordinates),
   `rejected_census` (basename), `rejected_census_sha256` (hash of its
   exact bytes), and `job`. The latter contains `build_sha256`,
   `scene_sha256`, `camera_lattice_sha256`, `seed`, `device`, `frame`,
   `tile`, `samples`, `scale` and `sampling`. Hash the actual build,
   prepared scene and canonical full-frame camera/raster contract, excluding
   the per-tile origin from the camera fingerprint. Do not derive a camera
   hash from a screenshot or separately refit a camera for a tile. The
   expected lattice is 7680×4320, tiles 256×128, 64 uniform samples, scale
   1, and actual RX 9070 XT Vulkan. Edge tiles use their actual clipped
   dimensions. A corrected build/scene gets a new identity and new receipts.
2. Run the nine tiles at their exact sample coordinates and read the complete
   native raw float32 RGBA for each tile. A runner should emit its trusted
   receipt from successful GPU readback, not copy the desired values from the
   request. A tile receipt (`penumbra-opus-v-tile-v1`) records `job`,
   `manifest_sha256`, `origin`, `shape` (width and height),
   `pixel_format` (`linear-rgba32f-le`), `phase` (`Completed`),
   `pixel_sample_count`, `sample_ordinals` (0 through 63 exactly),
   `diagnostics` (each of optical, nonfinite, sample, alpha, overflow and
   out_of_bounds must report zero), `linear_buffer` (basename) and
   `linear_sha256`. Do not issue a receipt on capture errors or manufacture
   one from one passing witness per tile.
3. Run `python3 qualify_opus_regions.py PRIVATE/manifest.json region-*.json`
   (list actual basenames explicitly if outside that private directory).
   A pass makes a **new whole raw 8K attempt eligible**, not a final export,
   success report or denoise. This verifier does not dispatch renders.
4. To check a subsequently completed whole-frame raw job, add
   `--master-receipt master.json`. Its schema is
   `penumbra-opus-v-master-v1`; record the same `job` and
   `manifest_sha256`, successful `phase`, complete `tiles_completed` and
   `tile_sample_count`, zero-valued `diagnostics`, `raw_exr` (basename)
   and `raw_exr_sha256`. The verifier independently decodes the single-part
   RGBA32F master with OpenEXR and NumPy, verifies full dimensions, color and
   coverage validity, and compares all nine accepted tiles bit for bit
   against it. Only then is a denoise **candidate** eligible. Apply the
   separate quality, edge, alpha, time-stability and derivative checks
   before sharing; this gate never grants delivery or executes OIDN.

This does not authenticate an untrusted runner, prove production shading,
certify a non-Radeon run, or qualify Opus IV. Integrate the live render
receipt producer separately; renderer progress logs, isolated ray captures
and EXR filenames are not accepted as render evidence.
