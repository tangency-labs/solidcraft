# Opus V: authored completeness and one-minute storyboard gate

This check consumes the pinned original inventory, the existing Opus V
perimeter archive, and a read-only native capture array containing the scene,
original master, active Opus V setup, and explicitly separate compatibility
setup. It only emits aggregate evidence. No scene or render job is submitted.

```sh
python3 tools/penumbra/opus_storyboard_gate.py SOURCE-SCENE.json PERIMETER.sc NATIVE-READBACK.json
python3 tools/penumbra/opus_storyboard_gate_tests.py
```

On Andrómeda, all 701 captured bodies matched their saved authored colors and
opacities. 656 have explicit PBR parameters; 45 have authored color/opacity
only. All 190 added bodies carry explicit PBR parameters, across optical,
material, mechanical, vehicle and backdrop groups. The active shot retains
the original 4 rectangle lights, 5 point lights, 2 spots and 7 enabled aging
layers in authored order. Its 104 surfaces, 7 coats and 36 optical bindings
remain separate; 30 original transmissive-shadow requests were retained in
the active setup and disabled only in the compatibility setup. This does not
qualify every material, texture, light, age or combined native transport.

The dry-run timeline covers 1,440 frames at 24 fps and 3840×2160: overview
(8 s), materials (10 s), optical bench (11 s), rotor (9 s), car follow (14 s),
and final reveal (8 s). The camera has distinct authored group targets for
the detail shots and a moving target during the car follow. An existing area
light moves and changes gain independently of camera motion. Object channels
use the perimeter trajectory and a separately parameterized rotor phase.
Across shots, the check recorded 1,434 in-shot camera and light transitions,
717 vehicle transitions, and 597 rotor transitions; the five cuts are not
counted as motion. Negative tests refuse frozen lanes, missing anchors or
an incomplete timeline. The audit also pins the compatibility capture against
the saved named setup, checks typed per-frame lanes and shot ranges, and refuses
within-shot teleports, reversed rotor timing and a camera detached from the car.

This is editorial/motion coverage, **not** per-pose camera visibility,
native assembly animation, a completed 4K run, or permission to launch
the final film. The production contacts, complete 8K qualification and
temporal denoising gates remain separate. The original archive is untouched.
