# Opus V: additive Penumbra benchmark

Opus V is the active acceptance scene; Opus IV remains the preserved historical control. The composition command creates a new native design and a new saved render setup. It retains all 511 original bodies, 729,874 triangles, original appearance assignments and render setup. The current perimeter derivative reopens with 190 additional bodies and 799,032 triangles. The road is split into local capture bodies; original geometry is unchanged. The source design is not modified or distributed with the example.

| Chapter | What it exercises |
| --- | --- |
| Optical bench | Animated polished prism, spherical biconvex lens, moving absorptive filter and resolution bars. This is a geometry/transmission fixture; no full-spectrum or projected caustics result is claimed. |
| Material archive | Oak relief, molded ABS, PETG print lines, siped rubber, coated enamel and machined aluminum, with authored PBR parameters and physical-scale geometry. These are controlled procedural fixtures, not measured scans or claims that all stock catalog maps are bound. |
| Exploded finale | Tilting studio view, layered rotors, swept impeller and captive fasteners. Phases 0 and 1 return to the same mechanical pose. |
| Miniature circuit | Ground-level perimeter routing between the original assembly and the optical, material and mechanical benches; two loops, banked turns, a ballistic jump and an optical S-chicane flanked by polished prism, spherical lens and absorptive filter; wheel roll, compliant suspension and tread. A deterministic track-constrained model, not an unconstrained tire/contact solver. |
| Stage backdrop | Scene-wide graphite/slate matte checkerboard to expose perspective and contact shadows without dominating the products. |

![Native Radeon preview of the material, mechanical and vehicle additions](gallery/opus-v-first-native-scenes.png)

![Native chicane, independent optical bench and combined extensions](gallery/opus-v-optical-chicane.jpg)

## Run the benchmark

```sh
python3 tools/penumbra/opus_v_vehicle.py /path/to/vehicle.json
cargo run --release -p solidcraft-gpu --example penumbra_opus_v -- render /path/to/vehicle.json /path/to/new-previews
cargo run --release -p solidcraft-gpu --example penumbra_opus_v -- compose /path/to/vehicle.json /path/to/new-design /path/to/private-Opus-IV.sc
```

Both modes require a new output directory. The private source design must carry the original `OPUS Master` setup. The timeline generator is deterministic and requires no third-party packages. The preview command writes raw linear EXR plus display PNG per completed frame, and explicit failure JSON for refused frames. Rendering the extensions alone does not qualify the full CAD scene.

The checked-in `compose` command saves and reopens the derivative, then submits its whole-scene check to the tiled Final benchmark host. That host has a 750,000-geometry-triangle admission ceiling in this slice; the recorded 799,032-triangle perimeter derivative exceeds it. Expect a refusal in `whole-scene.json`, not a completed whole-scene image. The private compatibility trials below used separate admission and optical settings and are not reproduced by the command above.

## First qualification and release gates

- The RX 9070 XT rendered real PNG and linear EXR frames for three vehicle views, the material archive, the exploded mechanism, the optical bench, both optical-chicane cameras and all 98 extension bodies together, including six glass bodies. Chicane geometry checks sampled all route segments and found at least 14.69 mm clearance to the car envelope and 20.49 mm to the road envelope. This is a conservative sampled test, not a continuous vehicle simulation.
- The lens keeps the original tessellation; exact authored cardinal directions avoid spurious tiny nonzero coordinates. The roadside closed mesh optics keep their surfaces and use exact retained contact validation rather than relying solely on the track AABB. The isolated optical shots and the combined extensions are not a full Opus V render.
- Full 4K native preflight on the capacity and optical-placement branches reached the original M2 self-intersection. A separate M2 diagnostic candidate retains the same toroid and cradle identities and advances to an exact contact refusal. Both whole-scene renders remained unstarted; the original source was not modified.
- A separate retained-geometry oracle quantifies toroid/cradle intersections. The contact is still unsupported for full rendering and must be qualified on native refracted paths before any wider admission.
- Built-in catalog matches worth binding later include brushed/milled metals, satin paint, rubber, oak, walnut and polyamide. Verify authored asset licensing, loader/binding behavior and color space; do not treat illustrative samples as measured PBR references.

