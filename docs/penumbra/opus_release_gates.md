# Separate acceptance gates for Opus IV and Opus V

**The original Opus IV is not qualified, and Opus V's compatibility preview is not a Final render.** The original archive is immutable. A corrected connectivity copy or a scene with different light transport remains a separately named experiment even if its native inventory matches.

`tools/penumbra/opus_release_gates.py` has two read-only modes.

```sh
python3 tools/penumbra/opus_release_gates.py public
python3 tools/penumbra/opus_release_gates_tests.py
python3 tools/penumbra/opus_release_gates.py compare iv source-scene.json source-setup.json candidate-scene.json candidate-setup.json
python3 tools/penumbra/opus_release_gates.py compare v source-scene.json source-setup.json candidate-scene.json candidate-setup.json
```

The public check reads existing sanitized evidence and regenerates the actual public perimeter route twice. It preserves three independent optic-clearance comparisons and checks the 456-point route, 344 motion poses and 14 airborne frames. This is a deterministic motion and sampled-clearance gate, not a rider/tire solver or proof of continuous collision clearance.

The compare mode consumes native `render.scene` and `render.settings.get` responses. The private source captures must match the pinned original archive receipt. For IV, all stable occurrence rows and the entire saved setup must match. For V, the original 511 occurrence rows and their surface, coat and optical bindings must remain, with the original authored lighting and ordered aging values unchanged. V may add bodies and their bindings, and define a different camera and output recipe. Equal totals alone do not satisfy either gate.

## Read-only recheck on Andrómeda

- **Original IV.** The archived native captures matched both published SHA-256 pins and the complete 511-body intent. The archived Radeon/software preflight did not admit or launch the original master. Earlier first-refusal strings describe those archived runs, not necessarily today's first runtime limit.
- **Active V setup on the existing perimeter derivative.** A new native readback found 701 occurrences and 799,032 triangles. All 511 original stable inventory rows still match, as does the saved original master setup. The V shot retained the 11 authored lights, seven ordered aging layers and all 30 original transparent-shadow flags while adding six optical bodies.
- **Explicit compatibility setup on that same perimeter derivative.** The 701-body HD image is genuine compatibility evidence. The validator correctly rejects that separate setup for full-fidelity V because its original transparent-shadow flags are disabled. Passing occurrence-row comparisons cannot certify mesh connectivity or byte identity: keep the known M2 derivative distinction.

No project was written and no render was requested. The manifest does not replace mesh-blob provenance, optical and device regressions, raw EXR validation, or temporal and denoising qualification. All outputs therefore say `render_qualified: false`, even when the inventory and saved intent pass.
