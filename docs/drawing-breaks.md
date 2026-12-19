# Broken drawing views

Break View removes a span from a long part's drawing view. Its ends move closer
on the sheet and its linear dimensions keep their model measurements. The view
owns the breaks, so saving the drawing, opening it again and exporting its
sheet use the same cuts.

## Break a view on the sheet

Open a drawing sheet and choose **Drawing Layout → Views → Break View**.
Set the angle of the cut lines, the direction the part shortens and the
paper gap in the inspector. Hover over the view to see the first cut.
Click its two limits to remove the span. The tool stays active for another
pair. For an oblique cut on a horizontal rail, choose **Horizontal** as the
shortening direction to keep both ends aligned.

Escape cancels a first pick. With no pending pick, Escape or **Finish** leaves
the tool. Each completed pair is one document undo step. To change the
direction of an existing set, choose the new angle or axis and use **Redraw all
breaks** before picking the new lines.

## Break a saved view by command

Open the drawing and get the base view's ID from `drawing.inspect`, or use the
ID returned by `drawing.view.base`. For a 200 mm rail extending along the front
view's X axis, set the view scale to 1:2. Call `drawing.view.break` with that ID
and these parameters.

```json
{
  "view": "<view ID>",
  "angle_rad": -1.5707963267948966,
  "shortening_axis": [1, 0],
  "breaks": [{"start": 60, "end": 140, "gap_mm": 5}]
}
```

The two vertical lines enclose 80 mm of model length, or 40 mm on paper. A
5 mm paper gap leaves the rail 65 mm long on the sheet. A dimension between
the rail's ends still reads 200 mm. An oblique line angle with the same
shortening axis keeps both ends at the same height.

Read the saved definition with `drawing.view.inspect`. Each call to
`drawing.view.break` replaces the view's entire list in one undo step.
Include the existing bands to add another, omit a band to remove it, or pass
an empty list to restore the full view.

## Try the developer example

```sh
cargo run --profile ci -p solidcraft --example broken_view
```

For the reproducible oblique sample, append `-- --oblique-sample`. Its two holes
and both long edges remain horizontally aligned. The cut angle controls the
boundary lines; this horizontal fixture always shortens along X.

`cargo test --profile ci -p solidcraft-ui-egui --test broken_view_preview`
renders that actual preview UI without a desktop window to
`target/broken-view-review/aligned-oblique.png` for visual review.

To render a saved rail in the Drawing workspace at two window sizes, run
`cargo test --profile ci -p solidcraft-ui-egui --test broken_view_preview render_saved_broken_view_on_sheet -- --ignored --exact`.
The sheet images and a native design, `broken-rail.sc`, are written to
`target/broken-view-review/`. Open the design and its drawing to try changing
the break on the same dimensioned part.

1. Choose the line angle before placing a pair. The initial angle is -90 degrees.
2. Start Broken View, then click the first and second lines on the sample view.
   The tool stays active for further pairs; all pairs share one angle.
3. Right-click or Escape cancels the pending pair. With no pending pair, it
   finishes the tool. Completed edits support local Undo, Redo and Clear breaks.
4. Change the paper gap for subsequent pairs, the straight/zigzag appearance, or
   the view scale (1:1 or 1:2). Gaps remain paper-sized when the scale changes.

An undo/redo restoration can be refused if its gap would not shorten the view
at the current scale. Geometry and history remain unchanged; restore the previous
scale to retry that edit.
The example also refuses edits that remove every sample edge, preserving the
previous display instead of trying to fit an empty canvas.

The angle control is disabled while a first line or any completed break exists.
Cancel the pending pair and clear completed breaks to choose a new angle. This
is a restriction of the shared-angle prototype, not the final Drawing task UI.

The original fixture is a 240 by 70 mm rectangle with two explicitly sampled
polygonal holes. The displayed true-length label describes that fixture; it is
not a production dimension or evidence of analytic-curve clipping. The canvas
shows the shortened result. Placement uses the inverse map to recover original
model coordinates from this display; clicks inside an empty paper gap are
ignored. The example uses temporary state and has no save/load.

## Geometry contract