The eventual one-minute 4K film is a later acceptance deliverable. Use defined camera, light and geometry motion, immutable raw masters and independently validated denoising. Measure frame completion, missing/corrupt outputs, temporal consistency and cost before a final run.

## Whole-scene compatibility pilot

An isolated Radeon run on the separate M2 connectivity derivative completed
all 609 bodies, 798,044 triangles and 11 authored lights at 384×216 and one
sample per pixel. It emitted a decoded PNG and a finite raw linear EXR.
The original Opus IV file and its original saved setup were not changed.
The private pilot used explicitly selected compatibility models for the three
glass-to-rough-metal contacts, derived from the stored air-F0 appearance,
not measured conductor constants. It disabled only the straight transparent
shadow flags in an additional trial setup; this retains the light rig and
stochastic glass/refraction paths, but is not finite-light caustic parity.

This was the first complete frame from the private candidate, not qualified
high-quality output and not a release claim. An initial 768×432, 12-sample stress test exposed optical-boundary ambiguities and was intentionally refused.
The pilot image and EXR remain private; the repository contains no original
CAD asset, retained coordinates, renderer captures of the full private project
or material-identifying data.

The same full-scene compatibility composition subsequently completed at
768×432 and 12 samples per pixel on Radeon, with verified finite PNG and
raw Float32 EXR. The experiment corrected distinct failure modes before
the successful run: an exposed carrier underside mistaken for a shared
optical interface, a nominally wrong-orientation self-hit only at a retained
shared mesh edge, the artificial seam between coplanar support triangles,
the duplicate geometric event on the two sides of the actual bonded plane,
and screen-space edge rounding that lost the first intersection of a
distant curved lens (the independent exact witness found both entry and
exit). The compensated path only replaces the uncertain intersection
calculation; diagnostic errors are not dropped from the image.

This still qualifies only the expressly named compatibility trial, not the
unmodified source render settings, a production contact material, or final
quality. Wider raster and higher sample-count runs remain acceptance tests.

The subsequent private 1280×720, 24-sample frame also completed on the
RX 9070 XT, with all 609 bodies and 11 lights admitted, no trajectory errors,
and decoded PNG and finite raw linear EXR. This is not a final denoised master.

## Current ground-level perimeter route

The default timeline stays 21 mm above the stage for ordinary track and
uses height only for the two loops and jump. The route runs in the spaces
between the preserved central assembly and the surrounding stations. It
keeps the optical S-chicane, suspension, road materials and graphite/slate
floor. Each span has separate capture bounds, so an optic is no longer
tested against one box spanning the entire circuit. The overhead route remains selectable with `--layout overhead`. The current
generator uses continuous ramp-to-flight centreline speed in both routes;
recorded previews and clearance statistics below belong to the earlier generator.

The native derivative preserved all 511 original bodies. The ground route
passed a conservative static clearance check and 344 adjacent-pose car
envelopes against the real CAD body bounds and the added station bounds.
Minimum measured separations were 12.6 mm for static vehicle geometry and
12.5 mm for the sampled car. This is a conservative AABB audit, not a
continuous tire or collision model.

Radeon completed the first full ground-route compatibility preview at
768×432, 8 samples, with all 701 captured bodies, 11 authored lights and a
finite raw EXR. It uses the same separate M2 and optical-contact trial
options as the earlier overhead compatibility passes. The previously
attempted 4K overhead view reached the render stage but failed the strict
optical trajectory check. That run does not qualify the new perimeter.

The wider ground-route overview subsequently completed on Radeon at
1280×720 and 16 samples per pixel. The visible front turn fits entirely in
frame. PNG and raw Float32 EXR were both checked. The updated camera is
used for the perimeter; the historical overhead camera is unchanged.
