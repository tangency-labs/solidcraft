# Certified receiver identity for the optical atlas

This fix applies only to the opt-in externally calculated atlas fixtures.
Their host already certifies six oriented box faces in source coordinates.
Lowering now carries the mesh-local ordinals of the two certified front
facets into the packed receiver tag before BVH sorting. The shader keeps
the matte, facing and UV-domain checks but does not compare the float32
hit against the nominal plane a second time. No optical tolerance or
ordinary Final admission was relaxed. Atlas, punctual receiver and
bonded layout annotations continue to have distinct encodings.

A native regression moves the accepted Y front plane by one nanometre
(0.000001 mm), with a camera target chosen so its
packed value rounds one 0.0001220703125 mm step from the nominal plane.
At the original revision on Radeon even the unshifted receipt lit only
51 of 91 covered pixels; the rest failed the redundant hit test.
Both adapter runs after the fix lit all 91 pixels in both versions,
matched the expected scene-linear radiance exactly, and stayed black
with zero flux. The BVH cache test also verified both tag kinds follow
their own primitive through packing, and the punctual multiple-receiver
Radeon regression still passed.

```sh
cargo run -p solidcraft-gpu --example penumbra_atlas_receiver_identity
```
