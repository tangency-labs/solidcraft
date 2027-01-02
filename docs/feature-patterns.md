# Feature mirrors and patterns

Choose **Mirror**, **Rectangular Pattern**, **Circular Pattern** or **Pattern on Path** from the Solid
Create panel and set **Object Type** to **Features**. Select the source features
in the timeline or pick their faces in the viewport.

Feature copies replay the source operations: a patterned hole cuts the target
solid, and an additive feature adds material. The mirror's New Body / Join
selector belongs to body copying and is hidden for feature replays.

Pattern copies of a feature that made a new body are named after that body, as
body-pattern copies are: patterning a feature that made `mount` gives `mount`,
`mount (2)`, `mount (3)`, skipping names already in use. A pattern given its own
body name numbers its copies after that name instead. A body that never got a
name of its own keeps counted `BodyN` copies. A copy's stored or
renamed name stays with it, and a copy added by raising the quantity is numbered
after the highest stored `mount (n)`. A feature that makes no body changes the
bodies it names, as a copied hole cuts its target.

Select the mirror plane, rectangular directions or circular axis using the
selection inputs. Click an input to pick into it; click a selected item again to
remove it, or use its clear button. The preview uses the same commands as OK.
Cancel leaves the design and undo history unchanged.

Rectangular feature patterns have two direction columns, each with a Distance
Type, its values, Flip and Center controls. The Distance Type says what is given:
Quantity and Spacing (the default), Quantity and Extent (the spacing is the extent
divided by one less than the quantity) or Spacing and Extent (as many copies as
fit in the extent: 80 mm at 15 mm makes 6, the last at 75 mm). With Spacing and
Extent, Copy at the end adds one more copy exactly at the end of the extent when
the spacing doesn't divide it, so only the last gap is shorter. A centred
direction set by Spacing and Extent reaches half the extent each way from the
original, with as many copies on each side; Copy at the end then adds a copy at
either end. Quantity and List takes the gaps between neighbours as a
list separated by semicolons and uses them in turn, then from the start again:
`10 mm; 20 mm; 30 mm` with Quantity 5 puts copies at 10, 30, 60 and 70 mm.
Centred, the list runs out from the original on both sides. Extents and total
lengths must be greater than zero: use Flip to run a direction the other way.
Patterns of bodies, components and faces have the same Flip and Center controls.
Directions can meet at any angle. A missing second direction
produces a single row. Direction vectors are saved with the
feature; editing a picked guide later does not change these saved vectors.

**To Object** uses a straight edge perpendicular to the pattern direction, a
planar face, or a plane to set the last copy's position for features and bodies.
**Offset from** leaves that much distance toward the original, along the pattern
direction. The quantity includes the original. On a 200 mm plate with the first
hole at 10 mm, choose the far edge, enter 10 mm for the offset and set the
quantity to 7. The last hole is at 190 mm and the pitch is 30 mm.

In a rectangular, circular or path pattern, turn on **Instances to skip** to
pick individual copies in the viewport. Each opening in a copied multi-hole
feature has its own marker. Instance 1 is the original and always stays;
instance 2 is the first copy. Openings at the same placement share its instance
number and can be skipped separately.

Green markers stay and red markers are skipped. Click a marker or drag around
several to toggle them. The toolbar's **Select** panel controls the drag shape:
turn on **Lasso** for a freehand loop, or leave it off to use a box.
**Ctrl/Cmd-click** toggles. **Shift-click** toggles by default and only adds copies
to the skip list when the add-only Shift preference is enabled. Use **Restore**
beside a skipped item to bring it back, or **Clear skipped instances** for all
copies. Editing a saved pattern shows its skipped copies again.

Selections follow the original sketch point, profile or body rather than its
position in a reordered source list. Deleting an opening keeps its exclusion
dormant; drawing a new opening at the same position does not transfer the
exclusion to it. Reducing Quantity can also leave a saved placement outside the
pattern. The pattern warns and keeps that exclusion, which becomes active again
when its source and placement return.

The three pattern commands accept the same exclusion options for Features and
Bodies. `skip: [2, 4]` leaves out whole placements, including any openings added
to their source later. `skip_members: [[2, "Hole pair", 0]]` leaves out only the
first opening of the feature named **Hole pair** at instance 2. The member index
starts at zero and is resolved when the selection is made; saved selections
follow their original source after reorder, save/reopen, undo and redo. A source
feature ID can be used instead of its name. For a body pattern, use source 0 and
the body's current index in the selected bodies list.

