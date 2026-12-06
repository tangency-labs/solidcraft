# Tiled final film

Penumbra's explicit native final-film API takes a resolved product scene and
streams a full-resolution, scene-linear RGBA32 master. It is not the Render
Workspace's interactive job route and does not change saved presets, the default
engine, or the legacy job's single-image limit.

- Output dimensions use SolidCraft's existing 8192-side / 33,554,432-pixel
  envelope. This includes UHD 4K (3840×2160) and UHD 8K (7680×4320), not DCI 8K.
- At 2×, UHD 8K actually traces a 15360×8640 grid. The four independently sampled
  subpixels are averaged in linear, coverage-premultiplied RGBA before any
  tone mapping or compositing. There is no upscaling or frame interpolation.
- Default tiles are 256×128 **output** pixels. Peak active path slots at 2× are
  131,072 regardless of output size; the CPU assembles one horizontal band
  (15 MiB for UHD 8K with the default tile shape), plus the current tile's
  readback and the sink's row buffer. This is not a bound on total process memory:
  the scene, driver's allocations and output/storage cache are separate.
- A single BVH, scene upload, texture allocation and pipeline set are prepared
  for the frame. Projection, Sobol/path/lens seeds, spectral band selection and
  texture footprints address the global sampled raster. Only dispatch and
  accumulation use local tile coordinates. A partial edge tile follows the
  same sampling contract.
- The streaming EXR writer preserves the existing FLOAT32, linear-sRGB/D65
  premultiplied master format. It refuses out-of-order, invalid or incomplete
  scanlines. The example uses a temporary sibling and publishes only a completed
  file, without overwriting an existing master.
- The path retains Standard scene admission. It does not silently disable
  unsupported settings, and does not yet include a desktop job adapter,
  progressive thumbnail, denoiser, or Opus qualification.

## Reproduce

```sh
cargo run -p solidcraft-gpu --example penumbra_high_resolution -- /tmp/penumbra-tiles
python tools/penumbra/checks/check_hires.py /tmp/penumbra-tiles
cargo run -p solidcraft-gpu --example penumbra_high_resolution -- /tmp/penumbra-4k 4k
python tools/penumbra/checks/check_hires.py /tmp/penumbra-4k/native-2x.exr --large 4k
cargo run -p solidcraft-gpu --example penumbra_high_resolution -- /tmp/penumbra-8k 8k
python tools/penumbra/checks/check_hires.py /tmp/penumbra-8k/native-2x.exr --large 8k
```

The small test uses a sloped, partially covered edge and a finite-aperture camera
at eight samples per subpixel. It checks full EXR bytes against the existing
monolithic renderer at nominal and doubled resolution, exact independent
linear 2× reconstruction, mismatch refusal, and cancellation between rows.
The UHD runs are one-sample-per-subpixel throughput and coverage checks on
one procedural triangle. They do not measure final Opus quality or throughput.

## Native results

At eight samples per subpixel on both the RX 9070 XT and software Vulkan, the
tiled 87×49 and 174×98 raw masters were byte-for-byte identical to their
monolithic counterparts. Independent RGBA reconstruction exactly matched all
4,263 output pixels of the 2× render, including fractional edge coverage.

| Output | Traced grid | Tiles | Radeon render + EXR | EXR size |
|---|---:|---:|---:|---:|
| UHD 4K | 7680×4320 | 255 | 0.613 s | 132,745,587 bytes |
| UHD 8K | 15360×8640 | 1020 | 2.278 s | 530,911,347 bytes |

These timings are for the one-triangle fixture, including writing each EXR.
The independent checker read and validated all 33,177,600 8K pixels; it found
8,168 pixels with partial coverage.
See [machine-readable evidence](../../tools/penumbra/evidence/tiled-final-film.json).

## Integration gates

1. Add an explicit native final-output job that preflights scene+paths+disk,
   emits bounded preview/progress, and commits a private spill artifact only
   on completion. Do not retain both a half-gigabyte master and its working
   film in the interactive frame cache.
2. Validate physical material and glass seams, and HDR and optical profiles as
   each production feature becomes eligible. Keep the existing stricter
   scene limits in place until the individual gates pass.
3. Add a separate image-wide or overlapped denoised derivative, then qualify
   temporal edges on an Opus motion sequence. Keep raw masters immutable.
