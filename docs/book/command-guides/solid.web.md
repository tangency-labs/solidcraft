Add a grid of thin walls from several open sketch lines at once, each filled out to the faces of the part: the ribs of a waffle or isogrid pocket, dividers in a tray, or supports inside a housing. Each line becomes its own wall.

#### Before you start

- You need a body and a sketch of open lines, one for each wall. Lines can cross; each one makes its own wall.
- For walls standing in a pocket or tray, sketch the lines on the top face or a plane above the pocket and set Direction to Normal. The walls then grow down from the sketch to the floor, Thickness across each line.
- With Direction on In plane, each wall fills inside the sketch plane instead, as {{#command solid.rib}} does, with half the Thickness each side of the plane.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Curves | The open sketch lines, one wall per line. | Two crossing lines over a pocket. |
| Direction | In plane: each wall fills within the sketch plane, Thickness across the plane. Normal: each wall grows along the sketch's normal, Thickness across its line. | Normal for walls standing in a pocket. |
| Operation | Join adds the walls to the part. New Body trims them to the supporting solids and keeps the result separate. | Use New Body for a removable divider. |
| Thickness | How thick each wall is. It starts at 2 mm. | 0.080 in for the ribs of a lightened pocket. |
| Growth offset | Shift the start from the sketch in the first growth direction. A negative value moves it back. | Enter 2 mm to leave room for a lid. |
| Depth | How far the wall grows from its shifted start. Leave it empty to stop at the next face. | Use a fixed depth for a wall of known height. |
| Stop at | Pick a planar face or plane in place of Depth. The wall grows toward that plane, past any nearer face. | Pick the tray floor to pass a ledge above it. |
| Clearance | Stop short of the selected target by this distance along the growth direction. A negative value extends past it. | Enter 1 mm to leave a gap before the floor. |
| Depth 2 or Second stop | Grow the other way from the same start. Enter a distance or pick a flat face or plane, with its own Clearance 2. For one side, turn off Symmetric and leave both Depth 2 and Second stop empty. | Grow down to a floor and 3 mm up toward a cover. |
| Draft angle | Tilt both sides of each wall. A positive angle narrows the wall along the pull direction. Leave it empty for parallel walls. | With a 2° draft and a 10 mm wall growing down from the sketch, the base is about 0.7 mm thicker than the top. |
| Pull direction | Leave it empty to pull back toward the sketch. To set a direction parallel to the wall faces, enter X, Y, Z or a vector such as `[0, 0, -1]`. | Enter Z for a mold that opens upward. With Symmetric on, the same pull applies across the full wall. |
| Flip | Fill toward the other side of the sketch. | Turn it on if the preview grows away from the part. |
| Extend ends (In plane only) | Off: each wall ends where its line ends. On: each line's open ends run on to the next face of the part, so a wall can reach the side even when its line stops short of it. A thin side can be skipped, so check the preview. It isn't shown when Direction is Normal. | Turn it on for In plane walls that meet a curved side. |

#### Keep a divider below the lid

Draw the divider on a rim plane at a height of 20 mm. Set Direction to Normal, pick the floor at 3 mm under Stop at and enter 2 mm for Growth offset. The divider starts at 18 mm and reaches the floor, giving a height of 15 mm. Raise the floor to 4 mm and the divider becomes 14 mm high. A Clearance of 1 mm above the original floor also gives a height of 14 mm.

A selected face sets the direction, so Flip is hidden. Turn off Symmetric for independent stops. The wall follows the selected face's plane as the part changes. If that face or plane disappears, edit the feature and pick its replacement.

#### Try it: divide a tray into four

1. Make a 4 in × 3 in × 1 in box and use {{#command solid.shell}} on its top face with a 0.1 in wall, so it's an open tray.
2. Start a sketch on the tray's top rim plane. Draw one line across the middle lengthwise and one across the middle widthwise, each ending at the inside walls. Finish the sketch.
3. Click Web. Click Curves and pick both lines. Set Direction to Normal and Thickness to 0.1 in. Leave Depth empty.
4. Check the preview runs down into the tray; if not, turn on Flip. Click OK. The tray now has four pockets.

#### Tips and common mistakes

- With Draft angle, the wall keeps its specified thickness in a plane perpendicular to the pull. That plane passes through the sketch origin for Normal, or through the midpoint between the line's ends for In plane.
- **Do** make the walls between machined pockets at least as thick as you can hold without chatter, and check the end mill can reach the corners between them. The corner radius left is the cutter's radius.
- **Do** use one Web for the whole grid. It's one feature to change when the rib layout changes.
- **Do** type the unit with the number when the print uses another unit. In a millimetre design, typing 0.1 in enters 2.54 mm.
- **Don't** close the lines into loops. Web needs open lines; for a pocket outline use {{#command solid.extrude}} with Cut.

#### See also

{{#command solid.rib}} makes a single wall the same way. {{#command solid.shell}} hollows the part first.
