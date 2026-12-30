Repeat a hole, a pocket or a whole body in a row or a grid: a row of tapped holes along a rail, or a grid of vent slots. You pick what to copy, the direction, and two of how many, the spacing and the extent (first copy to last), or how many and a list of spacings.

#### Before you start

- Make one of the thing you want to repeat first, such as one hole in the corner of the grid.
- Choose what to copy with Object Type. Bodies copies whole solid bodies. Features repeats a step from the History, such as a Hole or a cut Extrude, on the same body. Components places a whole component again, such as a part in an assembly. Faces repeats a pocket, hole or boss from its faces, when it is not a step of its own.
- Copies of a feature that made a new body are named after that body: a feature that made `mount` gives `mount (2)`, `mount (3)`, and so on.
- A sketch is neither. To repeat sketch curves, use the sketch's own Rectangular Pattern, or extrude the sketch first.
- You need a direction for each row: an origin axis, a sketch line or a straight edge of the part.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Type | Rectangular, Circular or Path. The same dialog makes all three patterns. With Object Type at Components there is a fourth: Follow Pattern puts the components in each copy of the hole they sit in. | Rectangular for rows and grids. |
| Object Type | Bodies copies whole bodies. Features repeats History steps. Components places whole components again. Faces copies what the picked faces close in, a pocket, hole or boss: pick all its faces (where they don't close, the rest is taken too and you are told). Each copy is cut from or joined to the same body, keeps the picked shape, and can't be patterned or mirrored again. Instances to skip and To Object do not apply to Faces. If the bodies you pick make up a whole component, the dialog says so and offers a Pattern Components button that switches to Components for you. | Features for holes in one plate. Components for parts in an assembly, such as a row of clamps on a fixture plate. |
| Objects or Features | What to repeat. With Features, pick the step in the History. | The Hole feature for the first hole. |
| Direction | The way the first row runs. | The X axis, or the long edge of the plate. |
| Distance Type | Which values set the first direction: Quantity and Spacing, Quantity and Extent, Spacing and Extent (the third is worked out), or Quantity and List. | Quantity and Extent to spread 5 holes over a known length. |
| Quantity | How many along the first direction, counting the original. Not shown with Spacing and Extent. | 5 holes in the row. |
| Spacing | Centre-to-centre distance between neighbours in the first direction. Not shown with Quantity and Extent or Quantity and List. | 1 in pitch. |
| Extent | Distance from the first copy to the last in the first direction. With Quantity and Extent the spacing is Extent ÷ (Quantity − 1). With Spacing and Extent you get as many copies as fit, with none past the end. With Center, the extent is the whole width: half of it on each side of the original. | 80 mm at 15 mm spacing: 6 copies, the last at 75 mm. |
| Spacing List | Quantity and List only: the distances from each copy to the next, separated by semicolons. They are used in turn, then from the start again. With Center, the list runs out from the original on both sides. | `10 mm; 20 mm; 30 mm` with Quantity 5: copies at 10, 30, 60 and 70 mm. |
| To Object | A straight edge perpendicular to the direction, a planar face, or a plane sets the last copy's position. Enter the quantity of instances for that direction. | Follow the far edge of a plate as its length changes. |
| Offset from | In To Object, the distance from the reference back toward the original along the direction. | 10 mm from the far edge. |
| Copy at the end | Spacing and Extent only: one more copy exactly at the end of the extent when the spacing doesn't divide it, so only the last gap is shorter. | 80 mm at 15 mm spacing: 7 copies, the last at 80 mm. |
| Direction 2 | The way the second row runs. Leave it empty for a single row. | The Y axis for a grid. |
| Distance Type 2, Quantity 2, Spacing 2, Extent 2, Spacing List 2, Copy at the end 2 | The same for the second direction, chosen on their own. Quantity 2 at 1 means a single row. | 3 rows, 0.75 in apart. |
| Alignment and Alignment 2 (Features only) | Flip direction runs the copies the other way. Center puts copies on both sides of the original: an odd Quantity splits evenly, an even Quantity puts one extra copy on one side, and Flip moves the extra copy to the other side. Quantity 4 with Center gives copies at 0, +1, −1 and +2 spacings. | Flip when the row runs off the end of the part. |
| Instances to skip | Pick copies by marker. Each hole in a copied multi-hole feature has its own marker. | Skip one hole while keeping the others at that placement. |

#### Skipping copies

Turn on **Instances to skip** to show the copies' markers. Instance 1 is the original and always stays; instance 2 is the first copy. Each opening in a copied feature has its own marker, so you can leave out one hole without removing the other holes at that placement. Openings at the same placement share its instance number.

Green markers stay and red markers are skipped. Click a marker, or drag a box or lasso around several, to change the selection. Use **Restore** beside a skipped item to bring it back, or **Clear skipped instances** to restore all. Editing the pattern shows skipped copies again so they can be restored.

An exclusion follows its opening or body when the source list changes order. Reducing Quantity can temporarily remove a saved placement: the pattern warns, keeps the exclusion and applies it again when the placement returns. A newly drawn replacement for a deleted opening does not inherit the deleted opening's exclusion.

#### Screws in a pattern of holes

Put one screw in any of the holes, with its washer if it has one. Start Pattern with them selected, set Type to **Follow Pattern** and click the pattern that made the holes in the History, or the wall of one of its holes. Each copy of that hole gets a screw. A Hole feature that drills several holes has a copy of each: put a screw in every one of them and give each its own Follow Pattern. There is no count or spacing to enter: more or fewer holes, another spacing or direction and a hole left out all move, add or remove the screws with them, and the screws that stay keep their joints. A joint you put on a screw that goes away is named in a message.

The holes can be made by any of the three patterns, as long as it copies features. Along a path, each screw stands straight in its hole, also when the pattern turns its copies with the curve.

A pattern inside a linked part has no step in this History: click the wall of one of its holes. The screws follow the pattern as the last **Update Links** read it, wherever the linked part is placed. A link made by an earlier version has to be updated once first.

**Insert Part** does both steps at once: pick holes that all belong to one pattern and switch on **Follow the pattern of the holes**. One screw is placed and the others follow.

The screws go with their holes when the plate is moved, with a joint or without. A grounded screw without one can't, and the pattern of the screws says so. While the pattern of the holes is suppressed or once it is deleted, the copies are hidden and the pattern of the screws says why.

#### Try it: a 5 × 3 grid of holes

1. Make a 6 in × 4 in × 0.5 in plate. Sketch a rectangle from the origin: type 6 in, press Tab to jump to the other side, type 4 in. Then Extrude it 0.5 in.
2. Add one 0.25 in through hole with Hole, 1 in in from each of the two edges at the origin corner.
3. Click Rectangular Pattern. Set Object Type to Features and click the Hole step in the History.
4. Click Direction, then the X axis (or the long edge of the plate). Set Quantity to 5 and Spacing to 1 in.
5. Click Direction 2, then the Y axis. Set Quantity 2 to 3 and Spacing 2 to 1 in.
6. Click OK. The plate has 15 holes on a 1 in grid.

#### Tips and common mistakes

- **Do** click Pattern Components when the dialog offers it and you want the component placed again. That is much faster and uses far less memory than copying every body in it. Leave Object Type on Bodies when you want separate body copies instead.
- **Do** count the original in Quantity. Five holes in a row is Quantity 5, not 4.
- **Do** read Spacing as hole-to-hole pitch, the way the print dimensions it. When the print gives the total length of the row, choose a Distance Type with Extent instead. When the gaps change in a repeating rhythm, use Quantity and List.
- **Do** pattern the Hole feature rather than the body when the holes are all in one part. Change the hole size once and every copy follows.
- **Don't** forget to check Alignment if the copies land off the part. Flip direction or Center left on from an earlier pattern moves the whole grid.
- **Don't** leave Quantity 2 at 1 and expect a grid. With Quantity 2 at 1 you get a single row even if Direction 2 is picked.

#### See also

{{#command solid.pattern.circular}} repeats around an axis, such as a bolt circle. {{#command sketch.pattern.rectangular}} repeats curves inside a sketch. {{#command solid.hole}} makes the first hole to pattern.
