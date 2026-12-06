# Fine tolerance adjustment over a canvas

This step adds the existing fine-wheel interaction developed by CoolAlien999 to
raykholo's Canvas to Sketch foundation. ChatGPT and ChatGPT Work assisted design,
implementation, tests and documentation. Selection and resolution changes remain
separate parent steps.

## Interaction

Trace Region remembers the **Adjust tolerance with Alt/Option + wheel** option.
It starts off, leaving Alt/Option-wheel to camera navigation. With the option on
and a region active, Alt-wheel over the image (Option-wheel on macOS) adjusts
the shared tolerance. Slow input applies 0.01 percentage-point steps. Faster
input covers more tolerance; slowing down or pausing returns to fine adjustment.
All selected regions use the same tolerance, between 0 and 100 percent.

These are colour-tolerance increments, not pixel-distance increments. A connected
region can still join another region abruptly at a threshold. Fine input does not
guarantee that every desired contour or single-pixel boundary is selectable.

## Shared input ownership

`Scope::CanvasTrace` declares `ModAction::TraceTolerance` with an exact Alt match
in the existing shared modifier registry. Combined selection/zoom modifiers do
not also activate this action. The binding is marked rebindable in the registry;
the opt-in is saved in app preferences and surfaced only in Trace Region.

The viewport offers matching wheel input to the trace tool before camera
navigation. `modifier_wheel_pending` observes without consuming. `modifier_wheel`
normalises valid vertical Move events to line-sized notches and consumes matching
events. Unmodified events, horizontal-only events, pinch zoom and gesture
boundaries remain available to their existing handlers. Smoothed consumed input
is not replayed as a later camera zoom.

The tool checks the opt-in before inspecting wheel events. When enabled, it
checks the image, active selection and work state before taking input. Ordinary
wheel navigation remains available in either state.

## Precision and lifecycle

Fractional input accumulates before a hundredth step is applied. Acceleration is
bounded and uses event timing and direction. An idle interval, a direction change
or a changed active region resets the relevant transient input history. The
normalised tolerance is used by the same shared preview and command path as the
slider.

Wheel state belongs to the transient trace state and is not saved in a design.
Closing the tool drops it. The existing selection integration, tolerance
normalisation and scratch-session tracing contract are retained.

## Validation scope

The targeted test covers preference round-tripping, historical zoom with the
option off, and shared tolerance with the option on. Existing tests also cover
return to fine steps, bounded time-based gain, fractional input, event
normalisation and preservation of other modifier combinations. Shared navigation tests retain
the upstream touch and rectangle cases unchanged. Actual execution results and
native recordings must be reported separately; preparing these tests is not a
successful test run.