4. Only then run the original complete scene at 4K Final, followed by 8K and
   the 60-second 4K showcase. No upscaling or synthetic image substitutes.

## Dense geometry capacity

Tiled Final admits up to 1,250,000 triangles, subject to a negotiated storage
binding of up to 256 MiB and a 2 GiB work estimate. A shared, physical
host-memory ledger and the packed-buffer checks still apply. The normal host
and older 750,000-triangle benchmark retain their existing caps.

On Radeon RX 9070 XT, the synthetic 511-body / 1,250,000-triangle fixture
completed at 7680×4320, 2× supersampling, 2 spp (8 subpixel paths per
output pixel), with decoded PNG and a matching full-window linear RGBA EXR.
Preflight estimated 1,841,185,696 bytes. The 1,250,002-triangle case refused.
Software Vulkan negotiated only 128 MiB per binding, correctly refused the
1,250,000-triangle tier, passed 8K 2× preflight at 800,000 triangles and
rendered that fallback fixture at 513×289. This is a geometry and film test,
not an optical quality or performance claim.

```sh
PENUMBRA_CAPACITY_8K=1 cargo run --release -p solidcraft-gpu --example penumbra_tiled_scene_capacity -- /path/to/new-results
```

With the same 603-body Opus V derivative, the 4K native check passed beyond
the old geometry refusal but still refused the bounded optical placement.
No complete Opus V frame was emitted.

## Dispersed optical placement

Tiled Final accepts certified closed meshes and the exact axis-aligned box
subset up to 2,048 mm from the camera target. Local shell spans do not grow:
1,024 mm for retained meshes and 512 mm for boxes. Shell topology, eye
exclusion, exact interfaces and inter-object separation remain mandatory.
The older diagnostic and interactive profiles retain their previous limits.

Thirteen closed-mesh regressions passed, including translation-invariant
plane IDs and refusal for an interior eye, oversize shell and out-of-range
placement. Radeon rendered all 98 Opus V additions together, including six
glass bodies at the optical bench and circuit. Full original-derived Opus V
still refuses an authored self-contact; on the explicitly separate M2
candidate it reaches the original toroid/cradle contact. Stable occurrence
identities were matched before and after the additions. Neither candidate
has started a full native render.

A separate controlled 50-body fixture expanded matching geometry and camera
by 16×, keeping absorption optically equivalent. Glass spans over 2.0 m in
X. Radeon and software Vulkan each completed this pass; reversing input body
order produced byte-identical PNG and EXR on both. Compact vs. distributed
linear RGB RMSE was under 0.000036; changing just the 50th body's tint
changed 1,014 linear RGB pixels. A wider out-of-envelope scene still refused.
These tests do not admit nested or crossing media.

```sh
cargo run --release -p solidcraft-gpu --example penumbra_tiled_optical_50 -- /path/to/outputs/radeon
# Repeat on a software-Vulkan adapter into /path/to/outputs/software.
python3 tools/penumbra/checks/check_distributed_optical.py /path/to/outputs
```

### Finite rectangle bounds

A rotated rectangle may overlap an optical body's axis-aligned bounding
box while its plane is strictly separated from that entire box. Tiled
admission now accepts that provable case, using a conservative represented
coordinate margin; a rectangle that touches or straddles the box remains
refused. Punctual validation and material transport are unchanged. The
rotated separated case produced native PNG and EXR on Radeon and software
Vulkan, and the crossing control refused. This fixes two conservative
chicane-light overlaps without moving glass or changing the authored rig.

### Compensated retained-mesh crossing

For Tiled Final mesh glass, projected edge tests take into account an
absolute F32 uncertainty related to the camera-relative coordinate extent.
When the sign can be ambiguous, the existing compensated triangle solver
determines both eligibility and the travel distance. Standard Preview's
legacy selection remains unchanged. This corrects the class of missed
entries isolated by the distant curved-lens Opus V witness. No missing
path is replaced with black or discarded.

Compared with the preceding native build, eight matched raw EXR controls
per backend retained alpha exactly; worst linear RGB RMSE was under
0.00000000010 and peak channel change under 0.00000003. The 50-body
dispersed and body-order checks still passed on Radeon and software Vulkan.

## Explicit raw-only tiled scanlines

