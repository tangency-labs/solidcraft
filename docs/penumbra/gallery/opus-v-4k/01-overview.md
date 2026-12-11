# Opus V — Overview

Penumbra Render | AMD Radeon RX 9070 XT | 3840 × 2160 native | 64 samples per pixel

## Scene and transport

- 981 bodies and 1,204,191 source triangles.
- 36 closed-glass assignments across 195,862 source triangles. 30 declare transmissive shadows; this is authored intent, not a caustic count.
- 5 point lights, 2 spotlights, 4 rectangular lights, and environment lighting.
- 104 authored surface bindings and 51 coat assignments. These are not measurements of reflections.
- 530,841,600 scheduled primary camera samples: pixel count × SPP at 1×. Path-depth cap: 16.
- Secondary paths, shadow rays, reflection events, and refraction events were not individually counted. Denoising was off. The resilient contact approximation is enabled.

## Timings

- End to end: **35 min 27 s** (archive open, preflight, render, in-memory encoding, and export combined).
- Separate stages were not instrumented for this already-running render.

Observed late-run progress ranged from 2.1 to 12.5 tile-samples per second between log updates (not per-object or pure GPU time). The slowest observed window ran from 55% to 55%. No per-event cause was measured.

The untouched scene-linear EXR is the master. The JPEG is the display copy.
