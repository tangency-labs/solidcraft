# Coupled contact-material and punctual rig qualification

The registered **diagnostic** first-through mesh route can now evaluate
one to eight point/spot sources on one nominated receiver and one polished,
nondispersive mesh shell. Source identity and the path-candidate cursor
are independent. A zero-intensity source or a root outside a spot cone
does not cancel the remaining emitters. Each contributing source adds
once; the host checks the bounded dispatch schedule instead of silently
shading unfinished work. The original source candidate cache is still
used for one source only. The multisource route does not borrow it
across emitters.

The finite path sampler follows the structure of
[Manifold Next Event Estimation](https://doi.org/10.1111/cgf.12681):
find a stationary connection over a proposed facet pair, validate the
three legs, then evaluate the existing Fresnel, source Jacobian, spotlight
and Beer terms. This step sums the **first contributing verified branch
per independent light**, not all physical branches with MIS. See
[specular manifold sampling](https://rgl.epfl.ch/publications/Zeltner2020Specular)
and the [fold reference](CAUSTIC_FOLD_REFERENCE.md) for the branch coverage
problem that remains. An unsolved diagnostic search is not proof that no
path exists. This preset intentionally does not accept a rectangle in
the same scout pass or enable ordinary Tiled Final. The registered
rectangle route remains separate.

For the support finish, the explicit conductor API now accepts a
wavelength tabulation as well as direct three-band constants. Columns are
vacuum wavelength in nm, absolute n and k. Rows must be finite, increasing,
and cover all three C/d/F wavelengths. It interpolates, never extrapolates
or infers constants from air RGB; validates the existing homogeneous
uncoated full-conductor contract; and retains the authored GGX roughness.
The retained diagnostic JSON can supply `conductor_spectrum_nm` (rows)
and `extra_punctual_lights` (array). The reference table is a visible-band
subset of [Johnson and Christy’s titanium measurements](https://doi.org/10.1103/PhysRevB.9.5056)
([data transcription](https://github.com/polyanskiy/refractiveindex.info-database/blob/master/database/data/main/Ti/nk/Johnson.yml)).
It is a control spectrum, not proof the saved support is titanium, an alloy
identification, or a full spectral renderer.

## Reproduction and limits

```sh
cargo test -p solidcraft-gpu --lib conductor_table_preserves
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- NEW_OUTPUT_DIR --punctual-rig
```

On RX 9070 XT and software Vulkan, the native test covered 576 receiver
pixels. A point and a spot rendered together (with a dark emitter) match
the sum of separately traced sources and the reordered rig/geometry:
maximum absolute linear-channel residual 7.451e-9 on both backends.
The conductor test checks reference C/d/F values, unchanged roughness,
and rejection of extrapolation, duplicate rows, invalid data and
non-conducting finishes. No saved appearance or light rig was edited.

A Radeon check on the **retained toroid/support pair** used the source
from one earlier authored point probe plus a separately declared control
spotlight and the explicit reference spectrum. All 6,336 receiver
pixels receive contributions from both sources. Mixed output agrees
with the two independent raw point/spot renders to 4.075e-10 maximum
absolute linear-channel error; reversing body packing gives an identical
mixed EXR. This is not the complete authored eleven-light setup: it
still needs its actual material data, simultaneous rectangle transport
and full branch weighting before normal Final can qualify it.
