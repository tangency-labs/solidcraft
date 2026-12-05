# Animation Workspace: Opus-first slice

This is a focused companion to Judith's [Animations RFC #8330](https://github.com/tangency-labs/solidcraft/issues/8330), not a change to that discussion or a commitment to implement every idea in it. The first useful workflow is an existing Opus V shot with a moving camera, one or more lights, and independent motion channels for the rotor and vehicle. It does not need a third rendering pipeline or a general-purpose animation editor.

## Product boundary: all motion is authored in SolidCraft

Opus is an acceptance model, not an exception or an animation runtime.
Every deliverable Opus shot must be authored and editable through
SolidCraft Animation Workspace and its commands. Reuse native joints,
motion studies and exploded views. Add generic Workspace tracks for
camera and lights and, if the car needs a route or suspension control the
existing joint/study tools cannot express, add a native reusable path or
driver track. Keep that track integrated with joints and the same shot
clock. Do not silently substitute scripted object coordinates.

The production boundary is an immutable evaluated SolidCraft frame:
stable occurrence identities and their joint/assembly poses, a transient
named exploded view when enabled, the active camera and evaluated light
values. SolidCraft owns editing, interpolation, constraints, timeline
and persistence. Penumbra consumes the evaluated frame and renders it
using the same machinery as a still; it has no Opus-specific knowledge
or animation solver. Preview, scrub, export and automation use the same
non-mutating evaluator rather than divergent pose logic in a widget.

Acceptance pairs each Opus feature with a small unrelated CAD model.
A hinge, an exploded service assembly and a camera/light study must
work through the same authoring, reopen, cancel and render entrypoints.
Historical generated Opus poses may remain independent test oracles;
they are not production authoring, playback or export inputs.

## Minimal controls

| Control | Implementation target |
| --- | --- |
| Play / Pause | Advance the same frames that scrubbing and export evaluate. Preview can skip display frames under load but cannot retime the final sequence. |
| Timeline | One scrubber with frame/time display, in/out stops for draft checks, and read-only lanes showing camera, lights, objects, and exploded motion. The first slice can select existing native studies and views plus simple camera/light keys; a general-purpose curve editor is optional. |
| Explode | Select an existing exploded view by stable ID; preview opened or open-and-return. Do not invent directions, mutate the assembly, or imply simulated physics. |
| Export | Draft PNG sequence for review, or qualified Final EXR sequence. A video or contact sheet is a separate derivative. Report frame progress and cancellation without declaring incomplete output finished. |

The initial Opus output preset is one minute at 24 fps and 3840 × 2160, or 1,440 frames. One active camera may change its parameters and target across shots and editorial cuts; camera selection need not be generalized yet. Compare the opening, optical bench, rotating assembly, car-follow and closing sequence with the existing [storyboard gate](opus_storyboard_gate.md). FSR, frame interpolation and dynamics are outside this first slice.

### Existing SolidCraft UI to reuse

