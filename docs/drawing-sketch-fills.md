# Fills and hatch patterns on a sheet

A fill belongs to one saved sketch of a sheet or of a view. It keeps the identities
of its complete outer boundary and every hole. On a sheet's sketch it uses paper XY
millimetres from the sheet's lower-left corner, independently of display units.

On a view's sketch it uses the model's millimetres, as the sketch does, up to 100 m
from the sketch's origin. The fill moves, scales and turns with its view. Its
pattern does not: the spacing, the angle and the pen are paper sizes, so a hatch
looks the same on a view at 1:1 and one at 1:10. While the view isn't drawn, the
fill isn't either, and says so.

These commands extend the [sheet-sketch receiver](drawing-sheet-sketches.md).
They use the open drawing's history; they do not create or evaluate model features.
The native canvas and pointer tools remain separate consumers of the shared scene.

## Create a fill

Create geometry with the existing sheet-sketch tools and finish the sketch.
Call `drawing.fill.profiles` with its exact encoded sketch ID. Its
`fill_profiles.boundaries` lists complete, certified source-curve identities;
`uncertified` counts profiles that cannot supply that identity.
An incomplete profile search refuses the inspection instead of offering guesses.

A Fill tool picks by a point instead. The engine's `fill_profile_at` takes the
innermost closed profile under a point, in the sketch's own millimetres: in a ring
between a rectangle and a circle, the ring, not the rectangle round it. It answers with the same
complete boundary. It refuses with "No closed region here." where no closed
profile holds the point, and names a region whose edges are only pieces of
curves. The sketch is searched once and kept until an edit changes it, so the tool
may ask on every pointer move.

Copy one complete boundary into `drawing.sketch.fill`. For example, replace the
IDs and boundary below with values returned by inspection:

```json
{
  "sketch": "<encoded sheet-sketch ID>",
  "boundary": {"outer": ["<curve ID>"], "holes": []},
  "paint": {"kind": "solid"}
}
```

Curve IDs within each boundary and the hole list are canonical, ordered values.
Preserve the complete inspected identity. A profile index, a nearby point, an
incomplete curve set or the outer boundary without its current holes cannot
replace it. Complete source coverage does not certify every geometric or
manufacturing property of the source sketch.

Solid paint retains the source region's exact supported paper segments, including
conics and higher-degree Beziers. The selected writer may refuse a curve that its
shared grid cannot represent. It does not replace that curve with chords.

### With the mouse

**Drawing Layout > Insert > Hatch**, or Hatch in the sheet's right-click menu. An open sketch
is finished first.

- The closed shape under the pointer lights up: a sketch on the sheet or on one of its views.
  Where shapes lie over each other, the smallest on paper is taken. A shape inside another is
  its hole, and is filled by its own click.
- Each click fills one shape and is one undo step. A shape that is filled already takes the
  card's pattern and line width instead of a second fill.
- The card has the pattern (solid color, lines at 45°, crossed lines at 45°, and the patterns
  saved in the drawing) and the width of its lines. An empty width is the drawing's thin line.
- Where nothing can be filled, a click says why. Esc, a right-click or Finish ends the tool.

A fill is an object of its sheet. A click where it is painted selects it and shows its card.
Edit Fill in the right-click menu and a double-click on the fill or on its Browser row open it
too. Delete takes the fill away and leaves the sketch.

**Pick another shape** on that card gives the fill another closed shape of its sketch at the next
click, in one undo step, with the same pattern and line width. A shape that another fill has is
refused. Esc, a right-click or the button again keeps the shape it has. A fill whose shape is no
longer in the sketch is mended the same way.

## Import and use patterns

`drawing.pattern.import` stores independent definitions inside the drawing.
Choose an original built-in with either request:

```json
{"kind": "builtin", "pattern": "lines_45"}
{"kind": "builtin", "pattern": "cross_hatch"}
```

Import PAT text with `kind: "pat"`, `source`, optional `units: "mm"` or
`"inches"`, and optional positive `scale` (default 1). PAT angles are degrees;
stored angles are radians. Lengths are converted once to paper millimetres.
The parser requires a final blank physical line after the last family.

```json
{
  "kind": "pat",
  "source": "*DOTS,Original example\n0,0,0,0,2,0,-4\n\n",
  "units": "mm",
  "scale": 1
}
```

