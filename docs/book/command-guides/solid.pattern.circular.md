Repeat a hole, a boss or a whole body around an axis: the bolt circle on a flange, or spokes on a hub. You pick what to copy, the axis, how many and over what angle.

#### Before you start

- Make one of the thing you want to repeat first, such as one hole on the bolt circle. On a round face there are no straight edges to locate a hole from, so sketch a point where the hole goes and use Hole with Placement set to Multiple.
- Choose what to copy with Object Type. Bodies copies whole solid bodies. Features repeats a step from the History, such as a Hole or a cut Extrude, on the same body. Components places a whole component again, such as a part in an assembly. Faces repeats a pocket, hole or boss from its faces, when it is not a step of its own.
- Copies of a feature that made a new body are named after that body: a feature that made `mount` gives `mount (2)`, `mount (3)`, and so on.
- A sketch is neither. To repeat sketch curves, use the sketch's own Circular Pattern, or extrude the sketch first.
- You need an axis to turn about: an origin axis, a sketch line, a straight or circular edge, or a cylinder face such as the bore of the part.

#### Options

| Choice in the dialog | Meaning | Example or reason to choose it |
| --- | --- | --- |
| Type | Rectangular, Circular or Path. The same dialog makes all three patterns. | Circular for a bolt circle. |
| Object Type | Bodies copies whole bodies. Features repeats History steps. Components places whole components again. Faces copies what the picked faces close in, a pocket, hole or boss: pick all its faces (where they don't close, the rest is taken too and you are told). Each copy is cut from or joined to the same body, keeps the picked shape, and can't be patterned or mirrored again. Instances to skip does not apply to Faces. If the bodies you pick make up a whole component, the dialog says so and offers a Pattern Components button that switches to Components for you. | Features for holes in one part. Bodies for separate parts, such as loose spokes. Components for parts in an assembly, such as a row of clamps on a fixture plate. |
| Objects or Features | What to repeat. With Features, pick the step in the History. | The Hole feature for one bolt hole. |
| Axis | The line the copies turn about. Clicking a round edge or a cylinder face uses its centre line. | The Z axis, or the face of the centre bore. |
| Quantity | How many in total, counting the original. | 6 for a 6-hole bolt circle. |
| Total angle | The angle the pattern covers. At 360 deg the copies are spaced evenly all the way round. Under 360 deg, the first and last copies sit at the two ends of the angle. Type it, or drag the grip at the end of the arc in the model. | 360 deg for a full bolt circle. 90 deg with Quantity 4 puts holes at 0, 30, 60 and 90 deg. |
| Alignment (Features only) | Flip direction turns the pattern the other way. Center puts copies on both sides of the original: an odd Quantity splits evenly, an even Quantity puts one extra copy on one side, and Flip moves the extra copy to the other side. Quantity 4 over 90 deg with Center gives −30, 0, 30 and 60 deg. | Flip a partial pattern that went the wrong way around. |
| Instances to skip | Pick individual copies by marker. Green copies stay and red copies are left out. | Skip one hole at an angle even when the source feature cuts several holes there. |

#### Skipping copies

Turn on **Instances to skip** to show the copies' markers. Instance 1 is the original and always stays; instance 2 is the first copy. Each opening in a copied feature has its own marker, so you can leave out one hole without removing the other holes at that placement. Openings at the same placement share its instance number.

Green markers stay and red markers are skipped. Click a marker, or drag a box or lasso around several, to change the selection. Use **Restore** beside a skipped item to bring it back, or **Clear skipped instances** to restore all. Editing the pattern shows skipped copies again so they can be restored.

An exclusion follows its opening or body when the source list changes order. Reducing Quantity can temporarily remove a saved placement: the pattern warns, keeps the exclusion and applies it again when the placement returns. A newly drawn replacement for a deleted opening does not inherit the deleted opening's exclusion.

#### Try it: a 6-hole bolt circle

1. Make a flange: sketch a 4 in circle on the XY plane at the origin and Extrude it 0.5 in.
2. Sketch a point on the top face, 1.5 in from the centre on the X axis (a 3 in bolt circle). Click Hole, set Placement to Multiple and pick the point. Set Diameter to 0.281 in and Extents to All, then click OK. The Hole must be finished so it shows in the History.
3. Click Circular Pattern. Set Object Type to Features and click the Hole step in the History.
4. Click Axis, then click the Z axis.
5. Set Quantity to 6 and Total angle to 360 deg. Click OK. There are 6 holes, 60° apart.
6. To make it 8 holes, edit the pattern and change Quantity to 8.

#### Tips and common mistakes

- **Do** click Pattern Components when the dialog offers it and you want the component placed again. That is much faster and uses far less memory than copying every body in it. Leave Object Type on Bodies when you want separate body copies instead.
- **Do** pattern the Hole feature rather than the body when the holes are all in one part. Change the hole size once and every copy follows.
- **Do** count the original in Quantity. A 6-hole bolt circle is Quantity 6, not 5.
- **Don't** use 360 deg for a partial pattern you want to end on a copy. Under 360 deg the angle is from the first copy to the last; at 360 deg the last would land on the first, so the copies are spaced evenly instead.
- **Don't** pick the edge of the hole you are patterning as the Axis. That turns the hole about its own centre, so every copy lands on the original. Pick the Z axis or the centre bore.
- **Don't** pick the sketch you drew the hole from. Pick the Hole step, or extrude the sketch first.

#### See also

{{#command solid.pattern.rectangular}} repeats in rows and columns. {{#command sketch.pattern.circular}} repeats curves inside a sketch. {{#command solid.hole}} makes the first hole to pattern.
