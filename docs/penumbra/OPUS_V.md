# Opus V: additive Penumbra benchmark

Opus V is the active acceptance scene; Opus IV remains the preserved historical control. The composition command creates a new native design and a new saved render setup. It retains all 511 original bodies, 729,874 triangles, original appearance assignments and render setup. The derivative reopens with 92 additional bodies and 795,290 triangles. The source design is not modified or distributed with the example.

| Chapter | What it exercises |
| --- | --- |
| Optical bench | Animated polished prism, spherical biconvex lens, moving absorptive filter and resolution bars. This is a geometry/transmission fixture; no full-spectrum or projected caustics result is claimed. |
| Material archive | Oak relief, molded ABS, PETG print lines, siped rubber, coated enamel and machined aluminum, with authored PBR parameters and physical-scale geometry. These are controlled procedural fixtures, not measured scans or claims that all stock catalog maps are bound. |
| Exploded finale | Tilting studio view, layered rotors, swept impeller and captive fasteners. Phases 0 and 1 return to the same mechanical pose. |
| Miniature circuit | Two loops, banked turns and a ballistic jump; wheel roll, compliant suspension and tread. A deterministic track-constrained model, not an unconstrained tire/contact solver. |
| Stage backdrop | Scene-wide graphite/slate matte checkerboard to expose perspective and contact shadows without dominating the products. |

![Native Radeon preview of the material, mechanical and vehicle additions](gallery/opus-v-first-native-scenes.png)

## Run the benchmark

```sh
python3 tools/penumbra/opus_v_vehicle.py /path/to/vehicle.json
cargo run --release -p solidcraft-gpu --example penumbra_opus_v -- render /path/to/vehicle.json /path/to/new-previews
cargo run --release -p solidcraft-gpu --example penumbra_opus_v -- compose /path/to/vehicle.json /path/to/new-design /path/to/private-Opus-IV.sc
```

Both modes require a new output directory. The private source design must carry the original `OPUS Master` setup. The timeline generator is deterministic and requires no third-party packages. The preview command writes raw linear EXR plus display PNG per completed frame, and explicit failure JSON for refused frames. Rendering the extensions alone does not qualify the full CAD scene.

## First qualification and release gates

- The RX 9070 XT produced real PNG and linear EXR frames for the three vehicle views, material archive and exploded mechanism. This is a preview, with no denoising or animation delivery claimed.
- The standalone optical bench is refused because the dense, non-lattice lens exceeds the bounded exact interface-plane route. The combined additions also trip the camera-relative optical extent. Do not remove or approximate the lens without an explicitly labeled alternate fixture.
- Full native 4K preflight refuses 795,290 triangles against the 750,000 triangle admission limit. **The complete Opus V render did not start**. Do not raise the cap blindly; qualify actual buffers, scene/encode lifetime and cancellation, then resolve original optical contact and rerun full acceptance.
- A separate Opus IV retained-geometry oracle quantifies toroid/cradle intersections. Until a native transport path passes, it supplies diagnosis rather than a solution or a full render.
- Built-in catalog matches worth binding later include brushed/milled metals, satin paint, rubber, oak, walnut and polyamide. Verify authored asset licensing, loader/binding behavior and color space; do not treat illustrative samples as measured PBR references.

The eventual one-minute 4K film is a later acceptance deliverable. Use defined camera, light and geometry motion, immutable raw masters and independently validated denoising. Measure frame completion, missing/corrupt outputs, temporal consistency and cost before a final run.
