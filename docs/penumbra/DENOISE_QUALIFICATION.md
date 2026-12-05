# Penumbra denoising qualification

`tools/penumbra/checks/check_denoise_quality.py` is an offline acceptance gate for one candidate still-image derivative. It does not filter or write to the source files, activate denoising, change the renderer default, or promise temporal stability.

Supply the captured scene-linear RGBA EXR master, its separate derivative, and a distinct higher-quality reference for **the same scene, camera, sample time, exposure, composition and color space**. Prefer an independently seeded, significantly higher-sample reference and keep its capture receipt. A distinct file or matching metadata alone does not establish a reference’s independence, alignment or provenance. Use trusted SHA-256 pins taken at capture time when available.

```sh
python tools/penumbra/checks/check_denoise_quality.py raw.exr filtered.exr reference.exr \
  --raw-sha256 "$CAPTURE_SHA256" --reference-sha256 "$INDEPENDENT_REFERENCE_SHA256"
python tools/penumbra/checks/test_denoise_quality.py -v
```

The Python command uses NumPy and modern OpenEXR Python bindings (tested with NumPy 2.5.5 and OpenEXR 3.5.5). Its JSON stdout reports input SHA-256 before and after the check, thresholds, every gate and the measurements. Exit 0 means accepted; exit 1 means evidence was inadequate or a quality check failed; exit 2 means invalid inputs.

## What must pass

- **Coverage and transfer:** identical raw/derivative alpha; both are black in RGB at zero alpha (premultiplied master); the reference must have compatible coverage. Scene-linear channels are measured at full value, without per-image exposure balancing, clipping, or tone mapping.
- **Noise:** at least 10% relative linear RGB RMSE improvement on mutually covered pixels by default.
- **Detail:** signed contrast projected onto hard reference RGB edge directions, on adjacent pixels where both raw and reference are at least 99% opaque. By default, at least 32 edges are required, at least 90% contrast is retained at the fifth percentile, and the 95th percentile may not overshoot 135%. This catches blurring, sign reversal, and excessive sharpening despite a possible gain in RMSE. Missing enough edges is inconclusive, never a pass. Calibrate `--edge-floor` to the radiance scale before evaluating a fixture rather than tuning it to pass a candidate. The names and emitted checks expose all configurable thresholds.
- **Preservation:** input hashes must remain unchanged, and the raw master must match the earlier pin when one is provided. If a candidate fails, retain the original master and keep the derivative optional; this tool does not overwrite or delete anything.

Only single-part, bounded scanline EXR input is supported. A flat fixture cannot validate detail; transparency is a separate alpha/zero-RGB check, not an assurance of correct refracted structure or edge quality under partly covered glass. Compare motion and temporally aligned disocclusions separately before approving denoising for a film.

## Evidence at this checkpoint

Seven deterministic tests generate real EXRs and exercise the CLI, including an RMSE improvement that still fails edge preservation, a zero-alpha RGB leak, changed alpha, no improvement, insufficient edges, invalid EXRs, byte-cloned references, and a trusted pin mismatch. All cases leave the source master bytes untouched.

The archived Opus directional-beam holdout provides five actual RX 9070 XT source render/filtered/reference triplets at 408 × 312: low render 48 spp, higher-quality capture 384 spp, both seed 211. This is a useful **archived rejection control**, not a statistically independent reference or new GPU render. With a fixed linear edge floor of `1e-5`, the gate withheld all five prior OIDN derivatives:

- RGB RMSE change ranged from approximately –0.82% to +5.17%, below the 10% acceptance floor.
- The fifth-percentile hard-edge retention ranged from 0.517 to 0.550, below 0.90.
- Alpha and input digests were preserved in all five comparisons. No zero-alpha RGB leak was detected in these particular files.

This is why a seemingly cleaner frame is not enough to enable a denoiser by default. See the [machine-readable archived holdout check](../../tools/penumbra/evidence/denoise-archived-holdout.json).

### Declared camera cuts

The sequence gate optionally accepts `camera_cuts`, a list of first
frame indices of later shots. A declared hard cut is excluded from
continuous-motion/flicker comparisons only; all participating EXRs still
undergo the same file, windows, color metadata and alpha checks. Every
shot must keep at least three frames, so a manifest cannot hide a bad
single transition by isolating it between adjacent cuts. The render
timeline will need to supply this declaration; it is not guessed from
pixels and does not qualify motion blur or temporal denoising in Opus.