New selections must refer to existing copies and source members. Invalid
instance numbers, sources and members are refused without changing the design.
When editing an existing pattern, its unchanged saved exclusions may remain
dormant. Saved selectors can be sent back unchanged through the command API.

Circular feature patterns have Quantity, Total angle, Flip and Center controls.
Six instances over 90 degrees use 18-degree steps, including both ends of the
arc. A full circle divides 360 degrees by the quantity without duplicating the
source at 360 degrees. A drag of the grip at the end of the arc sets the total
angle, and in Pattern on Path a drag of the mark on the path sets the spacing or
the distance.

Quantities include the original. Center keeps the original fixed and alternates
copies on its two sides. For four instances the slots are `0, +1, -1, +2`;
Flip changes them to `0, -1, +1, -2`. This also chooses the extra side for an even
centered circular pattern. Rectangular directions have independent controls.

Double-click a saved feature in the timeline to edit it. Mirrors and patterns
retain their feature sources, including features that created bodies, and
patterns retain their placement controls and arbitrary direction vectors after
save/reopen. Source edits recompute the copies. Undo and redo cover the whole edit.

The command forms share sketch patterns' alignment names:

```json
{"command":"solid.pattern.rectangular","params":{"features":["Hole1"],"dir1":[1,0,0],"count1":4,"spacing1":15,"dir2":[0.6,0.8,0],"count2":2,"spacing2":20,"alignment":"center","alignment2":"center","reversed":true,"reversed2":false}}
```

```json
{"command":"solid.pattern.circular","params":{"features":["Hole1"],"axis":{"origin":[40,60,0],"dir":[0,0,1]},"count":6,"angle":"90 deg","alignment":"center","reversed":true}}
```

Omitted alignments default to `right`, and omitted reversals to `false`, preserving
older designs. `left` is also accepted by the command API. New placement values
are stored through the pending document-format migration.

## Stable names for body copies

The command forms of `solid.pattern.rectangular`, `solid.pattern.circular` and
`solid.pattern.path` accept an optional `body_name_template` string when copying bodies.
For example:

```json
{"command":"solid.pattern.rectangular","params":{"bodies":["Rail block"],"dir1":[1,0,0],"count1":5,"spacing1":20,"body_name_template":"Block {i}"}}
```

The original keeps its name, `Rail block`. The four new bodies are `Block 1`,
`Block 2`, `Block 3` and `Block 4`. Quantity includes the original; `{i}` counts
only new bodies, starting at 1 in the pattern's existing copy order. When several
source bodies are selected, copies of the first source come first, followed by
copies of each later source, with numbering continuing across sources. Picked
placements use the same rule.

The pattern saves the template and applies it on every rebuild. Changing
`count1` to 7 in this example gives `Block 1` through `Block 6`; rebuilding or
saving and reopening preserves those names. The template must contain `{i}`
when more than one new body is made. A name that clashes with another body is
refused, and the error identifies the conflicting name.

Leaving out `body_name_template` keeps the existing naming behavior, including for old
designs. The template is for separate body copies, not feature replays,
component occurrences or joined pattern results.

The design stores the template as `body_name_template`, separate from the legacy
`body_names` list of pinned names. The existing `body_names` command input remains a list of explicit pinned copy names.
Giving both inputs is refused: choose pinned names or a template.

A copy named by a template cannot be renamed with `body.rename` (including a
bulk rename). Change the pattern's template or clear it before renaming the copy.
Copies without a template can be renamed as usual. Sources omitted during a
rebuild keep their numbering slots, so later sources' copies keep their names.
`timeline.redefine` accepts the inspected `body_name_template` directly, or the
existing `body_names` list. The template must be a nonempty string.

## Uneven steps along a path

In **Pattern on Path**, with **Distance Type** at **Spacing**, turn on **Uneven, by a formula** to
give each copy a place of its own. The formula says how far along the path from the original a copy
sits, and `n` is the copy's number: 1 for the first copy, 2 for the second. `5 mm * n^2` puts the
copies 5, 20, 45 and 80 mm along, so the gaps grow. The formula can use the design's parameters.
Inside it `n` is always the copy's number, also when the design has a parameter `n`. In a script
this is `distance_formula` of `solid.pattern.path`.
