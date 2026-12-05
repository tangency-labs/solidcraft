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

## Audit any saved design

Run `cargo run -p solidcraft-gpu --example penumbra_mesh_precision_audit -- DESIGN SHOT`.
It captures native placed geometry once, then checks every triangle in
the saved camera-target frame and at the document origin. It reports
invalid source data, float packing loss, cyclic arithmetic recovery and
oriented area-vector drift above the existing 12.5% relative repair
bound. The drift category is informational, not an admission failure or
proof of a visible defect. Captured geometry is double precision;
"below area bound" means it fails the engine criterion, not that an
exact predicate proved all such facets are collinear. Samples are capped
at 24, with failures preferred over warnings; coordinates are not emitted.
The tool does not launch GPU work, classify optical ownership, or write
to the source.

| Saved design | Facets | Camera-frame issues | Document-frame issues |
| --- | ---: | --- | --- |
| Opus V Story | 1,204,191 | 184 below the packed area bound, 54 cross cancellations that cycling could not recover, 4,139 area warnings | 22 recoverable cross cancellations, 2,370 area warnings; no unrecoverable packing failures |
| Earlier Opus V | 799,032 | 12 recoverable cross cancellations, 2,927 area warnings | 22 recoverable cross cancellations, 2,370 area warnings |
| Wood Cut Study | 12 | None | None |

Do not choose the document origin globally because it helps one model:
the earlier Opus V variant has fewer arithmetic cancellations in its
existing camera frame. Persist the actual chosen origin with each work
lease; for animation with an explicitly locked origin keep it fixed.
The remaining nonfatal warnings should inform future conditioning or
instance-local packing work, not silently rewrite mesh coordinates.
