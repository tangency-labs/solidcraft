# A reusable optical model and energy receipt

This is a research path, not a change to the default renderer. Keep
source, geometry, material, detector and error budget independent.
No coefficient is fitted against an Opus image.

## Glass parameters from published measurements

[SCHOTT TIE-29](https://media.schott.com/api/public/content/aaa572afd854434fb7b3faa4bc46103f?v=c0f4fa52)
defines the Sellmeier law, its units and the exact spectral line centers.
The [SCHOTT N-BK7 data sheet](https://us.shop.schott.com/advanced-optics/en/Optical-Glass/SCHOTT-N-BK7/c/glass-SCHOTT%20N-BK7%C2%AE)
provides the oscillator coefficients, tabulated refractive indices and
internal (not surface-inclusive) transmittance. We compare published
coefficients, a fresh least-squares fit with the published poles held
fixed, and two- and three-term Cauchy fits on the visible subset. The
published coefficients are preferred for this reference material.

- Published Sellmeier maximum error on eight index lines not used for
  our fitting: **3.7103e-6**; the independent fixed-pole fit gives
  **4.2258e-6**. This compares against the same manufacturer's rounded
  tabulation, not an independent measurement of the actual toroid.
- Two- and three-term Cauchy visible-only residuals on their four
  withheld lines are **5.6633e-5** and **4.0811e-5**.
- Internal Beer attenuation derived from only the 25 mm measurements
  predicts separate 10 mm tabulated internal transmission to within
  **0.000405** in fractional transmittance. Interface Fresnel is handled
  separately; do not apply it to the attenuation fit.
- Generative tests use a second synthetic glass to verify the fit is not
  keyed to N-BK7. Invalid resonance intervals and extrapolations
  refuse. These reference data do not identify the saved glass, the
  actual Ti alloy, an oxide, or a full spectral colour transform.

## CPU transport on the retained geometry

```sh
python3 tools/penumbra/reference/glass_constitutive_reference.py
python3 -m unittest discover -s tools/penumbra/reference -p 'test_glass_constitutive_reference.py'
c++ -std=c++20 -O3 -fopenmp tools/penumbra/reference/retained_toroid_energy.cpp -o energy
./energy --self-test
OMP_NUM_THREADS=8 ./energy GLASS_PACKET SUPPORT_PACKET SX SY SZ RX RY RZ 1048576 96 .337 \
  --ior 1.54 --sigma-mm .012 .009 .006 --receiver-half-mm 2 2
# Or supply three C/d/F indices with --ior-rgb N_R N_G N_B, not both switches.
```

The packet format is retained PENCERT1, with exact represented coordinates
widened to double. The independent solver splits reflected and transmitted
power and handles TIR, counts Beer loss, records solid-angle coverage and
captures direct, reflected, first-through and higher-order receiver
contributions separately. It logs cut-off and unresolved power rather
than adding them to the image. The model supports per-band IOR and
extinction and variable finite detector extents. It uses a declared
isotropic launch cone around the assembly at one source position, a
two-sided finite detector, a black opaque support control and scalar
unpolarized Fresnel at each event. This is not the measured lamp's
angular intensity or the real rough-metal BSDF. Full polarization
through multiple facets requires Stokes/Mueller frame rotation; updating
a scalar from unpolarized Fresnel each time does not implement that.

At two azimuth phases, with 1,048,576 launched directions each and depth
96, Ryzen closes the channelwise ledger to 2e-12 and reports zero ambiguous
energy for those directions. Higher-order transmitted flux and external
reflection reach the detector. On the explicit Opus optical parameters,
the largest tail is 1.08e-6 of cone power; with calibrated N-BK7 substituted
as a control on the same geometry it rises to 2.013e-5, exceeding the
detector's measured power in that run. More transparent glass can make
the depth cutoff worse; do not choose one fixed depth for every material.

Both CPU sweeps missed the narrow two-interface path already found by
Penumbra's directed Radeon witness. The ledger does not prove angular
coverage, and the reported tail only bounds pending throughput for
already-emitted directions. This falsifies using forward sampling alone
as universal admission. Use it for broad coverage and accounting, then
add directed solutions for difficult families with their correct
Jacobian and sampling weight. For planar facet pairs, the
[weighted-region Fermat formulation](https://doi.org/10.1145/41958.41962)
gives a convex optical path-length problem; an interior nongrazing
solution has at most one root per ordered facet pair, not one per scene.
Boundary ownership, visibility and stable PDFs remain mandatory.

The Radeon 384×235, 256-spp replay of the isolated toroid and cradle with
four retained rectangles passed, with matching EXR on reversing mesh
order. SHA-256 `3db2a6cfc9cc997dc0e5302f160b62ed079b3e2aa15bd91cee51b2a7feae6d6b`.
It is still a stated material-proxy render. The separate
[finite refractive fold](REFRACTIVE_FOLD_REFERENCE.md) tests total flux in
a bounded path family against the native Radeon forward kernel.

See the [pinned Cycles source comparison](CYCLES_CAUSTIC_COMPARISON.md)
for hybrid scheduling and direct-light weighting. The bounded receipt
gate is executable as:

```sh
python3 tools/penumbra/reference/check_mesh_energy_gate.py --tail .000002 \
  --require-first-through retained_receipt.txt
```

This reports the known angular miss independently of ledger closure and
of the light still pending at the depth limit.