`solidcraft_geom::drawing_break::BreakMap::new(angle_rad, shortening_axis, scale, bands)` takes
parallel bands in original view-plane model millimetres. The line angle is
anticlockwise; its normal is `(-sin(angle), cos(angle))`. Each band's `start` and
`end` are coordinates along that normal. The independent shortening vector is
normalized; `(1, 0)` preserves y and `(0, 1)` preserves x. `gap_mm` is measured
in paper millimetres along that axis. Cuts parallel or nearly parallel to the
shortening axis (`abs(normal dot axis) < 1e-6`) are refused.

The map scales uniformly, removes each open band interior, and translates the
retained pieces only along the shortening axis to leave the requested paper gap.
Oblique cuts therefore preserve alignment across that axis. Both boundary
lines remain drawable. `to_paper` returns no point inside a removed span;
`to_model` returns no point inside a paper gap. `line` clips straight segments
at the band boundaries before translating each retained piece; `placed::arc`
splits a circular arc exactly where its circle crosses a boundary, and
`placed::stroke` cuts a whole stroke, turning any other curve into chords within
the view's chord first. Measure original geometry, never the shortened
displayed fragments.

Construction normalizes reversed endpoints, sorts bands, and rejects overlap,
touching bands, non-finite values and gaps that would not shorten the view.
There are at most 64 bands. Model components are capped at 1e9 mm and mapped
paper components at 1e5 mm. Boundary classification budgets 16 machine epsilons
of the scaled break coordinates, shortening and maximum paper extent together;
bands, retained spans and paper gaps must exceed four such budgets. Centre
view-plane coordinates near the geometry; the caps do not certify accuracy.

## Engine command

All example geometry edits use `drawing.break.preview`, which leaves the source
design unchanged and creates no undoable document entry. For example:

```json
{
  "angle_rad": -1.5707963267948966,
  "shortening_axis": [1, 0],
  "scale": "1:2",
  "breaks": [{"start": 60, "end": 140, "gap_mm": 5}],
  "lines": [[[0, 0], [200, 0]]],
  "paper_points": [[32, 0], [65, 0]]
}
```

The result has two retained segments, ending at paper x=30 and starting at x=35,
and a total shortening of 35 paper mm. The first pick is in the gap and returns
`null`; the second maps back to model x=200 (within floating-point roundoff).
The result also reports the normal, normalized shortening axis, normalized bands
and paper gap intervals along the normal. `shortening_axis` defaults to `[1, 0]`.
For an oblique cut, a requested axis gap `g` occupies `g * abs(normal dot axis)`
in those normal-coordinate intervals. Forward mapping, clipping and inverse
picking all use the same directional translation.

Unknown fields and invalid input return errors. Input is capped before typed
parsing in every parameter-check mode: 64 bands, 2,000 segments, 2,000 picks and
64 bytes of scale text. More than 20,000 resulting pieces is an atomic error.

## Supported views

Use an unrotated base view with visible edges, or visible and hidden edges, and
parallel cuts. Round parts break like flat ones: on a shaft, tube or stepped
shaft seen side on, the cut lines cross its two silhouettes, and a tube's
hidden bore is cut at the same lines. The break marks span the visible outline.
Curved edges break too. A circular edge crossing a cut is split exactly where
it crosses, keeping its radius; any other curve (an ellipse, such as a hole seen
at an angle, or a spline) is cut as the chords the view draws it with. A hole
entirely inside the removed span disappears from the drawing.
Linear dimensions between points, straight-edge length dimensions, dimensions
between faces (a shaft's length between its end faces) and diameters between
a cylinder's silhouettes can span a break when their anchors lie on retained
geometry. An angle dimension can share a view with a break, added before or
after it, when neither of its edges crosses a cut at a slant: an edge wholly on
one side of every cut keeps its direction, and so does an edge running along
the shortening axis, such as a long bar's side, which the break only slides
along itself. The angle between a bar's mitred end and its long side is
therefore kept when the bar is broken in its straight middle. A cut across a
slanted edge would draw it turned, so it is refused, naming the angle
dimension. Each cut must meet exactly two distinct profile boundaries, straight
or curved. A cut through separated pieces, or through a hole as well as the
outline, is refused. Shaded styles and mixed-angle cuts need further work.
