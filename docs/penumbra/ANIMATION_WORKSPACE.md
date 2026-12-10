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

The initial Opus output preset is one minute at 24 fps and 3840 × 2160, or 1,440 frames. One active camera may change its parameters and target across shots and editorial cuts; camera selection need not be generalized yet. Compare the opening, optical bench, rotating assembly, car-follow and closing sequence with the existing [storyboard evidence in the development umbrella](https://github.com/tangency-labs/solidcraft/pull/26356). FSR, frame interpolation and dynamics are outside this first slice.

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

## Experimental desktop entry

Start with `SOLIDCRAFT_EXPERIMENTAL_ANIMATION=1` and the normal focused-view workspace layout enabled. The workspace switcher shows Animation with the existing `ws_animate` icon. Select a saved motion study to open its native timeline, play/pause, scrub and edit the existing joint keys. The native Exploded View tool supplies its editable preview. Export uses the existing viewport GIF/APNG path on a scratch copy; it selects saved studies or named exploded views by ID, and the latter can come apart and back together. The original design is not modified by export and a file chooser cannot silently change the source design.

This is not Penumbra frame export. Camera and light keyframes, clip composition, cancellable 4K frame sequences and the Opus film remain separate work. Neither the workspace flag nor this draft changes SolidCraft defaults.

The workspace timeline includes play/pause, loop, start/end and single-step navigation, time display, and scrubbing for saved studies and named explosions. Edit joint keys opens the existing native Motion Study editor at the selected time. The foreground timeline reuses the native evaluator on a scratch session, coalesces outstanding requests, rejects stale poses, and bounds preview to 121 samples while retaining source duration. This interactive sampling bound does not change the native export limits or solver. The workflow reference is the [Fusion Animation overview](https://help.autodesk.com/cloudhelp/ENU/Fusion-Animate/files/GUID-25E6D2E0-8057-4BFF-93B3-E7AEE2C4404A.htm); SolidCraft retains its own icons and assembly semantics.
