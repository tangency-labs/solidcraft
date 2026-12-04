# Quick Render: integration proposal

The initial workflow is **Rendering → scene preset → quality preset → Render**.
Preview starts automatically; personalizing the shot is optional. This is a
backend proposal for review, not a desktop implementation or a UI layout.

## Two independent presets

| Preset | Applies | Keeps |
| --- | --- | --- |
| Scene, initially Studio and Workbench | A light rig or environment, background, stage, and initial camera framing | CAD geometry and part/face appearances; preserve an explicitly edited camera unless asked to reframe |
| Quality, initially Quick / Standard / Final | Output size and bounded sampling/finishing settings supported by the selected host | Camera, framing, stage, materials, lights, and environment |

Save resolved values and pinned assets with the shot, not a live pointer to a
mutable preset. Preserve untouched settings across preset application. Define
camera framing once on entry or with an explicit reframe action; zooming or
orbiting later must not be overwritten when quality changes. A disabled effect
must explain its reason, not silently choose another renderer.

## Reuse the native command boundary

- `render.backends` reports backend metadata and limits; it is not a GPU probe.
- `render.scene` and `render.library.targets` provide stable assignment targets;
  do not bind UI appearance to render triangle indices.
- `render.settings.get` / `render.settings.set` read and write a named setup.
  `render.preset.resolve` and `render.preset.apply` already have revision-checked
  support for native studio lighting and staging presets. They preserve camera
  and engineering data. `render.camera.fit` fits view state only; it is not a
  saved-shot operation. Reuse these contracts where appropriate; a single UX
  gesture must not produce partially applied scene settings.
- `render.quality.prepare` already has read-only fixed-sampling projections on
  supported profiles. It is not a convergence promise, a Penumbra feature
  compatibility check, or a shot mutation.
- Preflight the exact named or inline shot that will be sent to `render.start`.
  [Saved Penumbra setup routing](SAVED_WORKSPACE.md) describes the request-only
  experimental selector on the registered native host. Keep it out of the UX.
- Use `render.status {job}` and `render.cancel {job}`. Keep the job's captured
  scene generation; a CAD edit does not mutate an in-flight final image.
  Export only the completed job using `render.export`. Keep the raw linear EXR
  separately from a denoised display image when both are available.

## Sketch for the live preview contract

The current job API can return preview metadata. A dedicated live-preview
session and image transport are proposed, not existing command names. Keep the
preview responsive and cheap while dragging, refine on idle, and let the last
displayed frame remain visible (marked stale) until the latest one is ready.
The preview should use the shot's framing and tone mapping; disclose effects
that are unsupported or available only in Final.

Every frame carries a session ID, shot revision, work serial and progressive
sample index. The UI accepts only the current identity and a strictly newer
sample. Coalesce pending edits, cancel superseded work, and retain unapplied
geometry invalidation across cancelled jobs. Camera, light and material edits
do not by themselves require retessellating CAD; display-only corrections
should reuse the previously accumulated film where possible. A final render
uses its own immutable shot; preview traffic cannot cancel it.

The [revision reference](../../tools/penumbra/preview-contract/preview.mjs) is
a headless model, not app code. Run its seven deterministic checks with:

```sh
node --test tools/penumbra/preview-contract/preview.test.mjs
```

The first acceptance test should frame one authored part, apply Studio and
Workbench, edit a part finish, change quality without moving the shot, and
render/export PNG plus the retained raw EXR. Then replay a rapid edit sequence,
observe stale-frame rejection and cancellation, and measure latency on a real
desktop. The logic tests establish ordering only, not latency or visual parity.
