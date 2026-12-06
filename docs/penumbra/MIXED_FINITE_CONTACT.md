# Mixed finite lights through retained glass

One opt-in Tiled Final witness now runs rectangles, points and
spotlights in the same scene. At the nominated matte receiver the
scout accumulates the first contributing verified two-interface
branch per punctual emitter. The normal renderer evaluates ordinary
direct lighting: a straight shadow ray blocked by glass deposits no
energy. Rectangles remain area emitters; a BSDF path that reaches one
after a delta event may see it, but the punctual scout never treats a
rectangle as a point. This partitions the implemented terms instead
of applying a straight transparent shadow on top of a refracted path.
See [Veach](https://graphics.stanford.edu/papers/veach_thesis/) and
[Hanika et al.](https://doi.org/10.1111/cgf.12681).

The existing pure-punctual rule still terminates after the nominated
receiver contribution. A mixed rig retains ordinary opaque/area
transport, plus the same opt-in punctual work. A constant authored
environment is also accepted in that mixed diagnostic; no new HDRI
qualification is implied. The host still requires one nominated matte
receiver and one polished, nondispersive retained shell. Touching
conductors need independently qualified geometry and explicitly
declared optical data. This does not select the material in the saved
Opus project or admit ordinary Tiled Final.

## Verification

Run the portable three-way linear decomposition test:

```sh
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- NEW_OUTPUT_DIR --mixed-finite-rig
```

All three runs keep camera and emitter slots fixed and toggle only
radiance (punctual-only, panel-only, and both). All straight receiver
paths to the lights cross the slab, so panel-only energy requires a
transported path rather than unobstructed direct lighting. The test
found punctual contributions at 192 pixels and panel contributions at
176 pixels on both Radeon and software Vulkan. The mixed image agrees
with the component sum to a maximum linear pixel/channel residual
of 3.73e-8 on Radeon and 2.98e-8 on software Vulkan.

The private retained toroid/support check with a point, spot and
rectangle on Radeon used 48x12 pixels at six samples per pixel and
an explicit reference conductor table. It found punctual signals at
576 pixels and rectangle signals at 502 pixels. Maximum component
sum residual: 1.304e-8. Reversing body packing preserved each raw EXR.
The geometry is from Opus V; this three-light comparison is a control
rig, not the whole scene. The full integration still needs reliable
branch coverage, actual support material provenance, and multiple
shells/receiver surfaces through normal Tiled Final.

A second diagnostic reopened the saved Opus V shot's lighting settings
and passed all seven punctual lights, four rectangles and the constant
environment through unchanged (including each source's geometry,
intensity and spot settings). On Radeon the retained toroid/support
pair completed a 12x4 raw EXR with this rig. The rest of the scene was
not present in this diagnostic, the receiving plane/camera are the
probe's, and the support still uses the explicit reference spectrum.
The result verifies that the rig can run through the coupled
diagnostic; it does not demonstrate a contribution from every light or
qualify the complete saved shot.

## Registered Tiled Final: ordinary direct-light control

```sh
PEN_CONTACT_FIXTURE_WIDTH=48 PEN_CONTACT_FIXTURE_HEIGHT=32 PEN_CONTACT_FIXTURE_SAMPLES=4 \
  cargo run -p solidcraft-gpu --example penumbra_tiled_curved_contact -- NEW_OUTPUT_DIR --mixed-direct
```

This separate control uses an explicitly declared curved contact and a
second separated glass shell. It does not enable the punctual scout or
rewrite optical shadow intent. Ordinary surface lighting uses both a
rectangle and a point source. On the declared support, the physical
finite-light displacement and the visibility ray both account for the
split origin, rather than forming a segment from the high part alone.
The control renders a nonzero response with each source isolated, a
different response when changing the reference immersed conductor,
and a byte-identical combined EXR after reversing the capture. Radeon
and software Vulkan both report 546 positive RGB channel samples.
Adding a crossing at the other shell or enabling a punctual-through-glass
shadow intent still refuses. This is not a proof of full Opus or of
matching immersed and exterior conductor appearance.
