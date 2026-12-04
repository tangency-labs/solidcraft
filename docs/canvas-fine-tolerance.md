# Fine tolerance adjustment over a canvas

This step adds the existing fine-wheel interaction developed by CoolAlien999 to
raykholo's Canvas to Sketch foundation. ChatGPT and ChatGPT Work assisted design,
implementation, tests and documentation. Selection and resolution changes remain
separate parent steps.

## Interaction

With a region active, Alt-wheel over its image adjusts that region's tolerance
(Option-wheel on macOS). Slow input applies hundredth-of-a-percent steps. Faster
input covers more tolerance; slowing down or pausing returns to fine adjustment.
Only the active region changes. Tolerance remains between 0 and 100 percent.

These are colour-tolerance increments, not pixel-distance increments. A connected
region can still join another region abruptly at a threshold. Fine input does not
guarantee that every desired contour or single-pixel boundary is selectable.

## Shared input ownership

`Scope::CanvasTrace` declares `ModAction::TraceTolerance` with an exact Alt match
in the existing shared modifier registry. Combined selection/zoom modifiers do
not also activate this action. The binding is marked rebindable in the registry;
this step adds no new Preferences page or design-format setting.

The viewport offers matching wheel input to the trace tool before camera
navigation. `modifier_wheel_pending` observes without consuming. `modifier_wheel`
normalises valid vertical Move events to line-sized notches and consumes matching
events. Unmodified events, horizontal-only events, pinch zoom and gesture
boundaries remain available to their existing handlers. Smoothed consumed input
is not replayed as a later camera zoom.

The tool checks the image, active selection and work state before taking input.
Ordinary wheel navigation remains available without the trace modifier. The
routing of Alt-wheel while tracing is a deliberate interaction change for review.

## Precision and lifecycle

Fractional input accumulates before a hundredth step is applied. Acceleration is
bounded and uses event timing and direction. An idle interval, a direction change
or a changed active region resets the relevant transient input history. The
normalised tolerance is used by the same preview and command path as the slider;
other regions retain their values.

Wheel state belongs to the transient trace state and is not saved in a design.
Closing the tool drops it. The existing selection integration, tolerance
normalisation and scratch-session tracing contract are retained.

## Validation scope

Reused tests cover camera isolation, return to fine steps, bounded time-based
gain, fractional hundredth steps on only the active region, event normalisation
and preservation of other modifier combinations. Shared navigation tests retain
the upstream touch and rectangle cases unchanged. Actual execution results and
native recordings must be reported separately; preparing these tests is not a
successful test run.
