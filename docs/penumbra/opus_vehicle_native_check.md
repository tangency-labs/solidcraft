# Opus V perimeter motion in the saved native scene

This check compares the immutable pinned Opus IV inventory with a native
`render.scene` and `render.settings.get` readback from the perimeter derivative.
The readback array contains the scene, original master, active Opus V setup
and compatibility setup, in that order. The check links native definitions
to the archived scene, identifies the vehicle and backdrop by their
authored feature IDs, regenerates the deterministic timeline, and replays its
sampled car envelopes against the captured world-space body bounds. It also
projects the road intervals, vehicle station bounds and sampled car poses
against the actual saved camera.

```sh
python3 tools/penumbra/opus_vehicle_native_check.py SOURCE-SCENE.json PERIMETER.sc NATIVE-READBACK.json
python3 tools/penumbra/opus_vehicle_native_check_tests.py
```

The Andrómeda read-only check reproduced the 12.5 mm minimum separating-axis
gap across 344 car intervals and 588 captured obstacle/station bounds. One
lap lasted 2.839994498 s, with 14 airborne frames; sampled speed ranged from
1,800 to 2,506.36 mm/s. The saved 1280×720 camera included all 344 car pose
envelopes, all 26 road interval bounds and all 102 static vehicle-group
bounds. The minimum normalized screen margins were 8.72%, 1.14% and 1.10%,
respectively. This shows the existing wider overview has a relatively tight
road/station frame.

These are sampled clearance and conservative camera bounds, not a swept
collision solver, tire dynamics, pixel-level occlusion check, or a full
render qualification. Tiny close-up geometry and interpolation between
sampled poses are still distinct acceptance questions.
