# Camera-visible HDR panorama, display-only prototype

Uses an existing raw, premultiplied native scanline EXR and a bounded RGBE
panorama. The output is a new PNG; neither the EXR nor the lighting input is
written. Panorama gain and Z rotation are independent parameters. Camera defaults
to +X with +Z up and uses a vertical perspective FOV. The caller supplies
angles; this prototype does not open a CAD design or read a saved camera.

```sh
python3 tools/penumbra/checks/material_hdr_backdrop.py --self-test
python3 tools/penumbra/checks/material_hdr_acceptance.py --make-hdr /tmp/example.hdr
python3 tools/penumbra/checks/material_hdr_backdrop.py raw.exr /tmp/example.hdr new.png --rotation 90
```

The acceptance scope is linear coverage compositing, wrapped bilinear longitude,
independent gain/rotation, bounded input validation, and byte-identical RAW.
The preview uses a documented simple Reinhard/sRGB transform, not native tone
mapping; no DOF integral on semitransparent silhouettes is claimed. RGBE input
intentionally accepts the deterministic synthetic fixture header and its
linear-sRGB declaration, not arbitrary photographs, metadata, or EXRs.
For a native UI version, reuse the existing captured environment decoder,
save backplate intent independently of transport, use the actual render camera,
and compose before the real display transform. The GPU job and EXR must not be
modified by a presentation-only change.
