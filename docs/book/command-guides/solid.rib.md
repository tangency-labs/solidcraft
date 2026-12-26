Add a thin wall along an open sketch line, filled out to the faces of the part: a gusset in the corner of an L-bracket, or a stiffening rib on a wall. You draw where the rib's edge goes, and the rib fills from there to the part.

#### Before you start

- You need a body and a sketch with an open line (or chain of lines) for the rib's outer edge. The line doesn't have to touch the part, but the rib must have faces to fill to.
- For a gusset, sketch on a plane through the middle of the bracket, and draw the line across the corner from one leg to the other.
- With Direction on In plane, the rib fills from the line toward the part inside the sketch plane, and Thickness is across that plane.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Curves | The open sketch line or lines for the rib's edge. | A diagonal line across the inside corner of an L-bracket. |
| Direction | In plane: the rib fills from the line within the sketch plane, Thickness across the plane. Normal: the rib grows along the sketch's normal instead, Thickness across the line. | In plane for a gusset. |
| Operation | Join adds the walls to the part. New Body trims them to the supporting solids and keeps the result separate. | Use New Body for a removable divider. |
| Thickness | How thick the rib is. It starts at 2 in the design's unit. | 0.25 in for a gusset on a 0.25 in bracket. |
| Growth offset | Shift the start from the sketch in the first growth direction. A negative value moves it back. | Enter 2 mm to leave room for a lid. |
| Depth | How far the wall grows from its shifted start. Leave it empty to stop at the next face. | Use a fixed depth for a wall of known height. |
| Stop at | Pick a planar face or plane in place of Depth. The wall grows toward that plane, past any nearer face. | Pick the tray floor to pass a ledge above it. |
| Clearance | Stop short of the selected target by this distance along the growth direction. A negative value extends past it. | Enter 1 mm to leave a gap before the floor. |
| Depth 2 or Second stop | Grow the other way from the same start. Enter a distance or pick a flat face or plane, with its own Clearance 2. For one side, turn off Symmetric and leave both Depth 2 and Second stop empty. | Grow down to a floor and 3 mm up toward a cover. |
| Draft angle | Tilt both sides of each wall. A positive angle narrows the wall along the pull direction. Leave it empty for parallel walls. | With a 2° draft and a 10 mm wall growing down from the sketch, the base is about 0.7 mm thicker than the top. |
| Pull direction | Leave it empty to pull back toward the sketch. To set a direction parallel to the wall faces, enter X, Y, Z or a vector such as `[0, 0, -1]`. | Enter Z for a mold that opens upward. With Symmetric on, the same pull applies across the full wall. |
| Flip | Fill toward the other side of the line. | Turn it on if the preview fills away from the corner. |
| Symmetric | Off: the rib fills to one side of the line (or, with Direction on Normal, one side of the sketch plane). On: it fills to both sides, each to the next face of the part or to Depth, so the line is the rib's middle. A side that meets no part gets no rib. Flip does nothing while it is on. | Turn it on for a web between two walls, with the line drawn midway between them. |
| Extend ends (In plane only) | Off: the rib ends where the line ends. On: the line's open ends run on to the next face of the part, so the rib can reach the wall even when the line stops short of it. A thin wall can be skipped, so check the preview. It isn't shown when Direction is Normal. | Turn it on for a rib that meets a curved wall, where it's hard to end the line exactly on the face. |

#### Keep a divider below the lid

Draw the divider on a rim plane at a height of 20 mm. Set Direction to Normal, pick the floor at 3 mm under Stop at and enter 2 mm for Growth offset. The divider starts at 18 mm and reaches the floor, giving a height of 15 mm. Raise the floor to 4 mm and the divider becomes 14 mm high. A Clearance of 1 mm above the original floor also gives a height of 14 mm.

A selected face sets the direction, so Flip is hidden. Turn off Symmetric for independent stops. The wall follows the selected face's plane as the part changes. If that face or plane disappears, edit the feature and pick its replacement.

#### Try it: put a gusset in an L-bracket

1. Make an L-bracket: on the XZ plane, sketch an L with 3 in legs and a 0.25 in thickness, then extrude it 2 in symmetric so the XZ plane runs through its middle.
2. Start a sketch on the XZ plane. Draw a line across the inside corner, from 2 in up the vertical leg to 2 in out along the horizontal leg. Finish the sketch.
3. Click Rib. Click Curves and pick the line. Leave Direction on In plane and set Thickness to 0.25 in.
4. Check the preview fills toward the corner; if not, turn on Flip. Click OK. A 0.25 in gusset fills the corner, centered on the bracket.

#### Tips and common mistakes

- With Draft angle, the wall keeps its specified thickness in a plane perpendicular to the pull. That plane passes through the sketch origin for Normal, or through the midpoint between the line's ends for In plane.
- **Do** sketch an In plane rib on the plane where you want its middle. Half the thickness goes each way from that plane, so a rib sketched on an outside face hangs half off the part. With Normal, the rib grows out of the sketch plane instead, centered on the line: draw the line where the rib's middle goes, on a plane at the rib's edge.
- **Do** weigh Rib against a plain extrude. For one gusset on a machined part, a triangle sketched and extruded Symmetric works just as well. Rib pays off when the walls may change size (it fills to the new faces), when the faces it meets are curved or sloped, or when you need many ribs ({{#command solid.web}}).
- **Do** turn on Extend ends when the line can't end exactly on the wall, such as a curved wall. Sketch the line a little short and the rib can run on to the face. A thin wall can be skipped, so check the preview.
- **Do** keep a machined rib's thickness at least as big as the end mill that has to cut around it, and think about how the pocket beside it will be cut. A thin rib between deep pockets chatters.
- **Do** type the unit with the number when the print uses another unit. In a millimetre design, typing 0.25 in enters 6.35 mm.
- **Don't** close the sketch line into a loop. A rib needs an open line; use {{#command solid.extrude}} for a closed shape.

#### See also

{{#command solid.web}} makes a grid of ribs from several lines at once. {{#command solid.fillet}} rounds the rib's edges.
