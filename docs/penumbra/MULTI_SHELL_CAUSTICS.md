# Two nominated glass meshes in the punctual witness

This is an opt-in native regression, not a feature switch for ordinary
Tiled Final. The captured scene may contain one or two separated closed
polished nondispersive meshes. Unique names resolve to capture-owned
optical slots. Only nominated slots are searched; every mesh remains in
the same BVH for the three exact-identity visibility checks. A path
through two shells in series is **not** qualified by this estimator.

Each eligible receiver accumulates the first verified nonzero
contribution for each point/spot and nominated shell. There is still no
claim of completeness for multiple roots within one shell. Rectangles
use ordinary transport, not the punctual scout. Work is bounded by the
number of sources and nominated slots: unfinished GPU scout windows
still fail the job. The source-side cache is valid only for slot zero
with a single source. Tile resets cannot change the active mask or light
count that sized the schedule. The mask reuses the witness word rather
than growing the camera or triangle record.

```sh
cargo run -p solidcraft-gpu --example penumbra_tiled_delta_mesh -- NEW_OUTPUT_DIR --multiple-shells
```

The 16x8 test keeps both meshes, receiver and lighting in every render.
It compares the sum of west-only and east-only linear RGB against both,
and then reverses the captured bodies and nominations. It also checks
that duplicate, absent and non-glass selections refuse. Radeon RX 9070 XT
and software Vulkan both report 33 west and 70 east positive red-channel
pixels, with zero maximum linear residual. The supports, dispersion,
layered transmission and all-stationary-root cases remain separate gates.
