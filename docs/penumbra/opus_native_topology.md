# Fresh CPU recheck of the authored Opus IV topology

This is a body-local native topology audit, not a graphics run. It first
requires the exact archive mesh provenance gate and the pinned
`render.scene` and `render.settings.get` responses. It stages the 30 original
closed optical shells in a private temporary directory, invokes the existing
native shell audit, and verifies that the input bytes remain unchanged. The
staged geometry and per-shell receipts are not published or retained.

```sh
python3 tools/penumbra/opus_native_topology.py ORIGINAL.sc CANDIDATE.sc SOURCE-SCENE.json SOURCE-SHOT.json /path/to/penumbra_optical_shell_audit
python3 tools/penumbra/opus_native_topology_tests.py
```

The fresh Andrómeda CPU run on the immutable original reached all 30 shells
(192,198 triangles). Twenty-nine passed. One 50-triangle shell refused for
self-intersection or non-topological contact. The native Float64 witness
proved a 5.783806863233 mm intrinsic crossing using the original source
coordinates. It therefore exists before Float32 placement, and increasing a
tolerance, changing the camera, or upgrading the render device would not
turn that shell into valid authored geometry.

The exact-original verification and the corrected compatibility copy are
distinct deliverables. This does not authorize editing the original or claim
whether the remaining scene-level optics and lighting qualify.
