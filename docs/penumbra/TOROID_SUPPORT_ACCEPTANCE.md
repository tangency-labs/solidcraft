# Toroid and cradle: retained-pair qualification

This is an explicit Penumbra Tiled Final experiment for an isolated pair,
not the default renderer and not a complete Opus V shot. Neither the
design, the retained vertices, nor the saved lighting are rewritten.

## What is certified

- **Geometry:** the registered host certifies the closed shell and the
  axis-aligned twelve-facet support, and nominates them by unique body
  identity. Adaptive exact contact predicates operate on represented
  traversal geometry. An independent one-sided vertex or edge contact is
  rejected even if a separate facet crosses the support. Merely touching
  the extension of a support plane, outside its face, is not that event.
  This proof is deliberately narrower than arbitrary solid overlap.
  See [Shewchuk](https://www.cs.cmu.edu/~quake/robust.html),
  [Woop, Benthin and Wald](https://jcgt.org/published/0002/01/05/), and
  [pbrt's rounding-error analysis](https://pbr-book.org/4ed/Shapes/Managing_Rounding_Error).
- **Material:** the nominated support uses the same absolute complex
  refractive index and single-scatter GGX for its exposed and immersed
  regions, with incident IOR 1 in air and the glass IOR in the shell.
  Direct-light evaluation and continuation use compatible densities.
  The exposed support samples panels uniformly until the optional
  glossy proposal can share the split ray origin. Other surfaces and
  other hosts keep their existing shading. [Walter et al.](https://www.cs.cornell.edu/~srm/publications/EGSR07-btdf.html)
  and [the complex Fresnel reference](https://pbr-book.org/4ed/Reflection_Models/Specular_Reflection_and_Transmission)
  derive the separate geometry and Fresnel terms. The saved appearance
  does not specify measured n/k; [Johnson and Christy's Ti data](https://doi.org/10.1103/PhysRevB.9.5056)
  is an explicit thin-film reference proxy, not identification of the
  authored alloy or an RGB-to-spectrum conversion.
- **Lighting:** the four authored rectangles and environment are replayed
  in the registered contact host with glass transmission intent intact.
  A separate, bounded retained receiver witness reads the mixed saved rig
  and checks order and receiver partitioning. That witness only accounts
  for the first verified punctual branch per source/shell; it is not an
  all-root or unbiased full-flux caustic estimate. Standard mixed
  point/spot transmission remains a refusal. [MNEE](https://doi.org/10.1111/cgf.12681)
  and [specular manifold sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular)
  explain why distinct convergence basins require separate contributions
  and correct weighting rather than just increasing spp.

## Reproduce on AMD Vulkan or software Vulkan

Give each example a new output directory. Packet files are retained
`PENCERT1` world32 geometry, not an edited or decimated CAD mesh.
The optional captured shot argument is JSON with
`.setup.job.options.lighting` containing the saved lights.

```sh
cargo test -p solidcraft-gpu --lib retained_separation::tests
cargo test -p solidcraft-gpu --example penumbra_tiled_delta_mesh retained_receiver_partition_contract
python3 -m unittest discover -s tools/penumbra/checks -p test_curved_conductor_reference.py -v

cargo run -p solidcraft-gpu --example penumbra_tiled_curved_contact -- \
  NEW_PANEL_OUTPUT GLASS_PACKET SUPPORT_PACKET CAPTURED_SHOT_JSON
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- \
  NEW_WITNESS_OUTPUT GLASS_PACKET SUPPORT_PACKET WITNESS_RIG_JSON
```

For a high-sample diagnostic, set `PEN_CONTACT_FIXTURE_WIDTH`,
`PEN_CONTACT_FIXTURE_HEIGHT`, and `PEN_CONTACT_FIXTURE_SAMPLES`. The
isolated fixture runs three jobs (declared spectrum, reversed order,
alternate index). `PEN_CONTACT_FIXTURE_TIMEOUT_SECONDS` bounds each
wait (90 by default, up to 900), and a failed wait requests cancellation;
it does not relax admission or sample limits. Set
`PEN_CONTACT_FIXTURE_SEED` to an independent value for denoising
comparisons (default 1371). Keep framing, lighting, and the linear
coverage contract identical; two seeds are not a substitute for an
analytical lighting reference. To leave space around the whole support,
set `PEN_CONTACT_FIXTURE_FOV` in radians (default 0.48). A value of 0.55
keeps the existing viewing angle while widening the framing. For retained
inputs only, `PEN_CONTACT_FIXTURE_CAPTURE_ONLY=1` writes one image after
admission checks; it expressly skips the order and alternate-index
controls and does not report fixture qualification.

Choose the Radeon adapter with `DRI_PRIME` on a multi-GPU machine.
For software Vulkan set `SOLIDCRAFT_GPU=software` with the software ICD
available. The witness config accepts `receiver_partitions: 1, 2, or 4`,
as an alternative to the older boolean `split_receivers`. Each partition is
a coplanar strip of the same receiving surface, not additional area.
The reverse run changes both receiver declaration order and body order.

A passing isolated pair is not sufficient to enable ordinary mixed-rig
Final. Physical material data for the real support and a qualified
punctual caustic estimator remain outstanding. Keep the saved shot and
the default admission unchanged.

## Verification on Andrómeda

- All nine retained-separation tests, the receiver partition contract
  test, and three independent complex-Fresnel/GGX tests pass.
- A 273×167, 4-spp retained pair with all four saved rectangular sources
  passed on RX 9070 XT and software Vulkan. Reversing body order leaves
  the EXR byte-identical on each adapter; varying the declared spectrum
  changes the image. Radeon master: SHA-256
  `5bce3d0cbbcbb4d60328ed36ca8f0a85b615f4b2059ab41d24eb910b65413b22`.
- The mixed authored rig witness sees the refracted contribution in all
  48 pixels with the receiver divided into four strips, on both adapters.
  Both reverse-order captures are bit-identical to their respective
  forward captures. Radeon also matches the previous one- and two-strip
  references byte for byte (`4a729047d04878e02…`). Do not infer bitwise
  cross-adapter equality or complete flux from these checks.
- A 64-spp Radeon replay of the same isolated pair also passed; its
  master is identical when body order is reversed (SHA-256
  `6f7eb4360e9dcfdc5a83ddf8ebc450a6a125b57602c4a8ce870dc925a02a493b`). No denoiser was applied.
- At 576×352 and 512 spp (seed 1371), Radeon completes all three
  isolated diagnostic jobs. The forward and reversed raw EXRs match
  byte for byte; the alternate optical constants change the image.
  Raw SHA-256:
  `de0256c0e72c1118724e457dfedef1fd64cbbc2a0cebca1f0680337e26f4206a`.
  No zero-coverage RGB leaks or non-finite channels were found.
- Against that independent-seed, higher-sample comparison, a 96-spp
  capture (seed 94031) with edge-protected OIDN 2.5.1 CPU improved
  linear RGB RMSE by 1.80% (below the 10% gate) and failed the
  contrast/false-color checks. Alpha and raw masters were unchanged.
  The higher-sample image is not ground truth and the failure does
  not isolate the source of the remaining error. Do not select this
  denoised derivative or change the default.
- A separate 480×294, 384-spp one-image capture at 0.55 radians
  shows the entire support. Nonzero EXR coverage has a nine-pixel
  lower margin; the tighter diagnostic had coverage on the bottom
  row. No light, geometry, viewing direction, or material was
  changed. Capture-only is not an additional qualification run.
  Raw SHA-256:
  `012598f99d7ce8aa45aacc1d85cbcf1b26bdc7e615604fe2cedd8236c8ef3bc5`.
