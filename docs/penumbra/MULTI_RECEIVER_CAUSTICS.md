# More than one receiving surface in the native contact witness

The opt-in witness now accepts a set of up to 64 named matte mesh
receivers and 16,384 receiver facets. It resolves against the frozen
capture, rejects ambiguous, repeated or unsupported names, and packs
the selection with each triangle. Changing body order, BVH order or
prepared layout reuse cannot transfer this annotation to another
surface. The triangle's existing flags/spare lane is used without
increasing the GPU record. Bonded sidecar qualification reserves its
own incompatible use of that lane and refuses the combination. Ordinary
Tiled Final does not opt in or gain any contact admission changes.

Incident irradiance uses the actual geometric normal of each face.
A tilted or independently tessellated receiver need not lie in an XY
plane. The scout deposits no contribution on the back of a receiver or
when the refracted source direction is below its face. Non-selected
objects remain in native visibility. The same source decomposition in
the [mixed finite witness](MIXED_FINITE_CONTACT.md) remains in force;
smooth nondispersive glass, bounded source and receiver placement, and
one optical shell are preconditions for this particular capture. The
[separate two-shell witness](MULTI_SHELL_CAUSTICS.md) does not change it.

```sh
cargo test -p solidcraft-gpu --lib cached_layout_reapplies_the_receiver_tag
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- NEW_OUTPUT_DIR --multiple-receivers
```

The portable test uses a red two-facet plane and a green eight-facet
tilted surface. Both were captured in the same frame and independently
on Radeon and software Vulkan, giving 135 red and 150 green receiver
pixels. The mixed image equals the sum of the isolated selection
controls and the frame with reversed bodies and receiver list (zero
maximum linear residual). Duplicate names refuse. The CPU test toggles
the tag with an existing BVH layout and checks the raw packed lane and
occurrence after its permutation.

On Radeon the retained toroid/support diagnostic with all eleven saved
Opus V lights and the saved environment also works with the probe
receiver partitioned into two separate bodies. The split 12x4 raw EXR
is byte-identical to the earlier single-receiver capture. This reused
the same control conductor spectrum and probe camera. It is not a
claim that the scene's other receiver/material assignments or multiple
optical shells have been qualified in normal Final.
