# Animation Workspace: Opus-first slice

This is a focused companion to Judith's [Animations RFC #8330](https://github.com/tangency-labs/solidcraft/issues/8330), not a change to that discussion or a commitment to implement every idea in it. The first useful workflow is an existing Opus V shot with a moving camera, one or more lights, and independent motion channels for the rotor and vehicle. It does not need a third rendering pipeline or a general-purpose animation editor.

## Minimal controls

| Control | Implementation target |
| --- | --- |
| Play / Pause | Advance the same frames that scrubbing and export evaluate. Preview can skip display frames under load but cannot retime the final sequence. |
| Timeline | One scrubber with frame/time display, in/out stops for draft checks, and read-only lanes showing camera, lights, objects, and exploded motion. First release can load the existing Opus storyboard without a keyframe editor. |
| Explode | Select an existing exploded view by stable ID; preview opened or open-and-return. Do not invent directions, mutate the assembly, or imply simulated physics. |
| Export | Draft PNG sequence for review, or qualified Final EXR sequence. A video or contact sheet is a separate derivative. Report frame progress and cancellation without declaring incomplete output finished. |

The initial Opus output preset is one minute at 24 fps and 3840 × 2160, or 1,440 frames. One active camera may change its parameters and target across shots and editorial cuts; camera selection need not be generalized yet. Compare the opening, optical bench, rotating assembly, car-follow and closing sequence with the existing [storyboard gate](opus_storyboard_gate.md). FSR, frame interpolation and dynamics are outside this first slice.

## Reuse and integration boundary

- Keep the CAD viewport's animation export as it is. The current [motion exporter](https://github.com/tangency-labs/solidcraft/blob/main/crates/engine/src/cmd/motion_animation.rs) already evaluates an exploded view, a joint or a motion study on a copy, with camera evaluation and GIF/APNG/PNG sequence output. Share its non-mutating pose and camera logic; do not make Penumbra use its display-pixel output or inherit its sequence limits. The existing schema's 1,000-frame bound cannot deliver the 1,440-frame target.
- Keep the animation evaluator outside the UI. Bind document identity, scene generation, track revision and an immutable Render Workspace settings revision. Resolve stable IDs for the active camera, selected lights, named view and occurrences once; reject missing or ambiguous dependencies. The prototype checks ID shape and uniqueness, not whether IDs exist in a document.
- Evaluate camera, light and instance values from the same rational frame clock and immutable tracks for play, scrub and export. The evaluator should use the existing Opus storyboard and existing exploded-view transforms, returning overrides for a transient render snapshot, never committing CAD commands. Make an overlapping transform from two authored lanes a preflight error, not a last-write-wins policy.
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
