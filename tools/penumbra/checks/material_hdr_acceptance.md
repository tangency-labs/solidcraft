# Synthetic material/HDRI transport acceptance

This gate uses the existing **native** `penumbra_hdri` matte/steel example. It
adds a mathematically recognizable source independent of photographed HDRI
assets and notes: two directional lobes encoded separately in red/blue, a
constant green channel, and explicit linear-sRGB primaries. It requires no
new asset license or source download.

```sh
work=$(mktemp -d)
python3 tools/penumbra/checks/material_hdr_acceptance.py --self-test
python3 tools/penumbra/checks/material_hdr_acceptance.py --make-hdr "$work/source.hdr"
cargo run -p solidcraft-gpu --example penumbra_hdri -- "$work/source.hdr" "$work/native"
python3 tools/penumbra/checks/material_hdr_acceptance.py --native-report "$work/native"
```

With a +90° turn around +Z, red and blue trade directional roles: the new
red should reproduce the old blue, and the new blue should complement the
old red on the white matte ball. Two separated matte ROIs reject a shader
that simply averages the map. Green must remain at 88/256 within a stated
sampling/occlusion tolerance. The separate constant sky checks white-furnace
energy, and doubled intensity must double raw RGB without changing alpha.
Solid vs transparent composition must change the preview PNG but leave the
raw master bit-identical, including zero premultiplied clear pixels.

Native software-Vulkan run: 126×76, 72 spp, 648 fully covered matte pixels.
The maximum rotation exchange error across all matte ROIs was **0.00617**,
green error **0.00409**, and uniform sky error **0.00385**. Exposure error
was exactly zero, and linear master invariance passed. See the [numeric
receipt](../evidence/material_hdr_acceptance.json). Four CPU contract/
mutation tests pass. This does not cover a visible panorama backplate (not
part of this example), multilayer material equivalence, or a new Radeon
hardware qualification.
