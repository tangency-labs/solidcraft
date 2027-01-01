Add a thin wall along an open sketch line, filled out to the faces of the part: a gusset in the corner of an L-bracket, or a stiffening rib on a wall. You draw where the rib's edge goes, and the rib fills from there to the part.

#### Before you start

- You need a body and a sketch with an open line (or chain of lines) for the rib's outer edge. The line doesn't have to touch the part, but the rib must have faces to fill to.
- For a gusset, sketch on a plane through the middle of the bracket, and draw the line across the corner from one leg to the other.
- With Direction on In plane, the rib fills from the line toward the part inside the sketch plane, and Thickness is across that plane.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Curves | The open sketch line or lines for the rib's edge. | A diagonal line across the inside corner of an L-bracket. |
| Direction | **In plane** fills within the sketch plane. **Normal** grows along its normal. **Axis or edge** and **Vector** set a custom direction for a straight line. | In plane for a gusset. |
| Operation | Join adds the walls to the part. New Body trims them to the supporting solids and keeps the result separate. | Use New Body for a removable divider. |
| Thickness | How thick the rib is. It starts at 2 in the design's unit. | 0.25 in for a gusset on a 0.25 in bracket. |
| Depth | How far the rib fills from the line. Empty means to the next face of the part. | Leave it empty for a gusset. |
| Start and End | Choose where the chain stops without changing the sketch. Automatic follows Extend ends. Sketch end keeps the original endpoint. | Set both to Distance to shorten a divider. |
| Start offset and End offset | Distance trims inward along the path. A negative value extends the wall along its end tangent. The trims must leave part of the path. | With a 40 mm path, enter 3 mm and 5 mm to leave a 32 mm wall. |
| Start gap and End gap | To support runs along the tangent to the nearest solid. Leave the gap blank for contact or enter a nonnegative clearance. | Enter 1 mm to stop just short of the support. |
| Root fillet | Radius along the sides where a wall meets the part. Free ends, top edges and crossings stay sharp. Leave blank or enter 0 for sharp roots. Needs Operation on Join. | 0.04 in where a wall meets the floor. |
| Draft angle | Tilt both sides of each wall. A positive angle narrows the wall along the pull direction. Leave it empty for parallel walls. | With a 2° draft and a 10 mm wall growing down from the sketch, the base is about 0.7 mm thicker than the top. |
| Pull direction | Leave it empty to pull back toward the sketch. To set a direction parallel to the wall faces, enter X, Y, Z or a vector such as `[0, 0, -1]`. | Enter Z for a mold that opens upward. With Symmetric on, the same pull applies across the full wall. |
| Thickness at | Available with a Draft angle. **Sketch** keeps the thickness where the wall is drawn. **Supporting face** keeps it where the wall meets the part, so a taller wall gets thinner at its free end instead of thicker at its base. | A 10 mm tall wall with a 2° draft and 2 mm at its base is about 1.3 mm thick at its free end. |
| Flip | Fill toward the other side of the line. | Turn it on if the preview fills away from the corner. |
| Symmetric | Off: the rib fills to one side of the line (or, with Direction on Normal, one side of the sketch plane). On: it fills to both sides, each to the next face of the part or to Depth, so the line is the rib's middle. A side that meets no part gets no rib. Flip does nothing while it is on. | Turn it on for a web between two walls, with the line drawn midway between them. |
| Extend ends (In plane only) | Applies to Automatic ends. Off: the rib ends where the line ends. On: the line's open ends run on to the next face of the part, so the rib can reach the wall even when the line stops short of it. A thin wall can be skipped, so check the preview. It isn't shown when Direction is Normal. | Turn it on for a rib that meets a curved wall, where it's hard to end the line exactly on the face. |

#### Inclined walls

Choose **Axis or edge** and select an axis, a straight edge or a sketch line. The wall follows that reference through edits. Choose **Vector** to enter unitless X, Y and Z components instead. Check the preview and use **Flip** to reverse the direction. Thickness is measured perpendicular to the wall. A fixed Depth measures travel along the chosen direction.

Use one straight line. For example, draw a line along X at Z = 10 mm above a plate whose top is Z = 0. Enter X = 0, Y = 3 and Z = −4 and leave Depth empty. The wall starts at the drawn line and its centre reaches the plate 7.5 mm farther along Y. If any part of the wall misses the plate, adjust the direction or move the line.

#### Try it: put a gusset in an L-bracket

1. Make an L-bracket: on the XZ plane, sketch an L with 3 in legs and a 0.25 in thickness, then extrude it 2 in symmetric so the XZ plane runs through its middle.
2. Start a sketch on the XZ plane. Draw a line across the inside corner, from 2 in up the vertical leg to 2 in out along the horizontal leg. Finish the sketch.
3. Click Rib. Click Curves and pick the line. Leave Direction on In plane and set Thickness to 0.25 in.
4. Check the preview fills toward the corner; if not, turn on Flip. Click OK. A 0.25 in gusset fills the corner, centered on the bracket.

#### Adjust the preview

Drag the arrow across the wall to change Thickness. Drag the arrow toward the part to set Depth. Double-click the depth arrow to reverse a one-sided wall. Click either arrow and type an exact value in the box. Leave Depth empty for an automatic stop. In a Web the first line shows the controls for all the walls.

The handles are there with Direction on **In plane** and **Normal**. For **Axis or edge** and **Vector**, type the values in the window. The handles change the preview and the dialog together. Cancel discards the edits. Click OK to apply them as one feature.

#### Tips and common mistakes

- With Draft angle, the wall keeps its specified thickness in a plane perpendicular to the pull. With Thickness at on Sketch, that plane passes through the sketch origin for Normal, or through the midpoint between the line's ends for In plane.
- With Thickness at on Supporting face, that plane is the flat face the wall grows onto. The face must be perpendicular to the pull. On a step, use one rib for each height, because a drafted wall has its thickness at one height only. On a sloped or curved face, set Pull direction to match a flat part of the support or keep Sketch. With Symmetric on, the face on the thicker side counts.
- **Do** sketch an In plane rib on the plane where you want its middle. Half the thickness goes each way from that plane, so a rib sketched on an outside face hangs half off the part. With Normal, the rib grows out of the sketch plane instead, centered on the line: draw the line where the rib's middle goes, on a plane at the rib's edge.
- **Do** weigh Rib against a plain extrude. For one gusset on a machined part, a triangle sketched and extruded Symmetric works just as well. Rib pays off when the walls may change size (it fills to the new faces), when the faces it meets are curved or sloped, or when you need many ribs ({{#command solid.web}}).
- **Do** turn on Extend ends when the line can't end exactly on the wall, such as a curved wall. Sketch the line a little short and the rib can run on to the face. A thin wall can be skipped, so check the preview.
- **Do** keep a machined rib's thickness at least as big as the end mill that has to cut around it, and think about how the pocket beside it will be cut. A thin rib between deep pockets chatters.
- **Do** type the unit with the number when the print uses another unit. In a millimetre design, typing 0.25 in enters 6.35 mm.
- **Don't** close the sketch line into a loop. A rib needs an open line; use {{#command solid.extrude}} for a closed shape.

#### See also

{{#command solid.web}} makes a grid of ribs from several lines at once. {{#command solid.fillet}} rounds the rib's edges.
