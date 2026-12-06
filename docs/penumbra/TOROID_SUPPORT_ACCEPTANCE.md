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

## Distinct punctual paths and exact saved light replay

The optional bounded distinct-pair witness continues past its first
positive contribution. At fixed receiver, source and shell it keys each
verified path by its ordered entry and exit facets. On strict planar
triangle interiors, the sum of three index-weighted Euclidean segment
lengths is convex. A non-grazing stationary solution is strictly convex:
a null variation must be simultaneously tangent to the facet and parallel
to the segment meeting the exterior endpoint, forcing zero at each
interface. Thus another seed returning that pair does not represent a
second path. The current scout verifies strict-interior intersections and
segment visibility; it does not merge unrelated close paths by tolerance.

The two slots are reset for each source and shell. A third discovered
contributing pair invalidates the film and no partial image is exported.
This is a deterministic audit of discovered paths, not a certificate that
a finite seed search found every path and not a production estimator.
The standard Tiled Final admission and the previous first-path default of
the isolated witness remain unchanged.

```sh
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- NEW_TEST --distinct-roots
# Receiver config contains distinct_facet_pairs: true for the bounded audit.
python3 tools/penumbra/checks/retained_authored_rig.py CAPTURE RECEIVER_CONFIG --archive DESIGN > RIG
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- \
  NEW_OUTPUT GLASS_PACKET SUPPORT_PACKET RIG
```

The two-wedge point-source render equals the sum of two disjoint
spotlight controls (1,728 channel comparisons per adapter, maximum
absolute error 2.3841858e-7 on both RX 9070 XT and software Vulkan).
Reversing the body order and the preferred seed produces the same EXR.
A connected three-prong control exceeds the capacity and is refused on
both adapters, without an EXR.

Older mixed-light receiver configs can have the correct light count
and exact point/spot lamps but different rectangle/environment settings.
The saved rig builder replaces all three declarations directly from the
resolved shot and refuses a directional source rather than dropping it.

For the active 981-body, 1,204,191-triangle Opus V archive, the archive
digest matches a fresh saved-shot extraction. The toroid and support
match the retained pair by stable target and ordered world-coordinate
digest (5,120 and 12 triangles). The panels and environment changed
since the older 701-body snapshot, so the two captures must not be used
interchangeably even though the punctual lamps and this geometry match.

With all seven saved point/spot lights, four rectangles, the saved
environment and four bounded matte receiver partitions (12×4 pixels),
Radeon lights all 48 pixels and preserves EXR bytes under reversal
(`4a729047d04878e021eeaa6513e96cba18f6cca1c80341d15af41ac9a274f6be`).
It also matches the first-contributing-path replay on this receiver:
the new search did not add measurable energy here. In a separate
punctual-only control using the same seven lamps, all 48 pixels receive
refracted light, with mean linear RGB (0.00114125, 0.000423988, 0.00176419).
That control isolates the transmitted contribution; it does not assert
that each individual lamp contributes to this specific receiver.

The retained fixture uses the adopted optical reference material; it
does not identify the alloy or replace the authored scene. The full
archive was re-opened unchanged and normal Tiled Final still refused
the toroid/support crossing (66 packed facets) at both 3840×2160 and
480×270. No full shot was launched, and no contact or admission check
was weakened.

The same current-rig witness also lights 48/48 pixels and preserves
bytes under reversal on software Vulkan
(`43a12404951a7320224f28782c3989cca6ea5e93895dd91cd81c6a5877cc91b5`).
The punctual isolation also preserves bytes under reversal on Radeon.

## Rendering despite uncertified mesh contacts

The strict-profile results above are still reproducible with
`tiled_final_strict_host` (or `penumbra_preserved_contact_gate DESIGN SHOT
--strict`). The normal registered Tiled Final now has a separate
resilience policy:

- Retained closed meshes still undergo the separation proof. A failed
  proof tags only the implicated dielectric mesh volumes for a render-time
  surface approximation (both if two uncertified mesh dielectrics
  interact). Reopened design bytes, mesh vertices, light declarations,
  and material assignments are not modified.
- Those facets use a lossless thin dielectric proxy: Fresnel reflection
  or straight transmission without a tracked volume, volumetric tint,
  or refractive bending. Direct-light visibility treats the proxy as an
  occluder. Unaffected certified glass keeps its existing BSDF. With
  finite lights or no directional source, the normal profile uses ordinary
  visibility rather than a straight-shadow claim it cannot support.
  In particular this is not finite-light punctual caustic parity.
- If an otherwise valid path nevertheless loses its optical side or
  cannot establish a volume exit, only its unresolved continuation is
  absorbed. Previously accumulated radiance is preserved and the sample
  still counts. This does not suppress traversal integrity, resource,
  shader validation, cancellation, or malformed-geometry errors.
- The strict audit, diagnostic contact and caustic witnesses, and
  legacy renderer are unchanged. This policy neither changes the
  document renderer choice nor asserts support for arbitrary analytic
  overlaps or invalid closed meshes.

The current authored 981-body shot on RX 9070 XT is admitted at its
saved 3840×2160 settings and launched at 480×270, eight samples. Native
PNG and finite premultiplied EXR were exported through the registered
engine entry point without changing the saved archive, all four
rectangles, seven point/spot lights, and environment still present.
The 480×270 raw EXR SHA-256 is
`8aac138aaf569bd400ba64939333fa76bdcb4cf10b690249a4413fdbf8a2879c`.
This is a full-scene pilot, not a 4K master.

A second 960×540, 24-spp Radeon pilot also completed at the saved
framing and lighting, including a continuous multi-tile pass and
export. End-to-end probe wall time was 58.16 s. Raw EXR:
`2cdb09568e51ec50b9d5c23ce5b4782f4ab8be46d2b1a7bf6c241dca95cd5bcb`.
Its coverage and all linear channels passed finite/range checks.
The synthetic crossing exports in resilient mode on software Vulkan
and matches its reverse-order EXR. The separated rectangular-glass
control is byte-identical to the physical reference. All nine retained
separation tests pass. No installed desktop default was changed.