The reply lists the saved patterns and their exact encoded IDs. Duplicate names
remain distinct snapshots. Importing another definition never changes an existing
fill's pattern. `drawing.pattern.inspect` reads one ID or the complete list.
`drawing.pattern.delete` refuses while a fill references the selected snapshot.

Use a saved pattern by ID, with an explicit physical pen width:

```json
{
  "sketch": "<encoded sheet-sketch ID>",
  "boundary": {"outer": ["<curve ID>"], "holes": []},
  "paint": {"kind": "hatch", "pattern": "<encoded pattern ID>", "pen_width_mm": 0.25}
}
```

Or name a built-in. The fill uses the drawing's snapshot of that built-in. If the
drawing has none, the fill imports one in its own history step: one undo removes
both, and a refused fill keeps neither. The reply names the snapshot's ID as any
hatch's.

```json
{"kind": "builtin_hatch", "pattern": "lines_45", "pen_width_mm": 0.25}
```

A closed shape of any curves takes a hatch: lines, circles, arcs, ellipses and splines,
with any holes, on a view at any turn. Its curves are followed by straight sides within
0.05 mm of paper, as a section's cut faces are, so a line of the hatch ends that near the
curve. Solid paint keeps the curves themselves.

Positive dash values draw, negative values leave gaps, and zero values place dots.
Phase follows the authored origin and signed member deltas across clipping and
holes. Dots are filled disks with the selected pen diameter. Their centres lie
strictly inside the region. Strokes use the clipped centreline and centred pen
width. Dots that cannot survive the actual writer grids refuse instead of becoming
empty geometry or zero-length strokes.

## Edit, loss and history

`drawing.fill.edit` takes an exact `fill` ID and optional replacement `boundary`
and `paint`, in the same forms as a new fill's. A replacement boundary must resolve completely now. An unchanged
edit adds no history step. `drawing.fill.delete` removes one fill.
`drawing.fill.inspect` reads one ID or all fills, with their boundary and paint.

A completed profile search that loses the saved boundary retains the last valid
region with `lost_boundary` status. Adding a hole changes the whole identity;
deleting a curve and drawing another nearby does not repair it. Undo can restore
the original association. Repair uses an explicitly selected complete boundary.
An unavailable source, failed solve, incomplete search or conversion refusal
reports failure separately and draws no new fill geometry.

Retention snapshots update atomically around affected sheet-geometry edits and
source-parameter changes, including named feature inputs. They join the command's
existing history step. Model undo/redo carries current retention for matching fill identities; Drawing undo/redo preserves it across unrelated paper edits. A full checkpoint restores its complete saved state, including its retained regions. Ordinary paper-property commands and read-only scene
extraction do not solve fills or mutate saved snapshots. Saved definitions,
identities and retained regions survive reopen. Deleting a sheet with explicit
`contents: "delete"` removes its sketches and fills together.

The scene paints borders, views, fills and then sketch strokes. Each fill keeps
its own object ID and `FILL` layer, and is one of the scene's objects, round its
paint. `drawing.scene.hit` takes it where it is painted, not in its holes. Its `fills` status list is separate from the
view and sketch lists. The provider shares region resolution for fills of the
same sketch and expands one stale fill per step.

`drawing.export` currently writes SVG. It names and refuses failed or lost-boundary
fills before touching the destination. The same prepared scene is available to
the PNG writer. App export dialogs, PDF command wiring and broader curve support
retain their existing owners.

## Bounds

Each drawing admits at most 1,000 fills, 1,000 pattern snapshots, 128 filled
sketches, 8,192 retained boundary pieces and 20,000 boundary curve IDs in all.
A boundary has at most 512 curve IDs and 128 holes. A source-update command
refreshes at most 128 filled sketches across the affected drawings.

PAT input is at most 1 MiB. A pattern has at most 64 families and six dash entries
per family. Generation retains its independent caps: 10,000 candidate lines,
2,000,000 work units, 65,536 clipping events, 200,000 dash visits and 40,000 marks.
Unsafe numeric progress, a dash end or dot that rounding cannot tell from the
boundary, unsupported geometry or exhausted budgets return complete errors. These
bounds are admission and work policies, not accuracy certificates.
