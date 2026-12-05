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

### Animating the camera without clipping the planned subject

Run `opus_storyboard_framing.py` with the same three files to test every
scheduled frame and both sides of each editorial cut. Each planned camera
uses the captured camera convention and 16:9 delivery aspect. Projected
corners come from individual captured body AABBs and a route-aligned vehicle
envelope sampled at each editorial frame. The camera and projected envelope
reuse the exported chassis pose, including the 18 mm local ride offsets and
continuous takeoff/landing interpolation; the follow shot tests the dynamic
car envelope, not the whole track. The audit refuses wrong route samples and
returns 1 when framing fails. It does not check pixel visibility, occlusion,
or animated rotor extent (only the saved station bounds).

In the authentic read-only run, the initial wide-camera plans failed (76/192
establish and 67/192 reveal frames fitted). The initial follow audit also
centered the car envelope on the road rather than the chassis. With the two
wide cameras backed up by 12% and shared chassis-relative framing for the car,
all 1,440 frame checks pass, including the 12 shot endpoints.
Worst margins were 7.49% and 9.52% of the NDC half-frame for the opening and
closing wide shots, and 15.49% for the car follow. Nothing was written to either
source archive; no preview or final movie was rendered.

### Vehicle stunt timing

Run `opus_vehicle_timing.py --layout perimeter --fps 24` to check the
scripted stunt timing without a rendered frame. The 107.76 ms ballistic
interval contains at least two frame instants at 24 fps regardless of grid
phase. Sampled contiguous intervals with the chassis up vector pointing
downward contain at least two and three frame instants for the copper and
violet loops respectively. Off-grid interior flight samples recover the
prescribed acceleration. The audit refuses under-sampled flight, altered
flight time, and absent loop phases.

The exported chassis is position-continuous at takeoff and landing, but
not velocity-continuous: the estimated velocity-vector jump is about
189.25 mm/s at both joins. This is measured, not declared acceptable as
vehicle physics; the current motion is a scripted benchmark rather than
a suspension/contact solver. The audit is read-only and does not change
route geometry or the shared chassis pose.

`opus_vehicle_join_reference.py` tests an isolated correction. A compact
cubic translation on each adjacent 50 ms ground segment matches the
one-sided airborne chassis velocity while leaving both join positions and
every airborne point unchanged. In a finer second-order derivative probe
(0.2 microsecond step), the uncorrected residual is about 158.54 mm/s;
the earlier 189.25 mm/s was a coarser one-sided estimate. The isolated
correction reduces the fine-step residual below 0.001 mm/s in both layouts;
its exact translation bound is below 1.18 mm. That residual is a numerical
local check, not a claim about a physically integrated chassis. The
correction is not exported: applying it to the benchmark requires checking
wheel/road contact, effective suspension load and the adopted camera track.

Run `opus_vehicle_join_clearance.py` with the same three native capture inputs
to bound the correction against the real perimeter obstacles. Against 588
static AABBs in 344 sampled clearance intervals, the original 12.50 mm
minimum separation can lose no more than the global 1.1745 mm
translation bound, retaining at least 11.32 mm under that sampled test.
The ground window audit (2,402 samples) records at most 0.0584 mm
displacement along the local chassis up axis and no lateral displacement.
This is a chassis proxy, not a reconstruction of actual wheel/road patches.
No geometry or motion change is authorized by this numerical check alone.

### Swept envelope for the new rotor station

Run `opus_rotor_framing.py` with the same three files to test the *new*
mechanical station's moving pieces at every planned rotor frame. Its full
phase envelope comes from the source ring, impeller, shaft and fastener
dimensions; the captured stationary pedestal anchors the center and
the saved moving bodies must also fit inside that envelope. The read-only
native perimeter run checked all 600 frames across the three rotor-bearing
shots. The minimum projected margin is 39.61% of the NDC half-frame,
or 54.90% in the rotor detail. This is intentionally conservative about
phase and includes explosion travel between samples. It does not prove
per-pixel visibility, occlusion, or animation of the old Opus rotor.
