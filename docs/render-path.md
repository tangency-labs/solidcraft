# Progressive product images

This integration is a draft. Final combined CPU, wasm and GPU verification and
full-resolution showcase acceptance remain incomplete. Test descriptions below
state intended coverage, not a claim that every backend has passed.

Native applications can register `solidcraft_gpu::path::host()` alongside the
existing CPU image host. `render.backends` then exposes `builtin/gpu-path` with
Preview/Final, Image, PNG, Pbr, Progressive and Refraction. The browser keeps its CPU image host.
Device discovery follows `SOLIDCRAFT_GPU` and `WGPU_BACKEND`; a device which cannot
create the compute pipeline does not register an available path executor.
The native UI retains a factory for the viewport's selected adapter at installation,
without opening another device or compiling path shaders in Design (including safe-mode startup).
The first entry into Render starts preparation once, asynchronously; if the viewport arrives
later, that installation starts the already-requested preparation. Document changes retain
the pending/ready/failed host, and failures are not retried on each viewport installation.
It opens its independent job device on the viewport's selected adapter,
so software fallback and safe mode do not rediscover a failing hardware driver.
An incompatible explicit GPU policy leaves progressive rendering unavailable there.
A driver that crashes the process while it compiles the path pipeline (#9236) is beyond error
scopes and unwind guards, so a running setup keeps `gpu-path-setup.json` (its adapter key) in the
settings folder and removes it when the setup answers or the app closes normally. A launch that
finds it for the same adapter key leaves the setup failed with that explanation until the user
chooses **Try again**; a driver update changes the key and so tries again.
The path tracer runs on Vulkan, or on Metal on macOS (#3217). On Windows, the viewport
must already use Vulkan: opening a driver that startup deliberately avoided is unsafe.
A Direct3D 12 session offers **Restart with Vulkan** in Render. The same saved choice is
available in **Preferences > Graphics > Graphics API**. The host reads it before creating
any adapter or device. Automatic leaves the choice to wgpu.
Elsewhere, an unsupported viewport backend may reopen the same GPU through Vulkan or Metal.
Where there is no suitable driver or device (Remote Desktop, WARP, older drivers), the path
executor reports itself unavailable and CPU image methods remain usable.

Changing the API records its previous value in graphics.json. Before the first attempted
startup, the host atomically marks that choice as started. Only presentation of the first
frame confirms it. An interrupted attempt restores the previous choice on the next normal
launch; a handled startup failure restores it before retrying. Safe mode, explicit launch
overrides and process-local fallback launches leave a pending attempt untouched. This is
startup recovery, not a timed image-confirmation or post-startup hang watchdog.
Unrelated graphics preference changes preserve the backend and recovery metadata.
The normal quit flow asks about unsaved documents before restart and reopens saved tabs.

On an RTX 4090, D3D12 was never faster:
equal per sample with DXC and about 55% slower with FXC, and it compiles the path shader
at every start (about 82 s with DXC, about 2 hours with FXC), where Vulkan's compiled
pipelines persist between runs.

In the Render workspace, select **GPU path tracing** and samples per pixel before
checking or starting an image. These controls are transient image-job
intent that can also be retained in typed saved setups. Each new saved concept
uses the pending-format mechanism, without manually changing a version number.
The canvas switches between live product preview and a large completed-image result,
with Fit and 100% framing. Fixed-sampling jobs publish an immutable PNG after every
complete nonfinal production pass, using the same transport, denoising and finishing
as the completed image. Partially computed passes are not displayed. The host retains
at most two prepaid snapshots; pinned external snapshots may skip a publication without
stalling final rendering, and this is counted in `preview_retention_skips`. Screen repaints may coalesce fast complete-pass updates.
Provisional PNGs never become exportable results or retained linear EXR masters.
The live canvas of the Render workspace publishes differently: its private session marks its jobs
as interactive (a runtime-only `JobOptions::live_preview`, never part of a request or a saved setup). Such a job
shows pass 1, 2, 4, 8, ... and any pass 50 ms after the previous picture, and a GPU display resolve
packs exposure, tone map, RGB gain, contrast, saturation, vignette and the background or backdrop
into sRGB RGBA8 (within 1/255 of the CPU encoder), so 4 bytes per pixel are read back and no PNG or digest is
made for a provisional picture. Looks, bloom, the photographic stack, X2 supersampling, adaptive
sampling and paged films keep the PNG route. The completed image, exports and every other job keep their PNG and SHA-256.
A client that only waits for the end and exports (the headless `solidcraft-cli render`) marks its session the opposite
way (a runtime-only `JobOptions::no_previews`, likewise never part of a request or a saved setup): the GPU
executor then publishes no provisional pass, so no film readback, tone map, PNG or digest is made per sample, no
preview slot is prepaid, and whole samples chain in one submission. Samples, seed and random streams are
unchanged, so the final PNG, its `png_sha256` and the raw master are bit-for-bit those of a job with previews.
A headless host (`gpu::path::host()`) also leaves the common non-opaque scene program to the first job that
needs it; an opaque scene never does, and on a cold driver cache that program is the larger compile. The
interactive window still builds it before advertising readiness.
Adaptive jobs also publish each complete pilot pass and production iteration. Pilot
images show the pilot mean; those samples remain excluded from the final master.
Production images normalize unfinished sums by their completed iteration count and
retain already finished pixel means. Neither readback nor the optional preview
denoiser writes the production accumulation. Progress labels distinguish pilots
from production iterations because production counts vary per pixel. The host
target includes pilots plus the configured maximum production count.

Adaptive readback reserves one additional float4 plane (16 bytes per pixel). When
denoising is selected, another independently reserved float4 plane supplies a
normalized display input to the same filter; final denoising keeps its original
production input. Final PNG and raw EXR remain identical with preview work disabled.

```json
{"command":"render.start","params":{"settings":{"width":800,"height":600,"exposure_ev":0},"progressive":true,"samples":64,"max_depth":8,"seed":0}}
```

`render.preflight` accepts the same input. It resolves the Progressive capability
to the installed GPU host and validates the captured production representation
under a temporary bounded work reservation. Check creates no job and releases the
reservation afterward. Start validates the same conversions and certificates before
assigning its session/serial/generation identity. Each path device retains at most
one immutable prepared geometry/BVH upload in a single-entry cache keyed by the
exact SHA-256 content fingerprint of the captured meshes, appearances and optical
properties (after `see_through` has been applied), the camera-target rebase origin, and `nested_media`. Re-rendering the
same geometry around the same camera target (orbit/zoom, exposure, tone-mapping,
lighting, environment, denoiser, resolution or sample changes) reuses the uploaded
geometry and BVH storage buffers directly and skips CPU BVH construction; any
mismatch evicts the previous entry before building or uploading the replacement,
and allocation failure or device loss clears the cache immediately. Preflight
validation peeks the cache read-only on a hit without allocating or retaining GPU
state on a miss. Progress
reports complete samples per pixel; a partially computed sample is not counted.
Cancel, status, retained-image ownership and atomic PNG export use the same host
protocol as CPU jobs. Defaults are 64 samples, depth 8 and seed 0; the bounds are
1–65,536 samples and 1–64 events. Sampling controls require `progressive: true`.

Runtime request-only [glass overrides](render-transmission.md) and an optional
[thin-lens camera](render-thin-lens.md) and [clear coat](render-clear-coat.md) are available through those same commands.
Neither adds saved document fields. Positive aperture requires perspective.

```sh
solidcraft-cli render examples/render-path-studio.json --out enclosure.png --progressive --samples 64 --max-depth 8 --seed 0 --width 800 --height 600
```

The CLI explicitly fails if a progressive request has no suitable device. Ordinary
CPU requests retain their prior behavior. GPU PNG export averages linear radiance,
applies saved exposure and the selected tone map (Reinhard by default), then
encodes sRGB once. Runtime `aces_fitted` is described in
[studio lighting](render-studio-lighting.md). A
transparent background uses straight alpha; background color is independent of
illumination.

The original integrator uses software BVH traversal, opaque GGX/Smith/Schlick and
the symmetric diffuse attenuation defined by `render::surface`. Each hit evaluates
the three existing directional studio lights with shadow visibility. Continuation
samples a mixture of cosine-weighted diffuse and visible GGX normals with the combined
PDF. The diffuse lobe gets 0.5 × (1 − metallic) of the uncoated samples, so a
pure metal, which has no diffuse response, spends all of them on its specular
lobe; the density weights the lobes the same way, so the estimate is unbiased.
Russian roulette begins after four hits. There are indirect bounces, but no
environment illumination in the default legacy lighting profile. All legacy opaque colors use
linear-sRGB base color, metallic 0, roughness 0.5, IOR 1.5. Explicit face appearances
take precedence over body appearances.

Explicit optical appearances can now select smooth dielectric reflection,
refraction, Beer–Lambert absorption and ideal thin sheets; see
[the transmission contract](render-transmission.md). Preview opacity remains a
separate scalar-alpha approximation. Opacity below one without an explicit
transmission record renders as the job's `see_through` says: by default as a thin
sheet of glass derived from the look's colour and opacity (opaque above opacity
0.5), or always opaque, per body and per face; see [see-through looks without glass settings](render-transmission.md#see-through-looks-without-glass-settings).
With `see_through: refuse` the path executor rejects it: the refusal names the first
such body (and says when the look is on one of its faces), counts the others and
gives the ways out, glass settings for the body, an opaque look or another
`see_through`. CPU ray tracing has no such fallback and refuses these looks. Runtime
[area lights](render-studio-lighting.md), [sun/HDR environment lighting](render-environment.md)
and [opaque planar color/normal maps](render-runtime-textures.md) are available
through explicit job inputs. They do not add saved document fields. An optional bounded edge-aware a-trous
[denoiser](render-denoise.md) filters progressive and final display images while preserving
raw accumulation. Optional raw scene-linear EXR masters are retained only for completed
images, before display filters. Preview/Image and Final/Image select the same physical
path producer and preserve authored sample/depth/effect settings. Final is a supported
image mode, not an automatic quality preset or a convergence certificate. Optional
`texture_filtering: true` enables the production mip/footprint sampler; omission
preserves the original LOD0 behavior.

Each distinct captured scene builds a BVH over its immutable meshes with a
sixteen-bin surface-area heuristic on triangle centres, parallelized across CPU
cores with Rayon for upper subtrees (at least 4,096 triangles, with parallel
binning at or above 16,384 triangles) while producing the exact bit-for-bit
identical node array and triangle permutation as the sequential build. A
single-entry per-device preparation cache keyed by the full content SHA-256 of
geometry, appearances and optics, the exact camera-target rebase origin, and
`nested_media` reuses the immutable VRAM geometry and BVH buffers across
repeated jobs with identical prepared inputs; CPU upload byte vectors are dropped
immediately after upload, and any mismatch, error or device loss evicts the
cached entry. A split is accepted only when a median split of its
larger side would still keep the tree within 30 levels, the shader's 32-entry
traversal stack; otherwise that node falls back to the median split. Traversal
tests both child boxes at their parent and visits the nearer first. On the
exploded coffee machine at 1080p and 8 samples per pixel, this halves render
time on an NVIDIA GB10 (opaque 4.95 s to 2.49 s, closed glass 5.65 s to
2.79 s) with bit-identical images. Positions are
rebased around the camera target before f32 upload. The upload packs indexed 32-byte position/normal vertices, 16-byte triangle records
(including material IDs), 64-byte resolved materials, four-byte planar patch IDs
and 32-byte BVH nodes. Geometry arrays share one buffer. The progressive executor
requires six storage buffers per stage for geometry, BVH, accumulation,
environment, textures and medium-failure counts; raster device requirements remain unchanged.
Geometry must be within 1e7 mm of the camera target. Opaque and thin-sheet ray
offsets use max(1e-5 mm, extent × 1e-7); closed glass instead retains an anchor
and local displacement with strictly positive intersections, as described in
[closed-glass boundaries](render-glass-boundaries.md). These are bounded preview
precision policies, not a robust CAD intersection oracle.

Each GPU dispatch computes at most 262,144 pixel paths at one sample index. The
worker waits for that dispatch before checking cancellation and issuing another.
A driver wait has a 30-second timeout; cancellation cannot preempt a stalled GPU
dispatch. Encoding yields every four rows. Invalid indices/normals, nonfinite
geometry, excessive dimensions and sampling controls are errors.

The GPU host admits at most 1,048,576 input triangles, 4096 pixels per side and
4,194,304 pixels in all. The actual storage-buffer limit may lower these caps.
The source geometry cap is 128 MiB and the per-host pool is 512 MiB, including
retained PNG leases. Conservative estimates account for CPU BVH construction,
serialized and device geometry, accumulation, readback, RGBA and PNG buffers.
Allocator/driver bookkeeping is not an OS quota. CPU and GPU workers have separate
pools and each retains the established two-entry queue bound; a document still
has at most two live jobs across both executors.

Validation lives in `gpu::path::tests` and engine render job tests. Set
`SOLIDCRAFT_REQUIRE_GPU=1` to make absence of an adapter fail device tests rather
than skip them. The shared viewport crates (`solidcraft-viewport`, `-gpu`, `-egui`) read none of SolidCraft's
variables: its own GPU tests take `VIEWPORT_TEST_GPU` (the adapter policy, as `SOLIDCRAFT_GPU`)
and `VIEWPORT_TEST_REQUIRE_GPU=1` (a missing adapter fails), and CI sets both beside the app's.

On a Linux machine with a GPU, the `software` policy picks lavapipe, but the Vulkan loader still
loads every installed driver, and NVIDIA's driver then holds GPU memory in every test process.
To run the tests as a runner without a GPU does, also set
`VK_LOADER_DRIVERS_SELECT='*lvp*'`: Vulkan then sees lavapipe alone (#10232).

BRDF parity is checked against the f64 oracle with 0.3% relative
plus 2e-5 absolute tolerance. The near-white furnace allows 0.07 absolute error:
the existing single-scattering Schlick model is not a perfectly conserving pure
Lambertian surface, even at IOR 1. Same-adapter determinism compares the actual
linear buffers bit-for-bit; cross-adapter bitwise identity is not promised.

The ignored `path_performance` test builds a 1,048,576-triangle procedural sphere
and measures 1920×1080 dispatches, BVH construction and upload. Select sample count
with `SOLIDCRAFT_PATH_BENCH_SAMPLES` (default 1). Run it explicitly with a clear GPU
timing window; it is excluded from normal CI.

## Clamping indirect light

Polished metal can stay speckled however many samples a render takes: a rare path from
a shiny surface to another and on to a bright light carries far more light than its
neighbours, and the [denoiser](render-denoise.md) leaves smooth metal alone. The
optional `clamp_indirect` job option limits such paths:

```json
{"command":"render.start","params":{"settings":{"width":800,"height":600},"progressive":true,"samples":1024,"denoise":true,"clamp_indirect":8}}
```

- From the first bounce on, each contribution a path adds (the direct light at one
  surface or volume point, or one light, environment or sun hit) is scaled so its
  largest channel is at most the limit, keeping its hue. What the camera's first hit
  adds is never clamped: lights and the environment it sees directly, and the direct
  light where it lands. Anything seen through glass or in a glass reflection is past
  the first bounce, so it is clamped.
- The limit is linear radiance before exposure, from 0.000001 to 1,000,000. Absent or
  null means off; zero is refused rather than meaning off.
- Light that rough, dispersive or thin-film glass connects to a light in a separate pass
  after the path (the optical hard-light connections) is not clamped. Photon caustic
  gathers and the direct light of a rough glass sheet are clamped like any other
  contribution.
- The clamp is compiled only into a separate version of each path program (opaque or
  glass, with or without maps, the optical glass programs and the caustic camera
  program), which the first job that sets it builds once per device and later ones
  reuse. Jobs without it keep the ordinary programs, so their images do not change by a
  single bit: even an untaken branch at the integrator's adds changes how the shader
  compiler fuses them.
- It is biased: it removes light, so it also dims real caustics, glints and bright
  reflections of lights in shiny surfaces. A limit a few times the brightest radiance
  a reflection should show keeps most real highlights; a lower one removes more speckle
  and more real light.
- It changes the path samples themselves, so the raw linear EXR master is clamped too,
  not only the PNG.
- Only the native `gpu-path` executor applies it; non-progressive requests and other
  executors refuse it. Preflight reports it in `options.clamp_indirect` and an
  `indirect_clamp` summary, and a saved GPU setup keeps it in `job.options`.

## Dispatch and device-loss behavior

Each new path job begins with 64 paths. Completed submissions target approximately
20 ms and grow at most twofold, bounded to 64–16384 paths; a short image tail is
smaller. Denoiser guide/filter passes use the same controller. Measured wall time
includes scheduling contention, so this is a conservative responsiveness policy,
not a promised GPU deadline or a substitute for the OS watchdog. Sample/seed and
pixel identities are unchanged by tile boundaries.

Actual device-loss callbacks, uncaptured device errors and failed completion waits
retire that native executor. Existing and new jobs refuse further device work;
preflight/session metadata reports it unavailable without inventing new capabilities.
The application must deliberately recreate a host to recover. Merely registering the
same cached host or opening another document does not advertise it as healthy again.


### Shared index-matched base response

The opaque base lobe uses the same Fresnel limit as `OpaqueSurface`: when the
base IOR is exactly one, the dielectric fraction has no interface reflection at
any angle. A metallic mixture retains its independently weighted conductor
fraction. This applies to the specular term and both diffuse transmission factors.
The existing actual-GPU BRDF oracle checks the limit at normal, oblique and grazing
angles against the f64 surface, including mixed metallic values. Clear-coat and
physical transmission contracts are unchanged by this base-lobe correction.

The normal GPU Samples editor keeps the exact requested count, including values
such as 17 or 31; every complete pass is published. Merely opening a saved setup
does not round its count. **Use previous Render image defaults** retains the
previous power-of-two rounding for an edited GPU Samples value.
