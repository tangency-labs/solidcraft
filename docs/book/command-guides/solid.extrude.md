Turn a flat sketch region into a solid, or add or remove material from an existing
body. For example, a rectangle extruded 20 mm becomes a rectangular block.

#### Before you start

- For a solid extrusion, finish a sketch with at least one closed region. Select
  the region you want, rather than an individual edge or point.
- You can also select a planar face of an existing body instead of a sketch.
- To add or remove material, an existing body must meet the extrusion. Choose
  **New Body** when you want an independent piece.
- **Thin Extrude** uses sketch curves instead of filled regions; open chains are
  allowed. This is useful for a wall or a ring.

#### Options

| Choice | What it does | When to use it |
| --- | --- | --- |
| Profiles | Chooses the filled sketch regions to extrude. A loop inside another loop makes a hole. | Select just the regions you need when a sketch contains several. |
| Distance | Sets how far the shape extends. Values can include units, such as **20 mm**, or a named design parameter. | Make a part to a known size. |
| Reverse Direction | Sends the extrusion to the other side of the sketch. | The preview points away from the intended body. |
| Symmetric | Splits the entered total distance equally across the sketch plane. **10 mm** extends **5 mm on each side**. | Keep the sketch at the middle of a part. |
| Two Sides | Sets a separate end on each side. The second side takes a distance, Through All or To Object; its To Object takes a vertex, a point or a face parallel to the sketch, not yet a curved or slanted face. | The sketch is between two unequal extensions. |
| Through All | Reaches through the target body. | Cut a hole that must stay open when the body becomes thicker. |
| To Object | Stops at a selected target face, vertex or point. An offset can stop before or beyond that target. | Let the end follow another part of the design. |
| Start | Starts at the sketch, at an offset from it, or from a selected object. | Leave a gap before the extrusion begins. |
| Taper Angle | Slopes the side walls. | Make drafted sides; reduce the angle if the profile's narrow details cannot support it. |
| Operation | **New Body** makes a separate piece; **Join** adds material; **Cut** removes it; **Intersect** keeps only the overlap. | Choose the intended result explicitly when the automatic preview is not what you want. |
| Target bodies | Chooses which existing bodies take part in a join, cut or intersection. | Several bodies lie in the extrusion's path. |
| Thin Extrude | Builds walls along curves; thickness and side control where the material lies. Two-sided walls can have different thicknesses. | Make ribs, walls or rings without drawing both wall boundaries. |

#### Handles in the view

Most sizes can be pulled in the view as well as typed:

- The arrows at the ends set the distances; the ring beside an arrow sets that side's taper.
  With **Two Sides** each side has its ring, and with **Symmetric** one ring tilts both ends.
  **Two Sides** has no ring when the second side goes through all or to an object: a taper
  cannot be built with it.
- With **Start** set to an offset, or to an object, the arrow in the second colour runs from
  the sketch or the object to where the shape begins. It passes through zero to the other side.
- With **Thin Extrude** an arrow across the wall sets its thickness, one each way when the
  wall lies on both sides. An arrow that points inside stops before the inside is full.

The box in the view then shows the value you pulled last. A field that holds a design
parameter's name changes the parameter; one that holds a formula has no handle. The taper of
**One Side** is different: its ring is always there, and pulling it puts a number in place of a
parameter's name or a formula. Press Esc while you pull the start, a wall, or a taper of
**Two Sides** or **Symmetric** to put its value back.

#### Try it: a 20 mm block

1. Create a sketch on the XY plane and draw a closed rectangle.
2. Finish the sketch and choose **Extrude**.
3. Select the rectangular region, set **Distance** to **20 mm**, and choose
   **New Body**.
4. Check the preview's direction and confirm. You should have one solid block.
5. Edit the extrusion in the timeline to change its distance later.

#### Several extrusions from one sketch

One sketch can drive several features, each with its own distance:

1. Right-click the sketch in the browser and choose **Extrude**. The window
   opens with the sketch's regions picked and the sketch shown, even when an earlier feature
   uses it and has hidden it.
2. Click the regions you don't want this time to unpick them, set the distance, and choose
   **Apply**. The extrusion is made, and the window stays open with the sketch still shown.
3. Pick the next region, set its distance, and **Apply** again. Choose **OK** for the last one,
   or press Esc when you're done: what you applied stays.

Each Apply is its own step in the timeline and in Undo. When the window closes, the sketch
is hidden again unless you showed it yourself. **Revolve** on the same menu works the same way.

#### Tips and common mistakes

- **Do** check the operation before confirming. Automatic operation can join an
  addition or cut into an existing body; it is not a promise of a separate part.
- **Do** use Through All for a cut that should follow later thickness changes.
- **Don't** expect an open outline to make a filled solid. Close it, or choose
  Thin Extrude for a wall.
- **Don't** assume a symmetric distance is the distance on each side. New
  symmetric extrusions use the total distance; older saved designs can retain
  their earlier convention.
- A taper drafts both sides of a two-sided or symmetric extrude from the start
  plane; Taper Angle 2 gives the second of two sides its own. A thin wall on two
  sides or a Symmetric Offset is not tapered yet. A very steep taper can also be
  refused rather than creating an invalid result.

#### Examples and community resources

![Bracket made with an extrusion and a second extrusion that cuts the holes](../generated/bracket.png)

The bracket starts with a closed L-shaped profile; another extrusion removes
the two holes. Its dimensions are controlled by design parameters.

| Resource | What to explore | Author and licence |
| --- | --- | --- |
| [Editable bracket recipe](https://github.com/tangency-labs/solidcraft/blob/main/examples/bracket.json) | A complete SolidCraft example using an extrusion, a fillet and a cut. | SolidCraft contributors; MIT OR Apache-2.0. |

[Contribute a tip, demo, model or screenshot](../dev/command-guides.md) to add a
reviewed resource beside this explanation.

#### See also

{{#command solid.revolve}} turns a profile around an axis.
{{#command solid.sweep}} carries a profile along a path.
{{#command sheet.flange}} creates sheet metal with a thickness rule.
