# Follow-up on a full native frame

One mixed camera view on RX 9070 XT, Vulkan/RADV. Native 3840 × 2160,
32 samples, depth 8, seed 21027. Each order starts a new process.
The two arms in each process share CAD preparation (about 35 s excluded).
Each time includes per-job setup and PNG/EXR output. No MP4 encoding.

| Order | Classic with pair replay (s) | Camera protected RT with local replay (s) |
| --- | ---: | ---: |
| Classic then RT | 365.234048 | 286.507938 |
| RT then classic | 365.556520 | 285.122571 |

This measures the combined configuration. It cannot attribute the 21.6–22.0%
reduction to the local selector alone. Seven of 255 tile choices changed
across runs. Each arm reproduced its own PNG and EXR byte for byte.

Across arms, 36 linear pixels and 12 displayed pixels differed. Alpha
matched. All displayed differences were isolated, with a peak of 65/255
in one channel. A separate diagnostic comparing both paths on the same
secondary ray found a closer software hit on a different material there.
Checking the hardware candidate alone did not establish nearest-hit parity.
Keep this experimental. Temporal stability and material correctness remain open.

## SHA-256

- Executable `70c407d59dcb0e195440f0ec92d444e602aaae2db2d1bbe022ceb360c70313f8`
- Classic linear `3a7f4b718dc00a60cc2d4e76cd469865e16afcf42f30d73ca2a32fb4ef7d8a4f`
- RT linear `46978a461e9121dbfce61b190d5f861c300e5dbbe752386f07c4a3355d9db85c`

Private inputs are excluded. The public patch illustrates the selector.
The full-frame numbers require the private harness and scene.
