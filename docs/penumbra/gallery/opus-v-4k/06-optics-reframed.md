# Opus V — Optical assembly, reframed

Penumbra Render | AMD Radeon RX 9070 XT | 3840 × 2160 native | 96 samples per pixel

## Scene and transport

- 1,204,191 packed BVH triangles; 33 retained dielectric volumes and 11,948 thin-proxy triangles in the prepared render.
- 981 bodies and 1,204,191 source triangles.
- 36 closed-glass assignments across 195,862 source triangles. 30 declare transmissive shadows; this is authored intent, not a caustic count.
- 5 point lights, 2 spotlights, 4 rectangular lights, and environment lighting.
- 104 authored surface bindings and 51 coat assignments. These are not measurements of reflections.
- 796,262,400 scheduled primary camera samples: pixel count × SPP at 1×. Path-depth cap: 16.
- Secondary paths, shadow rays, reflection events, and refraction events were not individually counted. Denoising was off. The resilient contact approximation is enabled.

## Timings

- Preflight: 45.59 s.
- Render launch to completed frame: **170 min 1 s** (includes worker preparation and in-memory encoding).
- File export after completion: PNG 0.11 s; EXR 0.16 s.

### Profiled work

- Trace batches (submission plus completion waits, not GPU-only): 10139.05 s.
- Film color conversion and EXR scanlines: 0.78 s.
- Tile readback and merge: 0.62 s.
- PNG encoding and EXR finalization: 0.52 s.
- Tile buffer reset: 0.08 s.

The slowest full tile began at (1024, 0) px from the upper-left: 257.63 s of trace batches, versus the full-tile median of 34.03 s.
Tile timing measures where cost accumulated, not individual objects. Empty rays commonly terminate sooner; dense textured geometry and paths that reflect or pass through glass can need more bounces and work. These are plausible contributors, not a measured per-object breakdown.

The untouched scene-linear EXR is the master. The JPEG is the display copy.