`render_tiled_linear_scanlines` applies the normal Tiled Final optical,
geometry, device-binding and tile admission rules, then additionally
accounts for one shared scanline band and encoder row. It does not keep
full-frame RGBA, PNG or EXR allocations. The caller must keep its sink
unpublished, discard it on errors or cancellation, and publish only
after finishing the EXR. The qualification example opens a new staging
file, syncs the complete output and links it without overwriting an
existing destination. An unrelated staging file survives a failed
exclusive open. This path is not a desktop executor or a resumable job.
On Unix the example syncs the completed file before linking it and
syncs the destination directory both before and after removing the
owned stage. Other platforms keep the exclusive link without a
directory-durability claim. The export accepts the caller's cancel
token through rendering, writing, and the final check before linking.
Once the link succeeds, directory sync and stage cleanup finish rather
than undoing the published master. The example does not wire OS signals
to the token. Before production delivery, wire cancellation from the
actual job and validate recovery after interrupted writes, device loss,
and failure between publication and staging cleanup. A
resume receipt must bind checkpoints to the immutable shot, film plan,
integrator/build and sample ordinals; never promote an incomplete master.

The 287 × 151 fixture at true 2x traced arbitrary 37 × 31 tiles and
wrote an EXR bit-identical to the ordinary hosted tiled frame on Radeon
and software Vulkan. Cancelling after the first row produced no
complete master, and requesting the unsupported denoiser reached no row
callback. The separate `penumbra_tiled_image_host OUT_DIR raw-8k`
synthetic opaque fixture used RX 9070 XT to stream 7680 × 4320 at true
2x (15,360 × 8,640 traced, 1,020 tiles, one sample, 11.045 s). The
530,911,347-byte raw EXR passed an independent, bounded scan of all 4,320
rows, including offsets, coverage, non-finite radiance and zero-alpha
color leakage. This qualifies the file path on simple geometry only.
Dense-scene bindings, layered optics, denoise and Opus 8K are still
independent gates; do not broaden them on the strength of this result.

## Device-budget geometry qualification

The opt-in `tiled_final_host_with_device_geometry_budget` no longer
uses the fixed 1,250,000-triangle policy. Before packing, it computes
independent bounds from the negotiated triangle and BVH-node binding
sizes and the host working-memory budget. The combined scene, per-tile,
film, HDRI, textures, material/optical validation, and encoding checks
are still applied. The legacy path and existing regular and fixed-origin
hosts keep their existing behavior. Raw Tiled Final scanlines retain the
fixed policy by default and can independently opt in via
`FilmPlan::with_tiled_device_geometry_budget`. The ordinary scanline API
rejects this option. This is a geometry admission policy only; raw
scanlines still apply optical, tile, host-memory and per-binding checks.

The RX 9070 XT negotiated a binding envelope permitting an early
triangle bound of 1,864,135; a 1.32 million-triangle synthetic scene
passed admission (914,628,380 estimated bytes) and rendered a native
97 × 61, one-sample EXR. Independent decoding found 2,828 covered pixels
and no color at zero alpha. The old policy rejected exactly that
scene, and the new policy rejected a 1.90 million-triangle control.
Forced llvmpipe safely refused the 1.32 million case under its smaller
932,067-triangle binding-derived ceiling. These are maximum individual
bounds, not promises for any scene: the combined memory ledger may
reject at a lower count depending on the scene and film request.

This does not add paging, mesh instancing, shared prepared-scene
leases, desktop registration or ordinary-host migration. To go beyond
one binding, partition immutable geometry/BVHs without dropping
geometry and compare a global nearest event against independent CPU
and single-buffer references. Then qualify the bounded host leases and
memory peak for larger films and animation.

The separate sample-count-independent `check_hires.py --audit-master`
mode streams native planar Float32 4K or 8K masters row by row. It checks
a contiguous scanline layout, declared linear sRGB and square pixels,
finite values, coverage and zero RGB behind transparent pixels, with an
optional independently supplied SHA-256. It accepts genuine fractional
alpha without assuming the synthetic four-sample 2x lattice.
Under optimized Python, it audited all 33,177,600 pixels in the pinned
native synthetic 8K master and 8,294,400 in the archived synthetic 4K
master. This confirms file integrity and metadata, not sample quality,
denoising or full Opus certification.
