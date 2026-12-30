Add a grid of thin walls from several open sketch lines at once, each filled out to the faces of the part: the ribs of a waffle or isogrid pocket, dividers in a tray, or supports inside a housing. Each line becomes its own wall.

#### Before you start

- You need a body and a sketch of open lines, one for each wall. Lines can cross; each one makes its own wall.
- For walls standing in a pocket or tray, sketch the lines on the top face or a plane above the pocket and set Direction to Normal. The walls then grow down from the sketch to the floor, Thickness across each line.
- With Direction on In plane, each wall fills inside the sketch plane instead, as {{#command solid.rib}} does, with half the Thickness each side of the plane.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Curves | The open sketch lines, one wall per line. | Two crossing lines over a pocket. |
| Direction | **In plane** fills in the sketch plane. **Normal** grows along its normal. **Axis or edge** and **Vector** set a common direction for straight lines. | Normal for walls standing in a pocket. |
| Operation | Join adds the walls to the part. New Body trims them to the supporting solids and keeps the result separate. | Use New Body for a removable divider. |
| Bodies (New Body only) | **One body** keeps all walls together as one body, even walls that don't touch. **One per group** makes a body for each wall, and one body of walls that cross or share a face. | Choose One per group for two dividers you want to take out one at a time. |
| Thickness | How thick each wall is. It starts at 2 mm. | 0.080 in for the ribs of a lightened pocket. |
| Depth | How far each wall fills from the sketch. Empty means to the next face of the part. | Leave it empty to run the walls down to the floor. |
| Start and End | Choose where each selected curve stops without changing the sketch. Automatic follows Extend ends. Sketch end keeps the original endpoint. | Set both to Distance to shorten a divider. |
| Start offset and End offset | Distance trims inward along the path. A negative value extends the wall along its end tangent. The trims must leave part of the path. | With a 40 mm path, enter 3 mm and 5 mm to leave a 32 mm wall. |
| Start gap and End gap | To support runs along the tangent to the nearest solid. Leave the gap blank for contact or enter a nonnegative clearance. | Enter 1 mm to stop just short of the support. |
| Root fillet | Radius along the sides where a wall meets the part. Free ends, top edges and crossings stay sharp. Leave blank or enter 0 for sharp roots. Needs Operation on Join. | 0.04 in where a wall meets the floor. |
| Draft angle | Tilt both sides of each wall. A positive angle narrows the wall along the pull direction. Leave it empty for parallel walls. | With a 2° draft and a 10 mm wall growing down from the sketch, the base is about 0.7 mm thicker than the top. |
| Pull direction | Leave it empty to pull back toward the sketch. To set a direction parallel to the wall faces, enter X, Y, Z or a vector such as `[0, 0, -1]`. | Enter Z for a mold that opens upward. With Symmetric on, the same pull applies across the full wall. |
| Flip | Fill toward the other side of the sketch. | Turn it on if the preview grows away from the part. |
| Extend ends (In plane only) | Applies to Automatic ends. Off: each wall ends where its line ends. On: each line's open ends run on to the next face of the part, so a wall can reach the side even when its line stops short of it. A thin side can be skipped, so check the preview. It isn't shown when Direction is Normal. | Turn it on for In plane walls that meet a curved side. |

#### Inclined walls

Choose **Axis or edge** and select an axis, a straight edge or a sketch line. The wall follows that reference through edits. Choose **Vector** to enter unitless X, Y and Z components instead. Check the preview and use **Flip** to reverse the direction. Thickness is measured perpendicular to the wall. A fixed Depth measures travel along the chosen direction.

Each straight line grows in the same direction. With **Depth** empty, each wall must reach a support across its full width. If a wall misses, Web identifies the line. Adjust the direction or remove that line from the selection.

With a fixed **Depth**, every wall travels the specified distance. A wall that misses the part can remain a separate piece of the same body. Check the preview for gaps and for walls that extend through the part.

#### Try it: divide a tray into four

1. Make a 4 in × 3 in × 1 in box and use {{#command solid.shell}} on its top face with a 0.1 in wall, so it's an open tray.
2. Start a sketch on the tray's top rim plane. Draw one line across the middle lengthwise and one across the middle widthwise, each ending at the inside walls. Finish the sketch.
3. Click Web. Click Curves and pick both lines. Set Direction to Normal and Thickness to 0.1 in. Leave Depth empty.
4. Check the preview runs down into the tray; if not, turn on Flip. Click OK. The tray now has four pockets.

#### Adjust the preview

Drag the arrow across the wall to change Thickness. Drag the arrow toward the part to set Depth. Double-click the depth arrow to reverse a one-sided wall. Click either arrow and type an exact value in the box. Leave Depth empty for an automatic stop. In a Web the first line shows the controls for all the walls.

The handles are there with Direction on **In plane** and **Normal**. For **Axis or edge** and **Vector**, type the values in the window. The handles change the preview and the dialog together. Cancel discards the edits. Click OK to apply them as one feature.

#### Separate dividers

With **Operation** on **New Body**, set **Bodies** to **One per group** to get a body for each divider.

- Walls that cross, or that share a face where they meet, are one body. Walls that only touch along an edge are not. The walls are compared as they are after they're trimmed to the part, so two lines that cross inside a post give separate walls.
- One line always gives one body, also when a post splits its wall into two pieces.
- Each body keeps the name of its first line's wall. Draw a line that connects two dividers and they become one body with the first one's name. Remove that line and the second divider gets its own name back.

#### Tips and common mistakes

- With Draft angle, the wall keeps its specified thickness in a plane perpendicular to the pull. That plane passes through the sketch origin for Normal, or through the midpoint between the line's ends for In plane.
- **Do** make the walls between machined pockets at least as thick as you can hold without chatter, and check the end mill can reach the corners between them. The corner radius left is the cutter's radius.
- **Do** use one Web for the whole grid. It's one feature to change when the rib layout changes.
- **Do** type the unit with the number when the print uses another unit. In a millimetre design, typing 0.1 in enters 2.54 mm.
- **Don't** close the lines into loops. Web needs open lines; for a pocket outline use {{#command solid.extrude}} with Cut.

#### See also

{{#command solid.rib}} makes a single wall the same way. {{#command solid.shell}} hollows the part first.
