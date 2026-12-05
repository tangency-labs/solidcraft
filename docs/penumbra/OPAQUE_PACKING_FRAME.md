# Opaque GPU packing frame

Opus V Story's graphite plinth is valid in the retained world capture.
Facet 1545 has an oriented double area of about 0.011111635 mm². In
the camera-relative frame, rounding vertices to FP32 leaves only
0.000315231 mm², and an ill-conditioned edge subtraction can round
the ordinary cross product to zero. Cyclic ordering cannot repair
97.16% of area loss already present in packed vertices. In the document
frame, cyclic edge evaluation agrees with the retained double area
within 0.000019% relative error for that facet. No source vertices are
edited. See [watertight intersection](https://jcgt.org/published/0002/01/05/)
for the distinct problem of robust ray intersections once suitable
geometry is already represented.

Normal Tiled Final may retry once at the document origin when an opaque
triangle with valid retained area cannot be packed near the camera
target. The capture lease stores the accepted origin; camera, lights,
textures and tile updates all use it. Every stage is validated again,
including optical topology. Explicit fixed-origin runs, diagnostic
optics profiles and source-degenerate triangles do not trigger recovery.
The failed candidate is released before the second is prepared. This is
a bounded fallback, not proof that one global FP32 frame can represent
every CAD model. Future local/instance frames should preserve the same
geometry and provenance checks.

On RX 9070 XT, the unmodified 981-body shot (and its same-aspect pilot)
now reaches the next real gate, the 66-facet toroid/support crossing.
Software Vulkan refuses that large source earlier because its geometry
binding limit is smaller, but executes the reduced native control.

Reproduce the portable control via
`cargo run -p solidcraft-gpu --example penumbra_opaque_packing_frame`.
On both backends the control refuses a fixed bad frame, then produces
byte-identical native PNG and linear EXR from automatic and explicit
document frames, with 822 pixels covered. A focused Rust test confirms a
truly degenerate source does not initiate a retry. The full Opus V shot
does not yet produce an image.