The [current workspace switcher](https://github.com/tangency-labs/solidcraft/pull/19539)
intentionally lists only Design, Drawing and Render. Animation already
has a reserved view kind and localized tab label, but the
[document activation rule](https://github.com/tangency-labs/solidcraft/blob/2843834139ff0fe15dbdba687759b1db3b54a454/crates/ui-egui/src/documents.rs#L1369)
does not enable it. Do not restore an inert workspace row. Activate it
when a real native timeline is wired.

Use the existing
[`ws_animate` icon](https://github.com/tangency-labs/solidcraft/blob/2843834139ff0fe15dbdba687759b1db3b54a454/crates/look/icons/design/svg/workspace/ws_animate.svg)
rather than redrawing it. Reuse shared playback transport and timeline
patterns from the
[Motion Study dialog](https://github.com/tangency-labs/solidcraft/blob/2843834139ff0fe15dbdba687759b1db3b54a454/crates/ui-egui/src/dialogs_motion.rs#L954),
and the native named Exploded View controls and export commands.
The older
[exploded-step mockup/implementation draft](https://github.com/tangency-labs/solidcraft/pull/3840)
is closed without merging; its timeline and gizmo are not a landed
Animation Workspace design.

## Reuse and integration boundary

- Keep the CAD viewport's animation export as it is. The current [motion exporter](https://github.com/tangency-labs/solidcraft/blob/main/crates/engine/src/cmd/motion_animation.rs) already evaluates an exploded view, a joint or a motion study on a copy, with camera evaluation and GIF/APNG/PNG sequence output. Share its non-mutating pose and camera logic; do not make Penumbra use its display-pixel output or inherit its sequence limits. The existing schema's 1,000-frame bound cannot deliver the 1,440-frame target.
- Keep the animation evaluator outside the UI. Bind document identity, scene generation, track revision and an immutable Render Workspace settings revision. Resolve stable IDs for the active camera, selected lights, named view and occurrences once; reject missing or ambiguous dependencies. The prototype checks ID shape and uniqueness, not whether IDs exist in a document.
- Evaluate camera, light and instance values from the same rational frame clock and immutable tracks for play, scrub and export. The evaluator should compose native joint studies and existing exploded-view transforms, returning overrides for a transient render snapshot, never committing CAD commands. Make an overlapping transform from two authored lanes a preflight error, not a last-write-wins policy.
- Map the frame snapshot to the same Render Workspace adapter and resolved Penumbra backend as a still. Reuse prepared geometry across frames where possible. Preview cancels or drops superseded work and must not queue scrubs behind Final. Final starts with conservative backend and disk preflight, then uses a bounded queue and unmodified sequence settings. Bind each native preflight, start and status receipt to its exact derived frame generation and job; do not treat the base snapshot generation alone as proof that a frame's overrides were applied.
- Stage complete per-frame EXRs and an immutable frame ledger before encoding. Re-read and hash each staged file, independently from recorded hashes. A cancelled job keeps its staging set private; future resume must match the exact snapshot and validated artifacts. Keep raw EXR masters; exposure/display transform, any qualified temporal denoising and MP4 encoding produce explicitly separate derivatives. Do not launch the final film while full-scene native Final remains unqualified.

## Implemented and tested in this draft

Run `node --test tools/penumbra/animation_workspace.test.mjs`. The transport-neutral model in `tools/penumbra/animation_workspace.mjs` uses exact integer frame/fps pairs and a half-open sequence. Explode-open ends at full separation; open-and-return requires an even frame count, reaches full separation at its exact middle frame, and omits the duplicate assembled endpoint. The model rejects a stale document/track/render revision, ambiguous selections and unnecessary Final export. The Final qualification record is an adapter seam, **not** a new RPC or a capability request: the trusted adapter must obtain the scoped grant from actual native preflight. It is not safe to accept the record from untrusted input. The separate receipt check refuses partial, misordered, wrong-revision, wrong-format or hash-mismatched sequences.

There is no new workspace registration, timeline widget, document serialization, motion evaluator adapter, encoder, or delivered video in this slice. Native pose/lights integration, per-frame job binding, disk/renderer preflight and real cancellation need desktop wiring and an authentic short Opus proof before the 4K run. Keep image quality gates separate from storyboard checks.


## Opus storyboard frame binding

`tools/penumbra/animation_opus_frames.py ORIGINAL.json OPUS-V.sc NATIVE-READBACK.json`
reuses the authored-scene and storyboard audits. Each sample has an exact
frame/time pair and SHA-256 identity over its evaluated camera, light and
occurrence-motion payload. The clip binds the captured scene, complete saved
settings, sampled timeline and frame rate. The command emits only aggregate
evidence; it never saves, stages or submits a project.

A camera/light-only sample lowers to the existing inline `settings` form
of `render.preflight` and `render.start`. It changes only the frame's
dimensions, saved camera orbit/target and the selected rectangular light's
`center` and `radiance`. The gain is applied to linear RGB radiance, not
sent as an extra RPC field. Other lights, materials, aging, coatings and raw
EXR options are preserved. Samples requiring object motion explicitly refuse
this direct path until the native scene adapter can stage them. Vehicle motion
carries the perimeter route's chassis position and full local axes, bound to
nine stable target records. The seven rotor candidates carry phase only:
their pivot and final transforms are a native staging task, not part of this
qualification.

In the 701-body private M2 diagnostic/archive readback, all 1,440 4K samples
bind deterministically, 504 lower to an ordinary camera/light-only request,
and 936 refuse direct submission because they require occurrence staging.
These are not results for the latest expanded Opus V or an animation render.

Run `python3 tools/penumbra/animation_opus_frames_tests.py` for direct
frame-lowering tests, including wrong-light, stale payload and accidental
static-motion submission controls.

### First authentic native preflight

The Radeon tiled Final host received frame 310 through
`Session::execute("render.preflight", ...)` using the inline saved job.
The named reference fails at the existing glass/opaque intersection
(indices 233/238), as do the light-only, orbit-only and 4K-dimensions-only
controls. Changing the camera target alone fails at both 1280 × 720 and
3840 × 2160 on retained chassis triangle 1027
(`Chassis - graphite ceramic`). The changed target is therefore a
separate capture-representation problem to investigate, not a reason to
ignore bad triangles or to move the camera away from the problem.
No geometry edits or occurrence transforms were applied, no job was
started, and the archive bytes and in-memory document identity were unchanged.

### Camera target versus retained geometry origin

The HD and 4K native frame-310 preflight failure is not caused by more
pixels, by the light change or by authored mesh degeneration. The current
GPU payload quantizes every world position relative to the camera target.
An unchanged thin chassis triangle has FP64 world area 0.00456636538 mm².
With the saved target it retains 0.00469079395 mm² when the packed words
are evaluated in FP64. With the animated target its area at the same
precision is only 0.00001473562 mm² (three distinct vertices); the native
Float32 cross product then collapses to zero. A bigger geometric tolerance
cannot recover the coordinates lost during packing.

A read-only CPU replay reconstructed all 799,032 native-world triangles
of the exact 701-body archived derivative and emulated the renderer's
packing and cyclic narrow-triangle checks. With the animated target, 448
triangles lose a distinct packed vertex and 98 more fail the cross/area
check, across six bodies. Both the saved target and the once-computed
scene midpoint admit 799,020 ordinary triangles and the same 12 cyclic
recoveries, with no packing refusals. The source archive was not modified.

The next implementation should freeze a stable world origin per prepared
scene or clip, separate from the camera target used to frame a shot. The
camera rays, geometry, finite lights, optical models, texture origins and
aging must share that exact origin. Validate actual independent native
stills from two separated camera targets, saved shot parity and optical
admission before giving it a production profile. The projection above is
CPU packing evidence, not proof that the original optical intersections
are resolved, nor proof that every newer derivative fits. See
`tools/penumbra/boundary-reference/camera_anchor_audit.py` for the pinned
read-only per-mesh control used to reproduce the original failure.

### Native fixed-origin prototype

An explicit experimental Tiled Final host now takes one finite world
origin when the caller registers it. Geometry, optical bounds, camera-ray
origin, finite emitters, texture-map origin and aging all use that same
translation in admission and execution, including tile resets. The
camera target still determines framing. Existing hosts and raw scanline
entry points use their old origin selection; the desktop is not switched.

Two independent camera targets rendered a finite-lit four-tile fixture at
2× on Radeon and llvmpipe. For each pose, the new and existing route have
bit-exact alpha and PNG, and maximum linear RGB difference 1.193e-7. The
camera movement changes the two fixed-origin images, so the render is not
reusing one camera. In the actual saved 701-body Opus derivative, Radeon
and llvmpipe now pass the frame-310 target's chassis preparation and
refuse at the same old optical overlap as the saved target, without
skipping a mesh or mutating the document. No full shot was rendered.

A native Animation Workspace sequence should derive and freeze the origin
from an authorized, bounded clip or prepared scene. This prototype does
not yet select that anchor for users or guarantee an arbitrary moving
component remains inside the capture bounds. New scenes and texture/aging
combinations still require dedicated integration and save/reopen checks.

### Native saved-camera sampling

The read-only engine camera sampler now shares the existing exporter’s
camera-key parsing, validation, easing and interpolation. The caller
supplies a saved Render Workspace camera and a bounded frame range on
the same inclusive grid as native joint, motion-study and exploded poses.
Taking a half-open render range avoids repeating the endpoint. Sampling
does not move the captured camera or the interactive viewport.

The native example exercises 1,440 frame samples, exact sequential/seek
agreement with the CAD pose grid, a held step cut, easing, continuous
multi-turn yaw and malformed-input refusal. It also reruns the original
joint, contact and named exploded-view probes. This is not a light track,
editor timeline, preview connection or production Opus export.

The headless Workspace clock adapter reconciles half-open clip export
with the native inclusive pose/camera API: for N display frames it
normally requests an N+1 evaluator grid and never displays the duplicate seam.
An open-only explosion instead requests N evaluator frames, so the final stored
frame is fully open in the native pose, not just in the UI preview.
Camera, light and pose receipts cannot join unless the clip, capture
generation, requested frame/range, grid, frame rate and targets match.
The adapter does not invoke native evaluators or connect a desktop timeline.

### Native finite-light sampling

The read-only engine sampler also accepts an immutable set of actual renderer
point/spot and rectangle light inputs, and a clip's per-light key lists. The
returned rig for each frame is directly usable as typed renderer options; it
uses the same integer frame grid, easing, and key-boundary behavior as the
camera sampler. RGB output is scene-linear (point/spot colour multiplied by
intensity, or rectangle radiance). A key can independently change it or the
light's world-mm position; an omitted field takes the base rig's value.
Untargeted lights remain unchanged. Slots are local to the frozen rig
revision, so UI rig edits must invalidate the binding. No interpolation
creates, removes or rotates a light, or animates the environment. This is
native sampling only: authoring, timeline/tool wiring, submitting the combined
camera/CAD/light state and exporting a rendered Opus clip remain open.


### Raw sequence acceptance (offline)

For a pilot export, independently pin an ordered ledger containing the
scene SHA-256, expected dimensions, FPS, and each zero-based frame's pose
and EXR SHA-256. Export linear raw masters as `frame-0000.exr`,
`frame-0001.exr`, and so on. Run
`python tools/penumbra/checks/check_animation_masters.py LEDGER PIN DIRECTORY`.
It audits the EXRs in order, preserving the raw files and refusing gaps,
extra masters, reordered or mismatched digests, and incorrect format.
This standalone audit does not authenticate the pose producer, check
temporal motion/denoise or encode a film. A native short clip must pass
both integrity and image/motion quality gates before the full Opus run.

For an independent pre-render check, also pass `--pose-plan PLAN
--pose-plan-pin PLAN_SHA256`. Pin that plan before exports exist. Use the same
schema, scene, resolution, rate and frame-count fields as the export ledger,
with an ordered `poses` array of hashes instead of `frames`. The two
independently pinned files must agree on every pose and its position in the
timeline; matching a plan alone still does not prove that the GPU executed
the poses it was given.
