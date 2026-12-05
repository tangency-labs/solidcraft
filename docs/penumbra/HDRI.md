# HDRI lighting and reflections

Penumbra accepts the existing SolidCraft HDR source as a captured,
color-validated environment. Library choice, source rotation and intensity
stay in the existing editor and saved input contract. No conflicting constant
environment is added on top of a captured HDRI; absent explicit fixtures, the
map is the only light. Explicit supported lights still contribute.

The native wavefront engine samples the shared equirectangular alias table for
Lambert direct lighting. Diffuse continuation still carries bounced light
to geometry but does not count the same escaping HDRI a second time.
Glossy, aged and transmissive closures see directional radiance through
continuation; broad HDR importance sampling across these closures is a later
variance-reduction gate. The source should not be confused with the visible
camera background: a transparent or solid backdrop keeps the same HDR
lighting and raw, premultiplied master. Rendering the panorama as a camera
backplate is pending.

The lighting picker and Inspector show fixed-exposure source previews before
committing to a use. They average source colors in linear light and decode
only hash-validated bundled assets. All 24 supplied maps produced distinct
256×128 PNGs in an isolated native helper test; full desktop integration was
not run.

![Four previews taken from the built-in HDRI sources](gallery/penumbra-hdri-source-previews.png)

## Native acceptance

![Actual Radeon outputs of the same HDRI rotated by 90 degrees](gallery/penumbra-hdri-rotation.jpg)

For the packaged Neutral Side Softbox on RX 9070 XT and software Vulkan, a
90° turn changed the white matte response and moved the localized steel
reflection. Doubling only environment intensity exactly doubled the raw RGB.
A fixed 0.35 uniform environment produced 0.3475 mean matte luminance at
72 spp; a simple double-counting regression would yield almost twice the
expected value. Solid vs transparent backdrop changed display PNG but kept
the entire raw EXR bit-identical. The gallery comparison is a separate
720×432, 192 spp hardware capture; the background was flattened for display.

```sh
cargo run -p solidcraft-gpu --example penumbra_hdri -- \
  assets/render/starter/environments/exports/neutral-side-softbox.hdr /tmp/penumbra-hdri
python tools/penumbra/checks/check_hdri.py /tmp/penumbra-hdri
```

[Machine-readable acceptance](../../tools/penumbra/evidence/hdri-native.json)

Explicitly budget the captured source and GPU storage binding; no implicit
resampling occurs. HDRI plus compatibility straight-shadow emulation or
fixture caustics is explicitly refused. The new camera-backplate control
should expose the same panorama for presentation only, below the existing
Solid/Transparent choices; add deliberate preview and validation of the
drawable seam, saved environment and rotation transaction.

## Camera-visible panorama reference

The bounded `tools/penumbra/checks/material_hdr_backdrop.py` reference
reads a linear-sRGB RGBE panorama and composites a display-only PNG
over the scene-linear coverage-premultiplied master. Camera orientation,
panorama rotation and backplate gain are separate from transport.
The reference reads (and never rewrites) the EXR. On a synthetic
panorama over an actual Vulkan-software EXR, 0° and 90° produced
different display PNGs while all 1,293 opaque foreground pixels were
unchanged in the linear composite and the source EXR remained
byte-identical. This is not a desktop feature, a native tone-mapper
or a qualification of arbitrary HDR formats.
