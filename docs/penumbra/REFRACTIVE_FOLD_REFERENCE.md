# Finite-source refractive fold and partially occluding support

The previous reference was a reflecting cylinder under collimated light.
This new control is a 2-D circular cross-section of a cylinder with a
finite line emitter, two Snell refractions, polarization-resolved
Fresnel transmission, Beer attenuation and a partial opaque stop in front
of the detector. It isolates the first-through two-transmission family:
energy reflected into other paths or absorbed is logged as outside this
family, not counted as lost energy of a full light-transport solver.

The finite emitter spans [-0.16, 0.16] at y=3 in units of cylinder
radius. At each source position the emission distribution is uniform in
signed projected impact parameter b in [-0.95, 0.95] (not a Lambertian
source). The glass index is 1.52, extinction 0.20 per radius, detector
y=-1.55, and the stop spans x=[0.18, 0.24] at y=-1.22. This deliberate
asymmetry prevents a symmetric error from cancelling on the detector.

## Two independent paths to the answer

- **Inverse:** write the exit point and outgoing direction in terms of
  incidence, refraction and emitter angles. Find the two bracketed
  turning points of the analytic map; split at their boundaries, the
  stop edges, and each detector bin crossed by a branch. Integrate
  polarized power over each source interval with Gaussian quadrature.
  The bin integral remains finite when the pointwise Jacobian is
  singular. This is a fixed fixture, not a proof of exhaustive root
  isolation for arbitrary geometry. A fourfold denser turn-bracketing
  grid gives the same bin results to eleven decimal places.
- **Forward:** construct the ray from Cartesian vectors, solve the
  ray/circle equation, apply vector Snell with Fresnel amplitude-to-power
  conversion and an independently determined chord, then accumulate in
  the receiver or stop. It never uses the inverse roots. Both methods
  use the same midpoint strata along the emitter line so the comparison
  isolates angular integration as opposed to emitter discretization.

Across 24 source strata and 8,192 forward rays per stratum (196,608
rays), the inverse reference deposits **0.546166585** of incident
energy; **0.069806810** is blocked, **0.384026604** leaves the chosen
family and no transmitted rays land outside the detector. The forward
reference deposits **0.546153574**. Largest absolute discrepancy in a
finite bin is **3.447e-5** of incident energy. Keeping just the central
branch misses **39.026960%** of what reaches the detector **in this
synthetic fixture**, not 39% from the real toroid. Masks, Fresnel and
attenuation change the missing fraction relative to the reflective test.

```sh
python3 tools/penumbra/reference/refractive_fold_reference.py
python3 -m unittest discover -s tools/penumbra/reference -p 'test*fold_reference.py' -v
```

## Implications for Penumbra

1. **Numerical and physical reference first.** Repeat this comparison on
   mesh geometry, with receiver masks, point/spot cones and actual
   path visibility. Then compare a mesh forward reference against the
   retained toroid. The current native witness is deliberately not a
   full-flux estimator.
2. **Punctual smooth chains:** use the constrained solution of
   [Manifold Next Event Estimation](https://doi.org/10.1111/cgf.12681)
   as a seed baseline. For general roots compare
   [Specular Manifold Sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular).
   Repeated Newton seeds finding the same path do not add physical
   energy. For stochastic root selection estimate the reciprocal of
   the complete basin probability with fresh trials, do not condition
   the first proposal on success, and do not silently cap the
   reciprocal trial at a fixed count. A resumable queue bounds each
   dispatch, not the mathematical expectation. Leave point and area
   ownership disjoint initially; combine overlapping estimators only
   with compatible path densities and MIS.
3. **Rough metal and alternative estimators:** the
   [slope-space method](https://rgl.epfl.ch/publications/Loubet2020Slope)
   treats a single rough specular event, not both glass interfaces.
   Compare it separately at the support. Use the
   [Smith multiple-scattering random walk](https://jo.dreggn.org/2016_microfacets.pdf)
   to measure higher-order conductor effects in a white furnace before
   adding a second material closure. Do not infer an oxide or a coating
   thickness from authored RGB; [thin-film interference](https://belcour.github.io/blog/research/publication/2017/05/01/brdf-thin-film.html)
   needs an explicit layer. [SPPM](https://graphics.ucsd.edu/~henrik/papers/sppm/)
   offers a separate progressive reference with finite-radius bias;
   [VCM](https://doi.org/10.1145/2366145.2366210) is a larger integration
   with common-measure MIS, not a local replacement for the bounded
   scout.

Do not change Tiled Final admission or claim that Opus V renders
correctly under all authored lights on the strength of this reference.

## Radeon replay and root-selection experiment

```sh
cargo run -p solidcraft-gpu --example penumbra_refractive_fold > radeon.json
cargo run -p solidcraft-gpu --example penumbra_refractive_fold -- --software > software.json
python3 tools/penumbra/reference/check_refractive_fold_gpu.py radeon.json software.json
python3 tools/penumbra/reference/caustic_basin_weight_reference.py
```

The independent WGSL forward shader emits one reply per ray; a readback
rejects invalid intersections or power values before reducing on the
host. Radeon RX 9070 XT traced all 196,608 rays. Its maximum deviation from
the analytic inverse detector is **3.447e-5** of total emitted energy in a
bin, and **2.667e-6** from the independently formulated CPU forward trace.
Software Vulkan gives **3.447e-5** and **3.205e-6**, respectively. The
energy ledger closes by construction from per-ray power; agreement with
the independent detector and category results is the meaningful check.
This WGSL belongs to a qualification executable, not the production
shader.

The analytic branch integrals can also act as ground truth for an SMS
weighting experiment. Use manufactured basin probabilities (.05, .65,
.10) and 20% initial failure. They are **not** measured basin sizes of
this lens. With 240,000 trials the uncapped independent geometric
reciprocal estimates 0.545997720 ± 0.001650183 (one standard error)
against 0.546166585. Capping the trial at eight gives 0.426336306; the
analytically predicted 0.426543958 is a **21.90%** underestimate.
Neither collecting the first root nor cutting off rare retries is
suitable as an unlabelled production estimator. See
[specular manifold sampling, section 4.3](https://rgl.epfl.ch/publications/Zeltner2020Specular).
