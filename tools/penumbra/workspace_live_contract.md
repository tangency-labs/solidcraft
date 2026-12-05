# Render Workspace live dispatch reference

This isolated headless model adds a host-action boundary to the existing
preview revision model. It is not the desktop implementation, a latencies
benchmark, a backend migration, or a scheduler enabled in the application.

- Entering the workspace queues the initial Penumbra preview automatically.
  Continuous drag keeps an earliest refresh deadline rather than starving
  the preview with a trailing-only debounce. Idle refinement uses the
  newest captured shot and a new work serial.
- A single preview slot includes starts awaiting acknowledgment and jobs
  awaiting cancellation. While the slot is busy, the scheduler keeps only
  the newest desired shot and a union of unapplied invalidations. Once a
  start responds, a superseded job can be cancelled by its actual job ID.
  The live adapter registers the exact native lease even when a start returns
  bad metadata, or the RPC marks it stale because the options changed.
  Consume the complete RPC start receipt rather than dropping its stale bit;
  the affected job is cancellation-only and cannot publish via the legacy
  frame path.
  A cancel request or terminal status does not free the native slot. Only
  the exact JobHandle's independent `work_released()` signal may do so.
  That signal is not serialized by `render.status`. `preparationReady`
  is false during an outstanding start and while a submitted job's work
  remains leased; use it to defer both replacements and Final preparation.
  Timeout/device-abort enforcement is a separate native host responsibility.
- Before accepting a frame, verify session, shot revision, scene generation,
  serial, actual native job and monotone sample. Never let a former session's
  completion replace a reopened session's display. Presentation-only
  changes retain the film and retone it in the display stage, without
  restarting transport.
- Scene and quality scopes are independent. Studio, Workbench and Dark
  Studio may supply environment, lighting, stage, background or initial
  framing without touching material assignments or edited framing.
  Quick, Standard and Final only supply output and quality parameters;
  final preflight must still decline unsupported options. Final start owns
  a cloned scene and its independent job, outside preview cancellation.
- Producer integration should preflight the exact submitted setup, return
  captured scene generation/job ID, and make terminal acknowledgment
  observable through existing native status. The canonical selector is
  `penumbra`; legacy parsing belongs at the native request boundary. No
  additional desktop command names are implied by this reference.

Run the deterministic lifecycle and preset tests:

```sh
node --test tools/penumbra/workspace_live_contract.test.mjs
```
