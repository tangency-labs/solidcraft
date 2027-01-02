# Solid features

For prerequisites, a readable options table and a first example, open the
[practical Extrude guide](../reference/commands.md#command-solid.extrude).

Features live on the **timeline** and rebuild incrementally from the first one that changed.
Each one can be edited (double-click), suppressed, renamed, reordered (if nothing it depends on
moves after it), rolled back to, and deleted. Deleting asks first when other features depend on
it. In the view, double-click a body's face to edit the feature that made it, or a construction
plane, axis or point to edit it.

## Step by step

The sketch from [Sketching step by step](sketching.md#step-by-step) becomes an open box: extruded,
hollowed, its rim rounded, holes added round the tube, then made taller from the timeline. In each dialog, Enter is the same
as OK.

**1. Extrude.** Click **Extrude**, then the sketch's profile: a preview appears with an arrow.
Drag the arrow, or type the distance (12) and press Enter.
Tick **Follow Sketch** to take everything drawn in the sketch, also what you draw later; without it
the feature keeps the profiles you picked. Revolve has it too.

<video src="../media/features/extrude.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Extruding the sketch's profile: clicking it, dragging the arrow, then typing 12 and pressing Enter"></video>

**2. Shell.** Click **Shell**, then the face to leave open (the top). Keep the 2 mm wall and press
Enter.

<video src="../media/features/shell.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Shelling the block with its top face removed and a 2 mm wall, then turning the view to look inside"></video>

**3. Fillet.** Click **Fillet**, then the four outer top edges, type the radius (1.5) and press
Enter. Rounding after the shell keeps it simple: Shell doesn't have to follow the rounds.

<video src="../media/features/fillet.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Rounding the four outer top edges of the box with a 1.5 mm fillet"></video>

**4. Hole.** Click **Hole**, then the box's floor beside the tube: the hole goes where you
click. Set **Diameter** to 4 and click **OK**. Its distance from two edges can be set too (below).

<video src="../media/features/hole.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Placing a 4 mm hole on the floor of the box beside the tube"></video>

**5. Pattern.** Open the **Arrange** panel and choose **Circular Pattern**. Set **Object Type** to
Features and click **Hole1** on the timeline; for **Axis**, click the tube's rim. Type 4 for the
quantity and press Enter: four holes, evenly round the tube.

<video src="../media/features/pattern.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Patterning the hole four times around the tube with Circular Pattern"></video>

**6. Change it.** Double-click **Extrude1** on the timeline: the model rolls back to it and its
dialog opens. Type 20 and press Enter. Everything after it (shell, fillet, hole and pattern)
rebuilds on the taller block. The Extrude window's **Name** row (the first one) shows what the
feature is called, the name it will get while you make it: type another to name it yourself, or
change it when editing (the rename is a step of its own to undo; a name another feature has is
refused). Left blank it keeps the default name. The Fillet, Chamfer, Shell, Offset Face and
Mirror windows have a **Name** row while you make the feature too: leave it empty for the
default. Editing, every feature window has one, and Right-click › Rename (F2) on the timeline
does the same.

<video src="../media/features/edit.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Double-clicking Extrude1 on the timeline, changing its distance to 20: the shell, fillet, hole and pattern rebuild"></video>

## The features

| Panel | Features |
|---|---|
| Create | extrude (one side, two sides, symmetric, taper, start offset, to a distance or through all; new body, join, cut, intersect; thin walls along curves), revolve, sweep, loft, box, cylinder, sphere, torus, coil, pipe, rib, web, emboss, hole (simple, counterbore, countersink, tapped; on faces, at distances from edges, or at sketch points; with a print allowance), thread, shaft spline, rectangular/circular/path patterns, mirror |
| Modify | press pull, fillet, chamfer, shell, draft, parting draft, scale, combine, split body, offset face, replace face, move/copy, align, remove |
| Construct | offset plane (at a distance or through a point), plane at angle, plane along path |
| Inspect | measure, section analysis, interference, check body, compare bodies, curvature comb and map, zebra, draft, minimum radius, isocurves, centre of mass, surface types, weld check |

**Move/Copy** (M) can move several parts in succession. Select a body or component, position it
and click **Apply**. The window stays open with the selection cleared, ready for the next part.
To move the same part again, select it again. **Done** applies the last move and closes the
window. **Cancel** discards the current preview and keeps moves and copies already applied. In the
History, a step made with **Create Copy** is named Copy/Move1, one without it Move1.

### Move/Copy, Align or a joint?

All three can place a part. They differ in what they remember.

| I want to | Use |
|---|---|
| move a part by a distance or an angle, or to a typed position | **Move/Copy** |
| place a part once against a face, an axis or a point | **Align** |
| keep two parts connected so that they still move together | a **joint** (see [Components and joints](assemblies.md)) |

Move/Copy places the part once and keeps nothing: if the other part moves later, this one stays
where it was put. Align can keep a plane or frame it was set on and follows that reference when
the design is rebuilt, but it does not keep two parts connected. A joint is kept in the design and is solved again whenever the parts
change. For a joint, both parts must be components.

Example: a 60 × 40 × 10 mm plate with its lower corner at (0, 0, 0), its length along X, width
along Y and thickness along Z (Z 0 to 10 mm), with a ⌀8 mm through hole at (45, 20), and a ⌀8 × 6 mm
peg with its base at (100, 20, 0).

- **Move/Copy** by X -55 mm puts the peg in the hole, from Z 0 to 6 mm.
- **Align** from the peg's top rim to the hole's top rim centres the peg without measuring. It
  then stands on the plate, from Z 10 to 16 mm. With **Flip** it sits in the hole, flush with the
  top face, from Z 4 to 10 mm.
- A **rigid joint** between the peg and the hole keeps the peg in the hole when the plate moves.

Components can also be placed from the Assemble Mode tab: see **Align on the Assemble Mode tab** in
[Components and joints](assemblies.md).

**Identification Color** lets you mark machining steps. Right-click the stock body in the
Browser and choose **Identification Color** to make it grey. On the timeline or in the Browser,
right-click the feature that cut the pocket and give it a red colour. Setting a colour turns on
**Component Colors** (Solid › Inspect). After later edits, only faces that the model still
traces back to the pocket cut keep its red colour.

You can also colour a component or the design root. A feature's colour takes priority over
the body's, and a body's over its component's. For a single colour across a body or component,
select **Show one color** after choosing the colour. Clear the checkbox to see individual colours again.

The design saves these colours. Turn off **Component Colors** to see the usual appearances.
Identification colours leave physical materials, renders and exports unchanged.

**Extract to File** saves the marks on the bodies, features and subcomponents that move
to the new file. The assembly's root colour stays in the assembly. After extraction or
**Insert Design**, open the linked part itself to see its saved marks. In the assembly,
you can give the linked component or its bodies their own identification colours.

Scripts use `appearance.identification_color` with either a `body` name, a `feature` id or a `component`
id (0 for the design root). Set `color` to `[255, 0, 0]` or `"#ff0000"` for red, or omit it
to clear the colour. For a body or component, add `"uniform": true` to show one colour.

**Surface Types** (Solid › Inspect) colours every face by the surface the kernel stores it on, in
the same colours as Component Colors: a plane keeps the body grey, and a cylinder, cone, sphere,
torus, B-spline, NURBS surface, revolved profile, blend or sweep each has a colour of its own. Use
it to see where a face became a spline instead of staying a plane, cylinder or other analytic
surface. Your appearances, materials and component colours are not shown while it is on, and
nothing in the design changes. A legend names the kinds the model has. Resting the pointer on a
face shows what the kernel holds for it: its kind and surface data, its loops, edges and vertices,
the curves its edges lie on, its area, tolerance and parameter domain, and the feature that made
it with how long that feature took to build (the kernel keeps no time per face). Each view keeps
its own setting, as with Component Colors. Scripts and agents use `inspect.surface_types` to turn
it on or off and `inspect.face_kernel_info` for the same data.

**Weld Check** (Solid › Inspect) colours the weld beads by how each weld stands in the model: green
with nothing off, yellow with a notice, red (hatched) where it passes the last limit its standard
gives, is not built, when its last good bead is what you see, or closes a space without a hole in a
galvanised part (below). The process textures and the beads'
own colours are not shown while it is on, and nothing in the design changes. It checks the model
against the limits the weld tool already reads; it says nothing about the weld that is made. Welds
made into bodies keep their look and are not checked. Under the legend are the findings, the worst
first: the weld, what was said of it, and the value beside the limit it is past. The button on a row
selects its weld and frames it. Information that is the same on several welds is one row. A missing WPS is listed only once you have entered a weld procedure, in the design or in your own library. A fillet laid in lengths has a notice where the gaps between them are wider,
or a length shorter, than EN 1993-1-8 or AWS D1.1 gives, with the load each limit is for. A weld at a lower ISO 5817 quality level than the design's execution
class asks for (EN 1090-2, 7.6) has a notice, and what its record leaves empty (quality level,
process, WPS) is listed as information; neither changes the weld. Where the **Finish** of welded parts
says hot dip galvanised, **Check vent and drain holes** under the legend reads the hollow spaces the
welds close, by ISO 14713-2, Annex A. A closed space with no hole, and two faces welded shut on each
other all round, are red; holes that are too small or in the wrong place are yellow. (EN 1090-2, 10.6,
excepts an overlap so small that the risk is not significant, but gives no size.) It is a warning
only. On a large weldment it takes a while and can be stopped; what was read stays until a part or a
bead changes. Scripts and agents use `inspect.weld_check`, which returns the same
rows with the source of each limit.

**Quick measurement** shows the size of your selection in the bottom right corner of the view,
above History. It is off by default. To turn it on, open Measure (**I**) and tick
**Show Quick Measurement** at the top of the panel. You can also use
**Display › Show › Quick measurement** on the navigation bar, press **S** and search for
**Quick Measurement**, or use **Preferences › Graphics › In the view › Quick measurement**. All four controls change the same setting.

Select an edge for its length, a circle for its diameter and radius, a face for its area and
perimeter, or a point for its position. Select a whole body, in the Browser or in the view, for its
volume. Select two items for their distance or angle; either can be a whole body. Select three or
more holes for their spacing and the length of their row, or the diameter of their bolt circle. Click
the readout to copy all its rows, each with its name. For a distance between two points or centres,
the click copies the X, Y and Z offsets too, and shows or hides them. While Measure is open the click
copies just the rows on show, without the offsets: the panel has those, each with its own Copy.

The Measure tool (**I**) does more, in three modes:

- **One or two** measures one item, or the distance and angle between two. A third pick starts over.
  Shift-click adds more edges or sketch curves instead: **Total length** updates as you add or remove
  lines, arcs and splines, up to 64 of them. You can also select them before you press **I**.
  Where one of two is round, choose between the distance to its centre, the least (**Min**) and the
  greatest (**Max**): the view draws the one chosen. Between two points, or two centres, ΔX, ΔY and ΔZ say how
  far apart they are along each axis. For two faces of a placed part, **Part axes (1 to 2)** adds those
  offsets, and the signed ones along the part's own axes.
  With one circle alone, click its **Diameter** or **Radius** row to show that value on the circle in
  the view, and click the row again to hide it.
- **Hole spacing** measures three or more round edges or holes together: the spacing from
  each centre to the next in order along the row, the span, whether the spacing is even (and the one
  that differs when a hole is left out), and for a bolt circle its diameter and the angle between holes.
- **Loop area** gives the area and perimeter inside the edges round an opening. Pick every edge of the
  loop; they must belong to one body and lie in one plane.

Under **Options**, folded at first, are the settings for units and picking:

- **Dual units** adds inches to lengths, positions and areas, or millimetres in a design in inches or
  feet. Angles and directions stay as they are.
- **Snap points** chooses which points of the edge or face under the pointer Measure offers while you
  pick: **All**, **Centers**, **Midpoints**, or **Ends and corners**. You can still click an edge, a face
  or a corner itself. It starts at **All** each time you open Measure.
- **Pick through bodies with Shift** lets you pick one of those points behind another body. Hold
  **Shift** to keep the points on show while the pointer crosses other parts. With this setting off, a
  body in front still blocks them.

Press **Keep** next to a result in Measure to keep it with the design. **Kept** below the results
lists what the design keeps and measures it again after every change, so you need not pick the same
faces twice. Click a row to see what it measures, rename it or pick something else. A value that
can't be measured any more says why and shows no number.

Measure and Quick measurement show their values rounded to **Length decimals** and **Angle decimals**
in Preferences, such as `1.41 mm`. Rest the pointer on a value to see it in full: `1.4142135624 mm`.
The copy button beside each value in Measure copies the same text.

With Quick measurement on, Shift-click two or more edges or sketch curves to see their total
length and count, including arc lengths. The curves need not be connected. Two edges also
show their distance or angle when available. Two whole circles show the distance between their centres
and the least distance instead of a total, and three or more in a row or on a circle show their
spacing. Edges that close a flat loop show the area inside and the perimeter. Selecting three or more
faces or sketch regions shows their total area.

Quick measurement is a short form of Measure: whatever it shows, Measure shows too for the same
selection, by the same name. Only a position differs: it is one row in Quick measurement, and one each
for X, Y and Z in Measure. A whole body is for Quick measurement alone, as Measure doesn't pick bodies.
Select first and then press **I** to see the rest: the greatest distance, the size of each item, each gap
between holes and a face's outer and inner perimeter. While Measure is open, the readout shows what you
picked there.

**Scale bar** (off by default; turn it on in the View menu at the right end of the navigation bar): the view's
bottom left corner shows a bar and the length it stands for, such as `20 mm`. The length is a round
number (1, 2 or 5 times a power of ten) in the design's units, and it changes as you zoom. In an
orthographic view the scale is the same everywhere. In a perspective view, nearer things look
larger, so the bar gives the scale at the centre of the view, and its label says so. The control
channel and assistants turn it on with the `view.scale_bar` command, `{"enabled": true}`.

Extrude, Revolve, Sweep, Loft, Coil and the Box, Cylinder, Sphere and Torus choose their
operation from what their material does, until you pick one: **Join** when it makes one body with
a body it touches (a block against a wall, a ring round a hole, a boss meeting only part of a
face), **New Body** when it would be a separate piece, and **Cut** when it goes into a body
(Extrude) or lies inside one (Revolve and the Box, Cylinder, Sphere and Torus). The window finds
out by running the Join on a copy of the design in the background, so its choice is what OK
makes; it changes only when that check is in, and OK waits for it. An operation you pick stays,
and a feature you edit keeps its own. Pipe, Thicken and Boundary Fill start as a New Body.
**Choose the operation automatically** (Preferences › Design, on by default) turns this choice
off: each window then keeps the operation it opens with, Extrude its own Join or Cut, as before.

A Cut that stays inside a body leaves a closed cavity, which opens on no face. The window says so
while you make or edit the cut, and names the bodies. That is right for something sealed in, such as
a magnet; otherwise extend the cut until it goes through a face. A Combine that cuts, and a Pattern
or Mirror of cuts, say it too. The feature keeps a warning in the timeline. The window finds it out
from its preview and in the background, and OK does not wait for it: with the preview off, or right
after a value changed, no note does not mean that the cut is open. SolidCraft in a web
browser checks no Extrude, Revolve or other cut with a tool of its own before OK, so there only the
warning in the timeline says it.

Extrude, Revolve, Sweep, Loft, Pipe, Thicken, Boundary Fill, Coil and the solid primitives (Box, Cylinder, Sphere, Torus and Cone) also offer **New Component**, which they never choose by themselves. It makes a New Body in a
new component under the active one, and the active component stays as it was. Every body the
feature makes goes into that one component. The **Component** box under Operation names it; left empty, it gets the
default name (`Component1`, `Component2` and so on). When you edit the feature you can change
between New Body and New Component. SolidCraft refuses the change when it would move a body or give
a later feature another result, and names that feature: a later cut that names no bodies, for
example, reaches the bodies of the active component, or every body when that component has none, so
moving a body into a new component can change what it cuts. It also refuses to take the feature out of a component
that has been moved or turned, by a step in the history or now, or has a joint. A feature made with New Component shows
it when you edit it. Choosing another operation takes it back to the parent component, and removes
the component if nothing else uses it.

Finish Form offers New Component too, in the Form panel's Operation list. Form Surface does not,
because it replaces a face of its source body, and neither does a Form with Unweld or Weld objects
still to finish.

**Target Bodies** shows the bodies a Join, Cut or Intersect will use, in Extrude, Revolve, Sweep,
Loft, Coil, Pipe, Thicken and the Box, Cylinder, Sphere, Torus and Cone, and OK stores exactly
those. In Extrude, Revolve, Sweep and Loft a Join starts with the body the profile is sketched
on (or whose face it uses) as soon as you pick it. A Cut or Intersect starts at All, so a cut
sketched on one body's face still goes through every body it meets. A profile on no body, and
the other features, leave it empty. Until you pick or remove a body there, the box follows your
other choices; after that it keeps yours. Left empty, the box says **All**: a Join joins every
body the feature touches or intersects, a Cut cuts every body it intersects, and an Intersect
intersects every body, removing any the feature misses, each time the model rebuilds, even hidden
bodies. Clearing the box (its **×**) chooses that. Editing a feature shows the bodies it stored,
or All when it stored none. Emboss has no Target Bodies: with some bodies hidden, it names the
shown ones as its targets, so a hidden body is never embossed, and showing it again later changes
nothing.

A Join you pick whose material touches none of its target bodies still joins it, to the first
one as a separate piece, and the feature's warning says so: "`Body1` is now in 2 separate
pieces". Combine Join also reports when disconnected pieces remain in one body. It keeps their
shared body name and does not split the pieces into separate Browser entries. Undo the Combine to
keep the original bodies separate. Changing the default does not alter operations already saved
in a design.

**Letters joined with Combine.** A text extruded with New Body makes one body per letter, and a
Combine keeps the names of the letters you picked. When the text gets longer, the new letters stay
separate bodies, and the Combine's warning names them. Extrude the text with the operation Join
instead, and it joins whatever letters the text has.

**A clearance round a Combine cut.** Parts that fit into each other, such as a pin in a hole
or a slider in a slot, need a small gap. With the operation Cut, Combine's **Offset** grows each
tool by that much before it cuts; the tool bodies themselves do not change. A negative offset
shrinks the tools instead, for a press fit. **Faces** chooses All (every face of every tool moves)
or Selected (only the faces picked under **Faces to Offset** move; a tool with none of them cuts
as it is). **Round Edges** rounds each edge between two moved faces; **Round Radius** sets the
radius, by default the offset itself, so the gap is the same all round.

```json
{"command": "solid.combine", "params": {"target": "Block", "tools": ["Pin"], "operation": "cut", "keep_tools": true, "offset": "gap", "offset_edges": "round"}}
```

**A new sketch from inside Extrude.** The Extrude dialog's **New Sketch** button (or a click on
an origin or construction plane while **Profiles** is still empty) opens a sketch while the
dialog waits: pick its plane or planar face and draw. **Finish Sketch** (or Extrude's own button
or shortcut) comes back to the dialog with the dialog's other settings as they were. A sketch
with one profile has it picked; with more, none is picked and you pick the ones to extrude.
**Cancel Sketch** comes back without it. **OK** makes the
sketch and the extrude one undo step; **Cancel** leaves the design and the undo history as they
were. The sketch is an ordinary timeline entry of its own, and `solid.extrude` is unchanged for
scripts.

**Extrude to a picked target** (Preferences › Tools, on by default) lets a pick choose the
extent. With it on and a profile selected in the solid Extrude dialog, picking a face away from
its plane, a curved face, an off-plane vertex or a plane parallel or at a slant to it
automatically switches **Distance** to **To Object**. Coplanar faces still join the profile
selection; a plane the extrusion runs along is not a target. Clicking into the **Profiles** box first makes the next picks profiles
again, even off the plane. The extent can still be chosen manually. For a new extrusion without
start or end offsets or a From Object input, the target also sets the stored distance and
one-sided direction, so returning to **Distance** keeps that reach. Thin Extrude keeps its
existing picks. With the setting off, picks only add profiles.

**To Object** and **From Object** also take a point that isn't on the model: hover a sketch line
or an edge and click one of the points that light up, its ends or its middle (a hole's centre
too), the way Move's points are picked. So an extrude can end where two sketch lines meet.

A Join **To Object** joins the body it runs to only when that body is one of its **Target
Bodies**. Picking the To Object puts that body in the box, so you can see it. Take it out of the
box and it stays a separate body that only sets where the extrusion ends, as long as another body
is still in the box: an empty box is All, which joins every body the extrusion touches, the To
body too. A hidden body is not put
in. With **Two Sides**, each side whose extent is To Object puts its own body in the box, and
each can be taken out on its own. A Join To Object saved by an earlier release joins the bodies it
runs to whatever its targets say, and keeps doing so until you edit it in the Extrude window,
which shows those bodies in **Target Bodies** too.

**To Object** and **From Object** also take an origin or construction plane, or a construction
point. The extrusion follows the plane or the point when a parameter moves it. A plane parallel
to the sketch ends the extrusion on it. A plane at a slant cuts the end along it, as a slanted
face does. A plane the extrusion runs along gives no end, so it can't be picked. A point ends
the extrusion on the plane through it, parallel to the sketch. Editing the extrusion shows the
plane or the point it follows. Scripts and MCP give them as `to: {plane: "Target"}` (or just the
plane's name) and `to: {construct_point: "P1"}`, and the same for `from`. With **Two Sides**,
scripts and MCP give the second side's To Object the same way, as `to2`. The second side ends on
a level, so it takes a plane parallel to the sketch or a point; a plane at a slant is refused.

**To Next** (Extent Type, or `to_next: true` in scripts) runs each part of the profile on, one
way, until it first meets a face of a solid body, so a boss grows up to a curved wall, a stepped
floor or several faces at different heights, and follows them when they move. A profile that
starts inside a body runs on until it leaves it instead, which is how a Cut To Next is made. It
is refused, with the reason, where part of the profile meets no body, where part runs on past
the side of a body that covers only part of it (split the profile, or use To Object), where the
profile of anything but a Cut starts partly inside a body and partly outside, and for a Cut that
starts wholly outside every body. A Cut whose profile runs past the edge of a body is not refused:
it cuts from the part of the profile that starts inside, and nothing from the rest. To Next
doesn't yet go with Two Sides, Symmetric, a taper or a thin wall.

Dragging Extrude's distance arrow stops at flat faces parallel to the profile that lie over it,
such as the far side of the block a cut goes into: once the arrow's tip comes within a few
screen points of such a face, the distance becomes exactly that face's and the face is
outlined. Elsewhere the distance moves in round steps. Hold Alt or Ctrl for a free drag, which
stops at neither. **Extrude arrow stops at faces** (Preferences › Tools, on by default) turns
the face stops off; the arrow then moves in round steps only, as before. The distance stays a number; to follow the face when the model changes, use
**To Object** or **Through All**.

While the window of a **Box**, **Cylinder**, **Sphere**, **Torus**, **Cone**, **Wedge** or **Coil**
is open, for a new shape or in Edit Feature, an arrow stands on each wall a size moves. Pull it and
the wall follows the pointer in the same round steps. Hold Ctrl (Cmd on a Mac) to pull freely, or
Alt while **Alt / Option also frees manipulator arrows** (Preferences › Sketch) is on, as it is by
default.

| Shape | Arrows | What stays |
| --- | --- | --- |
| Box | Length, Width, Height | The corner, or the center when that places the box |
| Cylinder | Diameter or Radius, Height | The axis and the bottom |
| Sphere | Diameter or Radius | The center |
| Cone | Both diameters or radii, Height | The axis and the bottom |
| Torus | Major radius, Minor radius | The center |
| Wedge | Length, Width, Height, and the four sides of the small face | The corner |
| Coil | Diameter, and Pitch or Height, as **Size by** says | The axis, the start and the revolutions |

A coil sized by height and pitch keeps its pitch and changes its revolutions. A coil with a sketch
profile has only the arrow for its pitch or height. Revolutions and Section size are typed.

The value shows beside the arrow, where you can type it too, and Esc during a pull puts it back. A
size that holds a parameter's name or a formula has no arrow, so a pull never replaces it. An arrow
that would lie on another one stands a little further out.

**Shell**, **Dome** and **Bounding Solid** have one such arrow, with its value beside it from the
start:

| Feature | Arrow | Where it stands |
| --- | --- | --- |
| Shell | Thickness | Across the wall at the rim of the opening: inward for Inside, outward for Outside, both ways for Both. For a closed hollow, or when the first face picked is curved, on the largest flat face that stays |
| Dome | Height | On the middle of the picked face, the way the dome rises |
| Bounding Solid | Margin | On the middle of the top of the box; all six sides move together, down to 0 for a tight box |

When one of these three holds just a parameter's name, a pull changes the parameter: the field shows
`wall = 3 mm` until OK, then `wall` again, and one Undo takes back the feature and the parameter
together. A formula has no arrow.

**Circular Pattern** and **Pattern on Path** have a handle too, for a new pattern and in Edit Feature:

| Pattern | Handle | What a drag sets |
| --- | --- | --- |
| Circular Pattern | A grip at the end of the arc the copies cover | Total angle, in 5° steps up to 360° |
| Pattern on Path | A mark on the path, at the second copy for Spacing and at the last copy for Distance | Spacing or Distance, in round steps |

Ctrl (Cmd on a Mac) or Alt drags freely, and Esc during a drag puts the value back. With many
copies the handle and the value follow at once, and the copies as soon as they are ready. If the
field holds only a parameter's name, the drag changes that parameter when you click OK. A formula
has no handle, and neither has a pattern spread evenly along its path. While **Instances to skip** is
on, its markers take the handle's place. Quantity is typed.

A positive extrude taper slopes the side walls outward, so the profile grows along the
extrusion direction and the far end is larger; a negative taper slopes them inward, making
the far end smaller. For example, a 10 × 10 mm square extruded 10 mm with `taper: "5 deg"`
has an approximately 11.75 × 11.75 mm far face; with `taper: "-5 deg"`, it is approximately
8.25 × 8.25 mm.

A taper slopes the sides of any profile, sketch text included: lines, arcs and spline or conic
curves move in or out together, and a flat tip shorter than the taper closes to a point. On
spline and conic sides the slope is approximate: the moved outline is a curve of the same kind
within 2 % of the taper's offset (or 10 µm) of the true one, a curve that turns too much for
that being cut into pieces first; where a curve bends tighter than the offset, the offset folds
and is smoothed over. A taper steeper than the profile's details (a stroke, a curve or a gap
narrower than it) is refused. The refusal says as much as is known of how wide that part is, how
far from the start it closes, a distance that builds and a taper that builds; with two sides,
several profiles or a profile with holes it also says which part those are for. When an inward
taper closes the whole profile before the far end, the body ends there and the feature's warning
says how far it reached. It says the same of a hole that an outward taper closes part way, and
of a body or a hole that closes before it reaches a slanted or curved To face. A taper
composes with a start offset (a drafted pocket that starts part way up a part): the offset moves
the profile along the normal and the sides are drafted from there, so the profile is the section
at the start whatever the offset. On a symmetric extrude the taper drafts both halves from the
start plane outward; on two sides it drafts the first side, and `taper2` (Taper Angle 2) the
second, which takes the taper when `taper2` is left out. A taper of 6 deg with `taper2: "-6 deg"`
makes one slope through the profile. A thin wall on two sides or symmetric, and a symmetric
extrude with Symmetric Offset, are not tapered yet and say so.

**Profile Offset** (`profile_offset` on `solid.extrude`, under Advanced in the Extrude dialog)
moves every side of the profile by a distance before it is extruded: outward when positive, into
the material when negative, and the holes of the profile the other way. The sketch, the start and
the depth stay as they are, so one sketch makes a part and the pocket it goes into: draw a Ø10 mm
circle, extrude it as the pin, and cut with a Profile Offset of `0.2 mm` for a Ø10.4 mm hole. The
distance is per side; for a clearance given on the diameter, type `fitGap / 2`. Corners stay sharp
(a very acute one is cut off square). A hole that closes is filled, and the feature says so. An
offset that leaves nothing of a profile is refused with the most it can shrink by, and so is one
larger than the radius a spline of the profile bends with on the side it moves to. It is not for a
thin wall, whose thickness and side already say where its faces lie, or for a surface extrude.

**Thin Extrude** (`thin: true` on `solid.extrude`, the Thin Extrude box in its dialog) builds a
wall of constant thickness along sketch curves instead of filling profiles: open chains (a single
wall) and closed loops (a ring), lines, arcs, circles, ellipses and splines. In the dialog, a
picked profile stands for the curves around it (its outline and its holes). The wall lies on the curves' centre, inside,
outside, or on both sides with two thicknesses (`side`: `center`, `inside`, `outside`,
`two_sides` with `thickness2`). A closed loop's inside is the area it encloses; an open chain's
is the side it bends toward (the inside of a U), and a straight line's is the left of its first
curve as drawn. Curves that meet end to end are one chain whose corners are mitred; walls that
cross or meet (a ring and a cross, a honeycomb) become one piece. Every extent, operation and target of an extrude applies, and a taper
for walls of straight lines or of whole circles. A wall thicker than the
radius of a curve it follows on the inside is refused. A closed wall is open at both ends;
**Close Ends** (`close_ends`: `none`, `start`, `end` or `both`) closes the space inside it with a
plate as thick as the wall, at the start, at the far end or at both, so a closed outline becomes a
box with a floor or a hollow part. The start is the end by the sketch; with two sides it is the
second side's end, and with Symmetric the end below the sketch. A wall that stands inside another joins that
plate, and what it goes round itself stays open. Closed ends don't yet go with a taper, To Next,
Symmetric Offset or an end on a slanted or curved face, and say so. Spline walls follow the exact offset
within 0.0001 mm.

**Sweep** mitres the sharp corners of its path. Where lines and arcs of one plane meet at a corner,
the two neighbouring runs of a solid sweep are cut where their walls meet, if the profile is drawn
square to the path. Beside a curve they are still cut on the plane that halves the corner, without
a message, in these cases: an ellipse or a spline, a side whose lines and arcs join slightly out of
tangent within the profile's reach of the corner, a twisted or scaled sweep, a sweep with guide
rails, a surface sweep and a profile that reaches the centre of an arc. On the inside of the corner
such a sweep can lose a little volume. A surface sweep cuts only the walls beside the corner, and
keeps those further on where the path curves back across that plane. For a profile drawn square
to the path, along lines and arcs in the corner's plane: where an arc just past the corner bends
back toward that plane before the whole profile is past it, the walls beside the corner and those
further on can't be told apart on that plane, so the surface sweep is refused and says where. A
wider arc there, or Sweep, makes it. So is a path that ends past a corner before the whole profile
is past that plane, which would leave part of the walls out from the corner to the end: a longer
path there, or Sweep, makes it.

Editing an extrusion retains its signed distances, From/To Object inputs, taper expressions
and explicit body targets. Revolve edits retain world, sketch, explicit-line and model-edge or face axes, both
angle expressions and To Object targets. An unchanged **All profiles** selection continues
to include profiles added later. Cancel restores the complete timeline; a successful edit is
one undo step, including downstream parameter changes. Editing a placed component previews the
edited feature before its downstream history. Cylindrical Emboss profile guides follow the
sketch's chosen occurrence frame.

Newly selected adaptive profiles store complete outer and hole source identities when the
entire boundary can be qualified. Changing an ellipse or periodic offset after extrusion can
then change its spline span count while keeping the same selected material region. A partial,
intersected or ambiguous boundary cannot satisfy that whole-source reference; changing the
hole identities also makes it lost. Older curve-span selections retain their exact stored
multisets. If an older feature has already lost its profile after subdivision changed, edit
the feature and reselect the intended current region to capture the new identity.

New symmetric solid extrusions treat the entered distance as the total thickness and split it evenly
around the start plane: 10 mm spans -5 to +5 mm on an XY sketch. Switching from One Side to
Symmetric keeps the entered total thickness. Through All still reaches targets in both
directions, and Two Sides retains its independent distances. Symmetric extrusions saved before
this change keep their original per-side distances when reopened or edited. Selecting another direction
in the feature editor uses the current total-distance convention.

New symmetric revolves split the entered angle evenly around the sketch profile, regardless
of which way the selected axis points. Two Sides measures the second angle backward and the
first angle forward along the sketch-normal sweep direction. Profiles on opposite sides of
an axis each use their own sweep direction. Designs saved before format 11 keep their original
angular placement when opened, edited or copied; creating another revolve uses the new behavior.
To Object follows that same direction for each selected profile, including curved target faces.
Pick a target away from the axis so its angular position is defined.

**To Object** also takes an origin or construction plane, or a construction point. The revolve
follows the plane or the point when a parameter moves it, and Edit Feature shows it again.
Scripts and MCP use `to: {plane: "Stop"}` (or just the plane's name) and
`to: {construct_point: "P1"}`. A plane that holds the axis stops the revolve at the first
half of the plane it meets, turning its own way; the half that holds the profile does not stop
it. A plane that does not hold the axis, or a planar face of a body (`to: {face: [x, y, z]}`),
ends the solid in that plane instead: each point of the profile turns until it meets the
plane, so the end face lies on it. A plane the profile can't reach, one that crosses the
starting profile, or one too close to it to build the thin solid between is refused and the
message says which.

For **Emboss** on a picked face, select the face (planar, a cylinder wall outside or a bore, or
another curved face) and a sketch profile. **Deboss** cuts into the face (outwards from a bore, which an Emboss raises towards the axis; a Deboss that would break through the outer wall is refused). On a
complete cylinder or coaxial sleeve every profile wraps round the wall by arc length: straight edges
along the axis and round the circumference keep exact radial walls, and curves, diagonals and text
wrap too, their edges and walls fitted within the part's tolerance. Profiles may have holes and
concave outlines. A raised profile may be as tall as the wall, ending on its end faces, but must not
run past them; a sunk one may. A partial cylinder wall bounded by two arcs
round its axis and two lines along it (a half tube, a rounded box corner, a revolved wall) wraps the
same way; the profiles must stay inside the picked face, and raised material that runs into another
part of the body, or sunk material that breaks through another face, is refused. On any other
cylinder face and any other face, each closed region follows the face at the given depth: on a
cylinder it is laid on the wall at its arc length from the sketch, elsewhere it is projected along
the sketch normal; a region that does not lie wholly on the face is refused. Capture pending component positions before applying. The
feature stores the selected target and author occurrence paths, so edits and reopening retain the
chosen instances. A new Emboss without an explicit face infers a unique eligible cylinder, outside or a bore;
select the face when the target is ambiguous. Older saved features without a face retain their
planar placement.

**Offset X**, **Offset Y** and **Angle** in the Emboss dialog place the profiles on the face
without editing the sketch. The offsets move them along the sketch's own x and y; the angle turns
them counter-clockwise in the sketch, about the middle of the box round the picked profiles, and
the offsets are not turned with them. On a cylinder wall an offset along the direction the sketch
runs round the wall slides the profiles round it by that arc length, and one along the axis slides
them along it. Each takes an expression, so a parameter can drive it; an empty field leaves the
profiles where the sketch has them. The profiles must still lie wholly on the face once placed.

With **Placement handles** on (Preferences › Tools, off by default), the profiles can also be
placed in the view while the Emboss dialog is open. A dashed cross stands where the middle of the
box round the picked profiles lands, on the Target Face or, with none picked, in the sketch: drag
it across the face to set Offset X and Offset Y. Drag the grip of the ring round it to set Angle.
The offsets take round steps of the view and the Angle steps of 5°; hold Alt or Ctrl to move or
turn freely. While you drag, the box round the profiles is outlined where it lands, ahead of the
preview. Nothing is built until OK. On a cylinder picked as the Target Face the cross stands on
the wall, where the profiles are laid round it. A sketch that touches a cylinder is wrapped round
it even with no Target Face, but the cross is then in the sketch: pick the wall as the Target
Face, on the side the sketch touches, to bring the cross onto the wall. A Target Face that is
neither flat nor a cylinder's has no handles; its Emboss is placed by the three fields.

A **Hole** with **Single** placement can also sit at distances from up to two straight edges of
its face. After picking the face, click **Reference 1** and pick an edge, then pick a second one
into **Reference 2**. Each edge gets a **Distance** row, measured from where you picked; the
canvas shows each one as a dimension from the edge to the hole's centre, with a box beside it.
Type a distance in either place and the hole moves so its centre is that far from the edge,
measured in the face's plane. Moving the hole measures the distances again. The hole keeps its
distances when the part changes: it follows its edges, and the distances are parameters like its
diameter.

While the **Hole** window is open, for a new hole or in Edit Feature, its sizes have handles in the
model beside the arrow of its depth. Pull one and the wall follows the pointer in round steps. Hold
Ctrl (Cmd on a Mac) to pull freely, or Alt while **Alt / Option also frees manipulator arrows**
(Preferences › Sketch) is on, as it is by default.

| Hole Type | Handles | What stays |
| --- | --- | --- |
| Simple | Diameter, Depth | The centre |
| Counterbore | Also its diameter, at its edge, and its depth, at its floor, in a second colour | The hole |
| Countersink | Also its diameter, at its edge, and its angle, on an arc between the two sides, in a second colour | The hole; the angle also keeps the diameter |

A pull stops where the hole could no longer be made: a counterbore stays wider than its hole and
above its bottom. The diameter of a tapped hole or a clearance hole comes from its list and has no
arrow. With several holes the handles are at the first one, and a pull changes them all.

A size that is a parameter's name keeps the name: the pull gives the parameter a new value, with
everything else that reads it, once you click OK. The field shows both until then, such as
`bore = 10 mm`. A formula has no handle, so a pull never replaces it.

Seen from so far away that two grips would lie on each other, only the size whose box has the
keyboard shows its grip, or else Diameter and Depth. Zoom in and all are back.

A **Cylinder** placed on a planar face takes reference edges the same way. Select the face, then
start **Cylinder**: it stands where you clicked, and the window has **Reference 1** and
**Reference 2**. Pick one or two straight edges of that face; each gets a **Distance**, measured
from where you clicked, which you can also type in the window or in its box on the canvas. The
cylinder's base centre then follows the edges when the part changes, and the distances are
parameters like its radius. Edit Feature picks the edges again. A **Cone** takes its face and
reference edges in the same way, and so does its base centre.

A **Hole** with **Single** placement drills where you pick a planar face. A pick on or near a
point of a shown sketch that lies on that face, such as a circle's centre, places the hole
exactly at that point, as **Multiple** placement picks it; **Select Other** (press and hold) also
offers the face where you clicked. The corners of text outlines don't count, nor do projected
points while the sketch hides projected geometry. The hole keeps that place on the face; to have
holes follow later edits of the sketch, place them with **Multiple**.

Two settings under **Create Hole** in **Preferences › Design**, both off by default, change how
a Single hole is placed:

- **Snap to face and edge centres**: the face itself offers snap points too: its middle, and the centre
  of each round edge on it (a boss standing on it, a rounded corner, a hole already in it). While
  the cursor is over the face they show as small marks; a pick near one, or on or beside one of
  those round edges, places the hole at that centre, and the mark it takes is named. Hold **Alt**
  or **Ctrl** to place the hole exactly where you click.
- **Move holes by clicking or dragging**: each placed hole has a handle at its centre. Drag it
  to move the hole (it snaps when snapping is on), or click it to take the hole out. A pick
  elsewhere on a face that already has a hole moves the hole there instead of taking it out.
  **Edit Feature** shows the handle as well, so a hole can be moved later.

The Hole dialog draws a section through the hole as its options make it (type, extents, drill
point, tapped) and puts each size in a field beside the dimension it sets; hovering a field, or
typing in it, lights its dimension.

**Hole Tap Type** is **Simple** (type the diameter), **Clearance** (a hole a bolt passes
through) or **Tapped** (a thread). With Clearance, pick the bolt **Size** (M1.6 to M64) and the
**Fit** (Close, Normal or Loose): the hole takes the ISO 273 clearance diameter, shown in
**Clearance diameter** as a default you can change, the way **Tap drill diameter** works for a
tapped hole; the section shows the bolt's shank through the hole. Scripts use `clearance: "M4"`
with `fit: "normal"` on `solid.hole`. The hole stores its diameter, not the bolt: **Edit Feature**
opens it as a Simple hole of that diameter.

With **Hole Type** Counterbore and Clearance, **Screw head** sizes the counterbore for a cap
screw: a socket head (ISO 4762) or a button head (ISO 7380-1) of the bolt's size. It fills
**Counterbore ⌀** and **Counterbore depth** with the head's diameter and height plus 0.5 mm each
side and below; change either to use your own. Scripts use `head: "ISO 4762"` with `clearance`
on `solid.hole`.

With **Hole Type** Countersink and Clearance, **Screw head** offers a countersunk socket head
(ISO 10642). It fills **Countersink ⌀** with the head's diameter plus 0.5 mm each side and
**Countersink angle** with 90°, so the head sits 0.5 mm below the face; change either to use your
own. Scripts use `head: "ISO 10642"` with `clearance` on `solid.hole`: the hole type then
defaults to countersink.

**To Object** also takes an origin or construction plane, or a construction point. A plane
drills to where the hole's axis meets it, and a point drills level with it, along the axis. The
hole follows the plane or the point when a parameter moves it, and Edit Feature shows it again.
Scripts and MCP use `to: {plane: "Floor"}` (or just the plane's name) and
`to: {construct_point: "P1"}`. A pattern's copies drill to the plane or the point moved with each
copy, as they do to a picked point. A plane the hole runs along gives no end, so it is refused.

A hole that comes out of the part (**Extents** All or To Object, or a depth that ends on the far
face) can also have a seat on the far side. **Far Side** is None, Counterbore or Countersink; the
section picture shows the seat at the bottom of the hole, with its **Far counterbore ⌀** and
**Far counterbore depth**, or **Far countersink ⌀** and **Far countersink angle**. The seat is cut
back into the part from the face where the hole comes out of the bodies it cuts for the last time:
through two plates with a gap, it is on the second plate's far face. Each copy of a patterned hole
has its seat on its own far face, and a copy that misses the part is only a miss. Scripts use
`far: {type: "countersink", cs_diameter, cs_angle}`, `far: {type: "counterbore", cb_diameter, cb_depth}`
or `far: "same"` (the hole's own counterbore or countersink) on `solid.hole`.

The **Thread** feature's **Hand** is **Right** (the default), **Left**, or **Both** (a right- and
a left-handed groove crossing, as on a reversing screw). Scripts use `hand: "left"` (or `"right"`,
`"both"`) on `solid.thread`; omitted, a thread is right-handed, unless its designation ends in LH
(`M8x1-LH`). A tapped hole's **Hand** is Right or Left.

**Shaft Spline** (MODEL › CREATE, in the Create menu) is one History feature that cuts a spline into a
picked round shaft or bore, or, with nothing picked, makes a new splined shaft, a hub or both. Pick
the outside of a shaft to cut the spline into it, a bore to cut the hub's teeth, or both to cut a
pair that fits. The **Type** is Involute, Straight-sided or Serration. The dialog draws the teeth as
you change them and says in words when the numbers make no spline. By default the shaft's diameter
follows the spline's numbers (more teeth of one size make a larger shaft); **Fixed diameter** keeps
the shaft's own size and works the spline's size out from it. A round face has two ends, so each
picked part takes a second pick, **Shaft start** or **Bore start**: the face the teeth start from (the
part's end, a shoulder or a chamfer). **Length** is measured along the picked round face from that
end. **Round the ends** makes each tooth space end in the curve a
cutter of the given diameter leaves. **End chamfer** (shaft) and **Entry chamfer** (hub) are cut by
the spline itself, so they follow the size and the tooth count; each takes the Chamfer tool's types
(Equal Distance at 45 degrees, Two Distances, Distance and Angle). A **Master spline** (a tooth left
out, or a wide tooth) lets the hub go on one way only. The numbers that size the teeth stay at the
top of the dialog, and the rest is in groups that open and close: **Tooth form**, **Fit** (the
clearances), **Tip corners**, **Chamfers**, **Groove end**, **Master spline**, **Hub** and **As
made** (what the clearances come to). Scripts use `shaft_spline.insert`. How the numbers work is in the
[shaft spline details](https://github.com/tangency-labs/solidcraft/blob/main/docs/shaft-splines.md).

Fillets and chamfers handle straight edges between planar faces, whole smooth loops, runs of
neighbouring edges with mitred or spherical corners, and closed chains of curved edges (a rolling
ball). See the roadmap's [known limitations](https://github.com/tangency-labs/solidcraft/blob/main/docs/roadmap-detail.md#known-limitations) for the rest.

**Corners** in the Chamfer dialog shows when three or more of the picked edges meet at a corner
and every edge that meets there is picked, such as all three edges of a box corner. It sets how the chamfers close that corner. **Mitre**, the
default, runs the chamfers on until they meet in a point. **Chamfer** cuts the corner itself off
with a flat face through the ends of the chamfers. A chamfered corner is made for equal-distance
chamfers only, so the row is greyed out for a chamfer with two distances or an angle.

**Keep edges** in the Chamfer dialog is for a chamfer larger than a face beside its edge, such as a
10 mm chamfer on a 6 mm step. Off, the default, the chamfer cuts past that face at its full size and
into what stands beyond it. On, it ends on the face's far edge, and what lies beyond stays as it is.
It works for one edge with equal distances so far and is greyed out otherwise.

To round only the edge where two faces meet, pick those two faces in **Fillet** and turn on
**Between faces**. Pick both faces on one solid. By default Fillet rounds eligible
boundary edges on both faces. It skips smooth joins, so a plate with rounded outer edges
can still have its hole rim rounded on its own. **Between faces** keeps only the shared edges and stops at their
ends, even when a tangent edge continues beyond them. Editing the fillet shows the saved edges.
For a variable or spline radius, turn off **Between faces** and pick an edge to set the start point.

For example, on a 40 × 30 × 10 mm box at the origin, the top and front faces share a 40 mm edge.

```json
{"command":"solid.fillet","params":{"between_faces":[[20,15,10],[20,0,5]],"radius":2}}
```

If a straight chamfer separates the two flat faces, the same picks replace that bevel
with a round. Use **Constant radius** and **Exact radius**. For example, on a fresh box
of the same size, bevel the top front edge first and then round between the same faces.

```json
[
  {"command":"solid.chamfer","params":{"edges":[[20,0,10]],"distance":1}},
  {"command":"solid.fillet","params":{"between_faces":[[20,15,10],[20,0,5]],"radius":2}}
]
```

The earlier Chamfer stays in the timeline. Fillet remembers both faces and the
single four-sided bevel made by that Chamfer. Editing the fillet shows the two
faces. Suppressing it restores the bevel. Fillet refuses other gaps, including
an imported bevel with no Chamfer feature. You cannot pattern or mirror this
fillet as a feature.

**Continuity** in the Fillet dialog controls how the round meets the adjacent faces.
**Tangent (G1)**, the default, uses a circular section. **Curvature (G2)** matches both
the tangent plane and the curvature of each face along the join. Where the round meets
a plane, its curvature goes to zero.

You can use **Curvature (G2)** on straight edges and on curved edges. For example,
round the edge between two spline faces of a loft, or the closed rim of an extruded
periodic spline. A closed rim has no end faces. To check the joins, run
`inspect.continuity` on the body and look for the two seams along the fillet.

At **Curvature (G2)**, **Radius** sets the same contact setback as a circular fillet of that radius,
and it keeps the value typed when you switch Continuity. Where two
planes meet at a right angle, the setback equals the entered value. On a curved
face, the setback can differ even at a right angle. Curvature varies across the round.
Reduce and Taper to Fit are unavailable for this type.

On a straight edge between planes, the G2 section has the same area as the circular
section. With perpendicular ends, both rounds therefore remove the same volume at a
convex edge or add the same volume at a concave edge. With sloped ends the volumes
can differ.

Scripts and MCP use the same command, for example on a 20 mm box:
```json
{"command": "solid.fillet", "params": {"edges": [[20, 0, 10]], "radius": 2, "type": "curvature"}}
```
`type: "g2"` is an alias. Existing fillets still default to circular, constant-radius G1 blends.

**Two distances** gives each adjacent face its own setback on straight edges between
planes and circular rims between a cylinder and its cap. The conic is tangent to both
faces and becomes circular when the distances are equal. Distance 1 starts on the
more upward-facing face. **Flip sides** exchanges the two setbacks.

To round several edges at different radii in one fillet (where rounding them one after another
cannot meet at their shared corners), scripts give `edge_radii`: one radius per picked edge, in
the order of `edges`. `radius` stays the nominal radius (usually the first). It takes a constant,
exact, rolling-corner, mitred fillet of the picked edges alone (`tangent_chain: false`); with any
other option, or a count that does not match the edges, the command is refused, saying why:
```json
{"command": "solid.fillet", "params": {"edges": [[20, 0, 10], [40, 15, 10]], "radius": 1, "edge_radii": [1, "3 mm"], "tangent_chain": false}}
```

Where three or more rounded edges meet at a corner, the Fillet dialog shows **Corners**: **Ball**
(the default, a piece of the rolling ball's sphere, tangent (G1) to each round) or **Smooth
patch** (`corner: "g2"`: the corner is set back along each edge and filled with a
curvature-continuous (G2) patch, so reflections run through it without a kink). A smooth patch
takes **Constant radius** and **Exact** fit. Its **Setback** is how far along each edge from the
corner the patch starts, one distance for every corner (`setbacks`); left empty, it is 1.5 × the
radius.

Draft leans the faces you pick by an angle to the direction of pull, about the line where each one
crosses the neutral plane. The angle is added to the wall's own slope: a wall that already leans 5°,
drafted 2° more, ends at 7°. To end at a known slope, give the difference. With **Tangent** on, the
angle is measured from the direction of pull instead.

In **Modify → Draft**, turn on **Tangent** to fill an undercut under a round. Pick the curved
face and a neutral plane that touches or cuts the part. Draft finds the reflect lines where
the new walls meet the round at the requested slope. It extends those walls to the plane,
adds the missing material and keeps the part on the far side of the plane. The contact lines
move when you edit the angle. At 0° they follow the silhouette.

Use a version that supports **Tangent** to edit and export the design. If an older version
offers **Undo** because it kept the saved shape, close without saving and reopen the original
in a supporting version. Saving the recovered shape can leave a fixed copy in History
that still replaces the drafted body after a rebuild.

If you already saved the recovery, use the original file if available. Otherwise, work on
a copy in a version that supports **Tangent**. For a body named Roll, for example,
[suppress](timeline-2d.md#suppressing-features) **Roll Saved Model**, then the **Remove Roll**
step immediately before it. Check any later features that depend on the saved copy.
Before exporting, change the draft angle, confirm the final body changes, then restore
the intended angle.

Use the outer cylindrical faces of a convex, uniform extrusion with a line-and-arc profile,
a whole sphere or a ring torus. Pull perpendicular to the plane, across the extrusion or
along the ring axis. Other shapes, including freeform faces, are refused. Scripts can set
`pull` to the opposite plane normal to fill the other side. This example pulls up from XY.

```json
[
  {"command": "solid.cylinder", "params": {"base": [0, 0, 10], "axis": "X", "radius": 10, "height": 20}},
  {"command": "solid.draft", "params": {"faces": [[10, 10, 10]], "neutral": "XY", "angle": "5 deg", "tangent": true}}
]
```

Parting Draft drafts every wall of a body away from a parting plane, on both sides, without the
need to pick faces. It is meant for a pattern or a casting that splits at a parting line. Walls
are the faces that run along the direction of pull, which is square to the parting plane: flat
sides, and the round sides of bosses and holes whose axis runs along the pull. Tops and bottoms,
which face along the pull, are left alone. Outside rounds the parting plane cuts through the
middle (a boss's side, a bent tube, a ring lying in the plane) already draw from the sand, so
Parting Draft leaves them as they are. It leaves a groove turned into a shaft, parted through
the shaft's axis, as it is too. A hole whose axis lies in the parting plane has natural draft too,
since each half is open at the parting line; a long or small one is often cored when cast. Parting
Draft leaves it as drawn, and a groove or ball socket the plane cuts through the middle too, and
says which features may need a core ("Bore may need a core"). A groove round a post, parted
through its middle, doesn't draw: each half of it leans back at the parting plane, and no core
along an axis frees it, so it's refused as a round that can't follow the drafted walls, with the
advice to move Parting Draft before the groove in the History.
Certain shapes are refused, including a face with negative draft
(an undercut: it widens away from the parting plane, so the mold half can't pull off), a hole or inside round that may need a core (one across the pull, off the parting plane),
and a round that can't follow the drafted walls. The refusal, shown in the dialog, names the faces
and says how to deal with them. **Keep undrafted** leaves a face exactly
as drawn, which suits a cored bore or a machined face.

**Angle** applies to both sides unless you enter a second angle in **Other side**.
The first angle then applies on the side the plane normal points to. The second applies
on the opposite side. Both angles must be greater than 0° and less than 45°.
Clear **Other side** to use one angle again. Use **Parting Draft** when the two mold halves
need different angles. For different angles on faces on the same side of the plane, use
**Draft** on each set of faces separately.

**Method** sets where the walls keep the size you designed. **Enlarge at parting line** (the
default) adds material. Each side needs its height × tan(its angle) of growth per wall at the
parting plane to keep its far end at full size. Both sides grow by the larger amount so they
meet without a step. The side that needs less growth keeps the extra material at its far end.
With one angle, the taller side sets the growth. **Shrink at far ends** keeps the outline at the
parting plane and removes material toward the far ends.

Holes go the other way. With **Enlarge at parting line**, a hole keeps its drawn size at the far
end of the side that sets the growth and gets smaller toward the parting plane. For example,
with one angle of 1.62°, an R2 hole through the taller side, 30 mm tall,
is R1.152 at the parting plane. With **Shrink at far ends**, a hole keeps its size at the parting
plane and gets larger toward the far ends. **Split body** splits the part into two bodies at the
parting plane, one for each side, named ‹body› (pos) and ‹body› (neg) unless you name them. It is not available when the
parting plane lies on a face of the part (a flat-back pattern), since there is only one side to
draft.

Scripts and MCP use `solid.parting_draft`. This example drafts a block crossing XY at 3° above
the plane and 12° below it. Omit `angle2` to use `angle` on both sides.
```json
{"command": "solid.parting_draft", "params": {"plane": "XY", "angle": 3, "angle2": 12}}
```
The reply lists the body's faces by what was done with each: `kept`, `drafted`, `kept_taper`,
`natural_draft` and `left_alone`.

Feature references to faces and edges are stored by name, so an upstream edit that moves geometry
keeps them on the right face (see [Persistent naming](../dev/naming.md)). When a reference can't
be found, the feature warns instead of silently picking another face.

**Plane Along Path** accepts one sketch curve (including a drawn 3D wire) or model edge.
Pick the path in the viewport and enter **Position (0 to 1)**: 0 starts the path, 1 ends it,
and 0.5 places the plane halfway along its length. The plane is perpendicular to the path's
local segment. Preview does not change the design; OK creates one editable timeline feature.
The plane follows later path edits. Curved paths use their sampled polyline; absolute distance,
reference-object placement and multi-curve chains are not yet available in this dialog.

**Point Along Path** puts a construction point on the path the same way. In both, you can also drag
the dot on the path: the position follows in steps of 0.01.

## Splitting a body with another body

**Split Body** (Model › Modify, or Surface › Edit) can cut a body with a surface body of any shape,
or with a solid.

1. Start **Split Body**.
2. For **Body to split**, pick the body you want to cut. To cut several bodies with the same tool,
   hold Ctrl and click them, or drag a box over them, and then click the **Splitting tool** field.
3. For **Splitting tool**, pick the other body in the Browser. Or click a face of it in the view:
   a **Cut with** choice appears, and **Whole body** makes all of it cut.
4. Press OK.

Several bodies are split in one step for Undo, and each gets a **Split** of its own in the timeline,
so you can change or delete one without the others. If the tool misses one of the bodies, none is
split.

The largest piece keeps the body's name, and the others are named after it: `Body1 (1)` and so on. The
name stays on that piece when a later change of size makes another piece larger, and in a copy of the
split. When a whole solid cuts, the part inside the solid keeps the name instead, whatever its size.
Pieces of an open surface have no volume, so there the side of the tool decides.

A solid leaves two pieces: the part inside it, and the rest. The solid itself stays as it was. A
surface cuts as it is, without being extended, so it must reach all the way through the body.
To cut with several bodies at once, add the rest under **Other bodies**; each of them must cut
something.

The other two choices under **Cut with** are **Face, extended** (the default: the one face you
clicked, carried on past its edges) and **Picked faces** (that face and any you add under
**Other tool faces**, as they are).

## Plane at an angle

**Construct › Plane at Angle** makes a construction plane that is turned from another plane about
an axis. Use it to sketch on a slope, for example the angled flange of a bracket.

1. Choose **Construct › Plane at Angle**.
2. For **Plane**, click the plane or flat face to turn from, or leave it empty for the shortcuts below.
3. For **Axis**, click the line to turn about: a straight edge, a sketch line or a construction
   axis, or choose a world X, Y or Z axis. A round edge or a cylinder face gives its own axis.
4. Type the **Angle** (it starts at 45 deg). A negative angle turns the plane the other way. When
   **Plane** is an origin or construction plane and the option below is **Default**, you can also
   drag the handle in the view.
5. Click **OK**. Then start a sketch on the new plane.

The **Axis** option under the angle says how the axis is used:

| Option | What turns |
|---|---|
| Default | The picked plane turns about the axis where the axis is. If the axis is off the plane, the new plane need not touch the picked one there. |
| Through the axis | The picked plane is first brought onto the axis, so the new plane contains the whole axis. |
| Use axis direction only | Only the direction of the axis counts. The plane turns about a line in that direction through **Pivot** (a vertex, sketch point or construction point) projected onto the picked plane, or through the plane's origin if you pick none. |

Leave **Plane** empty to make the plane pass through the selected **Axis**. The 0° reference depends on the pick:

- **Origin or construction axis:** XY aligned to the axis. XZ is used instead only when the length
  of the unit XY normal projected perpendicular to the current axis is at most `1e-6`.
  This length is the sine of the angle between the axis and vertical: even an axis 1° off
  vertical uses XY.
- **Straight edge with an adjacent flat face along it:** that face supplies the reference.
  A straight edge without such a face cannot be used alone.
- **2D sketch line:** a plane perpendicular to the sketch. A 3D sketch line cannot be used alone.

This reference is calculated anew from the current axis or supporting geometry at each rebuild;
it is not a stored base plane. Explicitly picked planes are unchanged by this automatic choice.

**Use axis direction only** needs a **Plane**; it is unavailable when using the axis alone.

From a script, the command is `construct.plane.at_angle`:

```json
[{"command": "construct.plane.at_angle", "params": {"base": "XY", "axis": "Y", "angle": "30 deg"}}]
```

Omit `base` to use the axis alone, including an explicit `{"origin": [0, 0, 10], "dir": [1, 0, 0]}`.

## Turning a construction plane or axis around

A construction plane faces one way, and a construction axis points one way. Sketches and features
built on them follow that way. If a plane faces the wrong way, a sketch on it faces the wrong way
too, and an offset plane from it goes to the wrong side.

To turn one around, edit it (double-click it, or **Edit Feature**) and tick **Reverse normal** for a
plane, or **Reverse direction** for an axis, under **Options**. The same option is in the window
when you make one. An arrow in the view shows which way the plane faces or the axis points.

- A plane stays where it is, and its normal points the other way. Sketches on it turn over, and
  offset planes from it go to the other side.
- An axis stays where it is, and points the other way. A plane at an angle about it, and a
  circular pattern of less than a full turn about it, turn the other way. A revolve about it
  stays as it is: it turns the way its own direction option says.

The plane or axis stays the same feature, so you don't need to fix what is built on it one by
one. From a script, give `reverse: true` to any `construct.plane.*` or `construct.axis.*` command.

## Cell Grid

`solid.cell_grid` fills the closed profiles of a sketch with cells and cuts them out of the bodies
(vents, grilles, weight-saving pockets), or with `mode: raised` stands them on the sketch plane as
material. A profile's outer loop is the field; a loop inside it is a keep-out.

The cells are hexagons, squares, triangles, circles or regular polygons (`shape`, with `size`), or
your own: `shape: sketch` repeats the one closed profile of another sketch of the design
(`cell_sketch`, lines and arcs, no holes), drawn and constrained like any sketch. A sketched cell
has no lattice of its own, so you give the layout:

- `pitch_x`, `pitch_y`: the distance between cell origins along a row and between rows.
- `stagger`: how far each row shifts along the row, as a fraction of `pitch_x`, 0 to 1 (default 0).
  0.5 gives hexagonal and brick layouts; other values give a skewed lattice.
- `cell_angle`: turns the cell about its own origin. `angle` turns the whole grid, as for every shape.
- `flip`: mirrors every other cell (row plus column odd), for cells that interlock.
- `cell_origin`: the cell's origin as `[x, y]` in the cell sketch's own coordinates (default: the
  profile's centroid). `anchor` is where the origin of the first cell sits.

`web` is the least distance between neighbouring cells, checked exactly on the lines and arcs: a
pitch that makes a cell overlap a neighbour or come nearer than `web` is refused. `size`, `sides`
and `dot_grid` are not used by a sketched cell. `clip` defaults to `whole` for a sketched cell
(`snap` for the built-in shapes), `free` trims the cells at the edge, and `snap` is refused.
A cell sketch with no closed profile, or with several, is refused with the sketch's name.

In the Cell Grid dialog, choose **Shape: Sketch**, pick one profile of the cell sketch, and fill in
**Pitch X**, **Pitch Y**, **Stagger**, **Cell angle** and **Flip alternate cells**. Cell size and
Snap are not offered, and the cell's origin is the profile's centroid (set `cell_origin` through the
command to move it).

## Section Analysis

Section Analysis cuts the view, not the design: what lies beyond the section's planes is hidden
and the cut faces are hatched (Hatch off draws them in each body's own colour). It changes no
geometry and is not saved with the design, but each change to it is a step in the undo history:
Undo brings back the section as it was. A section has up to six planes, and each hides what lies
beyond it: the view keeps only what every plane keeps, so two planes square to each other cut an
L-shaped piece away and keep a quarter, and three keep an eighth. As on a drawing, each plane's cut faces are hatched their own way, by the plane's number:
45° on Section 1, 135° on Section 2, then 30°, 60°, 120° and 150°, measured on the plane as seen
from the side it cuts away (upright on a wall, along X on a floor), so where two planes' cut faces
meet each keeps its own. A plane added after one is removed takes the lowest free number, so no
two planes share an angle. Hiding one plane leaves the others' hatch as it is. With **Section hatch** set to **By part** in Preferences (the default),
each cut body is also hatched its own way, in a colour of its own and with the plane's stripes
turned a quarter round where needed, so bodies whose cuts touch never look alike.

- The toolbar's **Section Analysis** starts a new section on a plane or planar face; its arrow
  and **Distance** move the cut. A positive distance cuts more away: into the part from a face,
  against the normal of a plane (below XY, for instance). A negative one moves the cut the other
  way. **Flip** hides the other side of the plane being edited and leaves it where it is.
  While you type in **Distance** or use another field, the view offers no other plane or points,
  and a click there leaves the plane as it is. Click **Plane** to pick again.
  With a section on show, the toolbar button turns the section off instead (unless
  Preferences › Interface › **Show viewport section status** is off).
- **Cut with: Box** hides everything outside a box instead. Pick the parts to put it **Around**
  (none picked means the whole design) and the **Space** left between; the box takes the parts'
  exact size. Then move single sides, in their X, Y and Z fields or by the arrow on each side in
  the view: only that side changes, and it stops before the opposite one. A box uses all six
  planes, so the section can have no others beside it. Save keeps it as one saved section, which
  opens as a box again. The box stays where it is when a part moves.
- **Face the View**, under Options, is off by default. With it on, picking a plane for a new cut
  hides the side towards you, so the cut face is in sight, whichever way the plane points. **Keep**
  still changes the side, and turning the view afterwards doesn't. The choice is remembered.
- While a plane is on show, the view's status shows the section: the first plane on show and
  whether it is hatched. Click it to edit that plane; its × removes every plane.
- Right-click a planar face and choose **Inspect › Section View**: the dialog starts on the face's plane,
  so dragging the arrow inward cuts into the part. With a section on, the face's plane joins it
  as another plane, cutting the same way: at distance 0 it hides nothing more, so the cut on show
  stays as it is, and dragged in it cuts its own side away as well.
- Right-click a cut face and choose **Edit Section View** to move or flip its plane (the others
  stay as they are), or **Turn Off Section View** to take that plane out; the last one turns the
  section off.
- Click a cut face to select it, together with other faces if you like: the view's corner shows
  its area and perimeter when it shows measurements, **Measure** takes it, and **Look At** faces
  it. Each separate piece of the cut is a cut face of its own. Once the pointer was on a cut face,
  its edges and corners can be clicked too, so **Measure** gives the distance between two points
  or edges of the cut. None of these belong to the body, so tools that change faces or edges don't
  take them, and they are let go when their plane moves or is hidden. Cut faces of mesh bodies
  can't be selected.
- **Look At** faces a cut squarely from its open side, centred on what the plane cuts, and from
  the other side when asked again. Click the section's row in the browser and press Ctrl+8 or the
  button, or choose it in the row's menu; in the cut face's menu it is **Look At Section**. A
  hidden section can be faced too, and a saved one with several planes is faced on its first.
  Scripts give `view.normal_to` a `section`: a plane's id or a saved section's name.
- The browser's **Analysis** folder lists each plane as **Section 1**, **Section 2** and so on,
  by the plane's number. Its eye hides and shows that plane, a double-click edits it, and Delete
  in its menu removes it. The folder's own eye hides the planes on show and brings them back;
  while it is hidden, a plane's eye says only whether that plane comes back with it, and a plane
  added or moved shows the folder again, with them. **Turn Off Section View** in the folder's
  menu removes every plane, hidden ones too.

Scripts use `inspect.section`: a `plane` replaces the section, `add: true` adds the plane to it,
`replace` moves one plane by its id, `remove` takes a plane out by its id, `hide` and `show` take
plane ids, `folder: false` and `folder: true` hide and show the Analysis folder, and `clear: true`
removes them all. `offset` moves the cut against the plane's normal,
so a positive offset cuts more away; `at` is a world coordinate on a named plane's axis.

`box` hides everything outside a box in one step: `{"box": {"around": ["Bearing seat"], "space": 5}}`
puts it around the named bodies or components, by their exact size, with 5 mm between on every
side, and `{"box": {"min": [20, 15, 10], "max": [40, 25, 20]}}` gives its corners in mm. Without
`around` it goes around everything visible, and `space` is 5 mm unless given. A box is three
slices, one square to each axis, so it uses all six planes: it takes the place of the section on
show, and with `add: true` it is refused while the section has other planes. The reply's `box` has
its corners and size, and a `note` when no visible part reaches into it. `save` keeps it as a saved
section.

`inspect.section.measure` takes a `plane` (with `offset` or `at`) and gives the area of the cut
from the exact faces, without showing a section or changing the one on show. For each body it
lists the area, the perimeter and the number of separate regions, and each region's area,
perimeter, centroid and holes. Each region and each body's whole cut also give their second
moments of area, for bending: `ixx_mm4`, `iyy_mm4` and `ixy_mm4`, about axes through the centroid
along `x_axis` and `y_axis`. `x_axis` is the world's X as seen on the plane (its Y on a plane square
to X). `bodies` names the bodies to measure; without it, every visible
body the plane cuts is measured. Mesh bodies, open bodies and sections that can't be read exactly
are listed in `unmeasured` with the reason, and are not part of the total.

`inspect.section.curves` gives the outline of the cut instead, as exact curves, without a sketch.
It takes `bodies` and `planes` (each a `plane`, with `offset` or `at` as above). For each body and
plane it lists the regions, with the lines, arcs and other curves of their outer loop and holes, in
the plane's own coordinates. A cut that can't be read exactly is listed in `unmeasured` with the
reason, and the others are still given.

To keep two cuts together, pick the first plane in **Section Analysis** and press **Apply**.
Pick the second plane and press **Apply** again. Under **Saved sections**, enter a name and
press **Save as…**. Save the design to keep the named section for the next time you open it.

In the browser's **Analysis** folder, click the eye beside the name to restore the cuts that
were visible when you saved the section. If only some are visible, the eye brings back the
missing cuts alongside the others. Click again to hide the group. To replace the current cuts
instead, click the name under **Saved sections** in the dialog. Use **Rename** or **×** there
to rename or delete a section.

Scripts use `inspect.section.save` (`name`),
`inspect.section.show` and `inspect.section.delete` (each by `section`),
`inspect.section.rename` (`section` and the new `name`) and `inspect.section.list`.

### Following a reference

A saved plane is **Fixed** in world coordinates by default. To inspect a moving part, pick a
construction plane or axis, a planar face, a bore or an edge and choose **Follow reference**.
If you used several picks to position the cut, the first supported pick carries the frame.
For a construction plane or axis shared by several copies, choose the **Instance** to follow.
Moving the section changes only the view. Saving a copy keeps the original section on show.
When adding cuts, coincident fixed planes share a slot. Attached planes with different saved
sources can move apart, so each uses its own slot even when the cuts initially coincide.

In **Analysis**, edit a saved section and choose **Reattach** to preview a new support with
the same local position, orientation and distance. Select **Keep current world position**
before picking to preserve the cut where it is. **Detach** fixes the current cut in place.
**Save** applies the edit. Cancel keeps the old reference. A warning on the row means that
the support or distance can no longer be resolved. The view shows the last cut until you
repair the reference or restore the original geometry.

For a construction plane called Bore, use `{"plane":"Bore","follow":true,"save":"Inside"}`
with `inspect.section`. For one particular copy use `{"follow":{"feature":12,"path":[4,9]},"save":"Inside"}`
with the feature ID and full path of occurrence IDs. A pick such as `{"body":"Block","face":2}`
or `{"body":"Block","edge":1}` in `follow` uses the current display body and zero-based index
once. Subsequent rebuilds use the stored topology and path. An explicit `plane` object sets
the initial world position and direction. The saved `offset` can be a length expression.
`inspect.section.list` returns the saved section ID and reports `reference` and `stale`
for attached planes.

## Checking a body

**Check Body** (`inspect.check_body`, in the menu of **INSPECT › CHECK**) says whether a body is
sound, for example an imported part or one an operation fails on. Pick bodies and press **Check**,
or press it with nothing picked to check the whole design, hidden bodies too. A body picked before
you open the window is checked at once. The check runs on a copy beside the window, and **Cancel**
stops it and keeps what it found, also on the body it was at. In the browser version the page
itself does the check, so press **Check** there for picked bodies too. The button goes once
everything was checked, and comes back when you change the picks, the limit or the design.

The answer is one line:

- **Sound**: every check ran and found nothing.
- **Usable, 8 notes**: nothing is wrong, but there are things worth knowing.
- **2 errors**: the body has faults that operations can fail on.
- **Not fully checked**: no error was found, but something could not be checked, and the line or
  the list says what and why. Mesh bodies are not checked, and a check you cancel is never called
  sound.

The list below it has the errors first, then open edges, edges shared by more than two faces, tiny
edges and faces, and edges that lie off their faces. **Tiny is below** sets what counts as tiny:
the length of an edge, or the width of a face. Click a row to see its face or edge in the view; a
hidden body shows while its row is selected. The list shows the first 200 rows and says how many
there are in all. **Copy as table** copies every row for a spreadsheet, in millimetres, also those
the list has no room for. Of one body at most 200 findings are listed and copied.

Whether a tiny face is a fault or wanted is for you to say. **Check Body** changes nothing;
**Repair part** is offered under the list when a listed body with an error is one that command is
made for.

## Comparing two bodies

**Compare Bodies** (`inspect.compare`) lays two versions of one part over each other, such as a
part and the same part exported by another program, and finds the places where only one of them
has material. It works from the two surfaces, not from a boolean of the bodies, so it also
compares bodies that share almost every face, the case a boolean (Combine, Interference) handles
worst.

```json
{"command": "inspect.compare", "params": {"a": "Bracket", "b": "Bracket (2)", "tolerance": 0.01, "color": true}}
```

Without `a` and `b` it compares the two selected bodies, or the design's only two. Both bodies
are measured (volume, area, centre of mass and box, and `difference`: b − a of each). Each
surface is sampled at points of its exact faces about `spacing` (0.5 mm) apart, each standing
for the area around it, and every sample measures its exact distance to the other body's faces:
`deviation` gives the largest and the mean distance each way. (A mesh body's own triangles are its
surface: they are sampled at their corners and at points at most `spacing` apart.) Samples further than `tolerance` (0.01 mm) form
the **regions**: `only_in_a` where `a` has material and `b` has none, `only_in_b` the other way
round. (An open surface body encloses nothing, so what deviates from it is material only the other
body has.) Each region gives its volume, the deviating surface area (estimated from its samples, so
less certain on a narrow face), the largest deviation and where
it is, its centre and box, and the faces of each body it lies on (`faces_a`, `faces_b`, numbered
as `model.faces` lists them), largest volume first. The volume, centre and box are exact
(`measured_by: "boolean"`): the pieces of the cut a − b (or b − a) that lie in the region,
measured as `inspect.measure` measures a body. When the cut cannot be made, runs out of time or
of its work budget, the region's volume and centre are estimated along lines through it, from
where they cross the two bodies' faces (`measured_by: "sampled"`, with `resolution` naming the
lines), for at most 30 s for each of `only_in_a` and `only_in_b`. A mesh body cannot be cut, so
volumes against one are always estimated. Where no estimate can be made either (a cancelled cut, a
body that encloses no volume), they are not measured (`measured_by: "not measured"`, null values,
`not_measured` says why), and the side's total is null. `identical` is true when nothing further
apart than the tolerance is found, every face could be read and every point measured, and
`verdict` says it in one line. `warnings` lists what makes
the result less certain: a body with faces that could not be read (the comparison reads its surface
without them), points that could not be measured or whose side the kernel could not tell, and a cut
that could not be made. With
`color`, the faces that hold a region turn
red where only `a` has material and green where only `b` has, on both bodies: the faces mostly
beyond the tolerance (a small change on a large face leaves the face alone), or, for a region
with none, the face with the largest share.
That is one undo step; without `color` the command changes nothing.

Large bodies are sampled more coarsely, at about `max_points` (two million, or eight million for a
mesh body) points each, not counting the points on the edges of the faces, which come on top;
`sampling.spacing_mm` says what was used and `sampling.points_a` and `points_b` how many points
each surface was read at, and a larger `max_points` (up to 50 million) samples them finer, at the
cost of time.

When editing an Extrude in the UI, the Browser's bodies, sketches, construction objects and
feature rows follow the history marker before that feature. Later objects return when editing
ends. Rolling back manually keeps feature rows listed, so they remain available to edit.
A hidden body supplying the profile's face is shown temporarily during the edit, including
when a folder or component hides it. OK, Cancel and Escape end that display override; the body's
saved visibility and unrelated visibility changes are preserved.

## Editing a feature from a script

For `solid.pattern.circular`, `axis` accepts `X`, `Y`, `Z`, `{origin, dir}`, or an edge or
round face of the model, `{edge: [x, y, z]}` or `{face: [x, y, z]}` (a point on it).
An explicit origin must contain three finite numeric coordinates in millimetres
(`[x, y, z]` or `{x, y, z}`); omitting it uses the world origin. Expressions and
construction-axis references are not supported. Invalid origins are rejected rather than
silently replaced with zero.

Linear, rectangular, and circular body patterns require the stored coordinates of
each copy to be finite and at most 10¹² in absolute value. This includes surface
origins and curve control points. A cylinder's cap plane origin can cross the
limit while all of its vertices still fit. Reduce the spacing or the number of
copies in a linear or rectangular pattern, or adjust the axis origin, angle, or
number of copies in a circular pattern.

## Axes and points on round edges and faces

Wherever a 3D command takes an axis (Revolve, Surface Revolve, Circular Pattern, Plane at
Angle, and Move's Rotate) you can pick a circular edge, which gives the axis through its centre
along its normal, or a cylinder, cone or torus face, which gives that surface's axis. Hovering
one in an axis input draws the axis as a dashed construction line, and the line stays drawn once
the axis is picked. Flat faces and edges that are neither straight nor circular can't be picked
there.

Revolve, Surface Revolve, Circular Pattern and Plane at Angle keep the picked edge or face as a
reference (`{edge: [x, y, z]}` or `{face: [x, y, z]}` from a script), found again by its
persistent name every time the design is evaluated. If a parameter moves the cylinder, the
feature turns about it where it is now. The axis always points the same way, with its largest
component positive, so a rebuild that reverses the edge doesn't flip the turn. Straight edges
picked as axes keep working as before, as a fixed line.

Where a 3D command takes a point (the construction points, axes and planes built from points,
Revolve and Extrude's To Object, a surface patch's pass-through points, and Move's pivot and
points), a circular edge stands for its centre. A hovered circle shows a small star at its centre.
A construction point keeps the edge, so it follows the circle's centre as the model changes.

`timeline.inspect {feature}` returns a feature's `definition`: the fields `timeline.edit` changes,
with their current values. `timeline.edit {feature, set}` merges `set` into that definition
(objects are merged field by field, anything else replaces the value), rebuilds the feature and
reports `recomputed` and `restored`. The feature's type cannot change, and sketch geometry is
edited with the sketch commands. Expressions are text (`"30"`, `"30 mm"`, `"width / 2"`,
`"45 deg"`); a bare number is a length in the design's units, or degrees for an angle.

```json
{"command": "timeline.inspect", "params": {"feature": "Slab"}}
→ {"type": "extrude", "type_name": "ExtrudeFeature", "design_units": "mm",
   "definition": {"sketch": 1, "profiles": {"type": "all"}, "operation": "new_body",
                  "extent": {"distance": "10", "direction": "positive"}},
   "inputs": [{"label": "Distance", "param": "d1", "expression": "10", "unit": "mm"}], …}
{"command": "timeline.edit", "params": {"feature": "Slab", "set": {"extent": {"distance": "12"}}}}
```

`design_units` is the unit of the design. A length typed as arithmetic without a unit, such as
`1/4`, is read in it. `timeline.add` reads `design_units` too, so a feature copied into a design
with other units keeps its size.

`inputs` lists the feature's named inputs. `parameters.change {name: "d1", expression}` sets one
of those directly. Optional fields that are not set do not appear in the definition; they can
still be added through `set`. The fields of the common features:

| Feature | Fields |
|---|---|
| Extrude | `extent`: {`distance`, `direction`: positive\|negative\|symmetric, `distance2`, `start_offset`, `through_all`, `taper`, `taper2`, `profile_offset`, `to`, `to_offset`, `from`}; `operation`: new_body\|join\|cut\|intersect; `targets`; `profiles`; `sketch`; `thin`: {`curves`, `thickness`, `side`: center\|inside\|outside\|two_sides, `thickness2`} |
| Revolve | `angle`, `angle2`, `symmetric`, `axis`, `to`, `operation`, `targets`, `profiles`, `sketch` |
| Fillet | `radius`, `edges` (a point on each edge), `body`, `style`, `edge_radii` (one radius per edge) |
| Chamfer | `distance`, `distance2` or `angle`, `flip`, `edges`, `body`, `corner` (mitre\|chamfer) |
| Box | `length`, `width`, `height`, `corner`, `operation` |
| Cylinder | `radius`, `height`, `base`, `axis`, `operation`, `references` (an `edge` point and a `distance` each, as a hole's) |
| Hole | `diameter`, `depth`, `position`, `direction`, `hole` (simple, drilled, counterbore, countersink), `thread`, `to`, `references` (an `edge` point and a `distance` each), `far` (a counterbore or countersink on the far side) |
| Shell | `thickness`, `faces`, `direction`, `body`, `tangent_chain` |
| Draft | `angle`, `faces`, `neutral`, `pull`, `body`, `tangent` (fill undercuts from the reflect lines) |
| Parting Draft | `plane`, `angle`, `angle2` (optional opposite angle), `method`: enlarge\|shrink, `split`, `body`, `exclude` (a point on each face to keep undrafted) |
| Offset face | `distance`, `faces`, `body` |
| Transform Face | `face`, `body`, `translate`, `rotate_axis`, `origin`, `angle` |
| Pattern | `pattern` (its kind and counts/spacing), `features`, `bodies` |
| Mirror | `plane`, `features`, `bodies`, `combine` |

For any other feature, `timeline.inspect` shows the fields.

A hole placed by length expressions keeps them in `at`, and one placed at a single sketch point
follows that point; its `position` stays the point it was given when it was made. For such a hole
`timeline.inspect` also returns `position_now`: where the expressions or the point place it now,
after a parameter or the sketch changed.

`timeline.inspect {features}` reads several features in one call: a list of feature ids, or
`"all"` for every feature in timeline order. It replies with `document_id` and `revision`, as
`document.revision` gives them, and with `features`, one item per feature. Each item is what
`timeline.inspect {feature}` gives, plus `component`: the feature's component, 0 for the root.
`missing` lists the ids that name no feature. The list takes ids only, not names, because a name
is looked up in the active component.

Where a command takes a face as a point (`face.delete`, `solid.shell`, `solid.draft`,
`solid.offset_face`, `solid.transform_face`, `solid.split_face`, the `faces` of `solid.replace_face`, and the `face` of
`sheet.convert`), a script can give the face's name instead, as `model.faces` lists it:
`{"command": "face.delete", "params": {"faces": ["F2:side#1", "F2:side#2"], "body": "Plate"}}`.
`model.faces` also lists a `point` on each face that picks it (the centroid of a face with a hole
in it is in the hole, that of a half cylinder inside the cylinder) and, for a cylindrical face,
its `cylinder`: `origin` and `axis` of its axis, and `radius`. A name that is more than one face
(the pieces of a split face, or one face of several bodies) is refused; `body` says which body to
look on.

**Transform Face** rotates one face about a pivot, then translates it. The surrounding
faces extend or trim to meet it. On a 10 mm cube, translating the top face up by 2 mm
makes the cube 12 mm high; sliding the same face along its plane leaves the cube unchanged.
The pivot defaults to the picked point. For example, to tilt the top of `Block` about
its front edge and then raise it:

```json
{"command":"solid.transform_face","params":{"body":"Block","face":[5,5,10],"axis":[1,0,0],"origin":[0,0,10],"angle":"45 deg","translate":[0,0,2]}}
```

Select a face and choose **Transform Face** from its context menu or the command palette.
To give Transform Face its own key, bind it in **Preferences → Shortcuts**.
The **Move/Copy** shortcut still moves the whole body, even when a face is selected.

Drag an arrow to translate along its axis, or drag a ring to rotate about that axis.
To rotate around a different point, choose **Pivot → Pick on face**. On a flat
face, click a marked corner, edge midpoint, or face center. The original face is shown
while you pick. The handles move to the new pivot and the preview resumes. The point is
saved as **Custom** coordinates, which you can also type or edit. **OK** applies the
preview; **Esc** discards it.

Press **Delete** on anything selected (bodies, faces, sketches, features, planes, components,
canvases). It runs as one undoable step and lists the features that would go with it or fail.

**Press Pull** (Q) on a flat face of a solid moves the whole face, as Offset Face does: the faces
beside it follow, so a flat cut along a round pin stays on the round. To stand straight walls on the
face's outline instead, use **Extrude** (E). A profile, a flat face of an open body, and flat faces of several bodies are extruded;
a curved face is offset, an edge gets a fillet, and a fillet's or chamfer's face opens that
feature. The script command `solid.press_pull` extrudes a flat face; `solid.offset_face` moves it.

Face Extrude, face Revolve, and Press Pull retain linked generated profiles. When a modified planar face has no construction certificate, these internal profiles use the legacy named-face attachment and projection behavior so upstream edits still update the plane and outline. This compatibility path is private to those modeling tools: newly attached user sketches require a certified face or an explicitly fixed plane. Legacy internal attachments can follow the nearest matching face after topology changes; inspect their result after major upstream edits. Activate the intended occurrence before generating a face profile from a repeated component; capture a separately moved source position before creating a legacy profile across components.

Negative Press Pull across supported aligned prismatic faces retains round through-holes,
including after a joined extrusion and in a rotated component occurrence. The cut partitions
the current material into axial sections, preserving the hole through undo, redo, and reopen.
Walls that cannot be qualified as a parallel extrusion still use the general Boolean path
and may report an unsupported coincident-surface operation atomically.
