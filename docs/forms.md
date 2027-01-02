# Forms workbench (draft)

Forms edits a low-resolution quad cage and evaluates a smooth Catmull–Clark
surface. The normal editing view shows selectable points, edges and faces on
the evaluated surface. Under the Selection filter, **Edit: Cage** draws, picks and
moves the control cage itself instead; **Surface** is the default. Finishing a
Form fits CAD surfaces and retains the editable source in the timeline.

This implementation is experimental. It is not a claim of complete parity
with other workbenches or of general downstream kernel robustness.

## Try it

In the **Surface** tab, choose **Forms** to create a primitive, **Form Pipe**
for a sketch/edge path, **Form Extrude** for a closed sketch or edge profile,
**Form Revolve** for a sketch or edge profile turned about an axis,
**Form Loft** for closed sketch or edge sections joined in their order,
**Form Sweep** for a sketch or edge profile carried along a path,
or **Form Surface** for an existing CAD face. The
primitive selector offers Box, Cylinder, Quadball, Sphere, Pipe, Plane, Torus
and Tube.

The Edit Form panel opens with the primitive controls expanded. Enable
**Compact Form editor** in Design preferences to put selection and transforms
first and focus the panel on the active tool. In that layout, open **Primitive**
to replace the starting shape, **Primitive dimensions** to set its dimensions
and segments, or **CAD diagnostics** to run a CAD check or the cage check.

1. Choose the primitive's dimensions and segment counts before sculpting.
   Primitive settings lock after sculpting; the transform tools remain available.
2. Use the All, Points, Edges or Faces selection filter. Ctrl-click toggles
   an element; Shift-click extends a range through connected elements.
   Clicking a filter button clears the selection and custom pivot. Enable
   **Keep selection when changing Form filters** in Design preferences to keep
   both. The selection summary counts selected points, edges, faces and whole
   surfaces independently of the filter.
   Double-click an edge to select its continuous loop. Connected and edge-loop
   selection are also available in the panel, under **More**, with these
   steps in the **Selection** group below them. They change only the
   selection, kind by kind, and like every other selection they don't add the
   mirrored elements of a symmetric Form:
   - **Select edge ring** adds, for each selected edge, the edge across each
     four-sided face, in both directions, until a face with another number of
     sides, an open border, an edge shared by three faces, or back at the start.
   - **Select next** continues the loop or ring you are picking by one step.
     It goes on from the last picked element, away from its one selected
     neighbour: for two edges where one goes straight on from the other
     through their shared point (not another side of the same face), along
     their edge loop; for two edges across a four-sided face, along their ring;
     for two points joined by an edge, to the next point of that edge's loop;
     for two faces sharing an edge, to the next face across the four-sided
     face. A loop of points or edges stops at a star point, a T or a border; a
     ring or a loop of faces stops at a face with another number of sides, a
     border or an edge shared by three faces, and goes on past a star point.
     Any step stops at an element already selected, and says so whenever it
     stops.
   - **Grow selection** adds one layer of neighbours: the points joined by an
     edge to a selected point, the edges that share a point with a selected
     edge, and the faces that share an edge with a selected face (a face that
     only touches at a corner is not a neighbour, nor is one across an edge
     three faces share, as for **Select connected**).
   - **Shrink selection** takes that layer off again: it deselects each selected
     point, edge or face that has a neighbour of its kind, by the same rule,
     outside the selection. Elements that can't be picked, such as a Form
     Surface's fixed rim points, don't count as neighbours.
   - **Invert selection** selects, for each kind in the selection, the other
     elements of that kind that can be picked in the open Form. As **Invert
     Selection** elsewhere, it needs a selection to invert. While no face of
     the Form can be picked, as while a Form Surface is still being fitted,
     picked faces stay as they are. A key
     assigned to **Invert Selection** in the keyboard shortcuts runs it while a
     Form is open.
   On desktop, drag from empty space for a selection window, or enable Lasso
   for a freehand boundary. Shift adds; Ctrl+Shift toggles the region result.
   Window selection requires the complete element inside the boundary;
   crossing selection takes intersecting elements. Hidden elements are excluded.
3. Pull the selection directly or use the Move/Rotate and Scale handles.
   The transform mode buttons are next to the selection filters.
   Global, View and Selection orientations, numeric transforms and a custom
   pivot are available. Selection orientation uses the current fitted Form
   charts. For a group, the last directly picked member sets the axes.
   Pick a member to set the axes after a bulk selection. A face uses the U tangent at its logical
   centre. An edge uses its directed tangent at the middle of its logical
   parameter, and a point uses its first qualifying outgoing edge tangent.
   Edge and point normals combine the incident chart normals. Form Surface
   uses the directed native guide tangent and agreed chart normals. A Surface
   cell needs one owned native face with a certified convex UV boundary.
   Whole unpartitioned Surfaces, merged faces and singular or conflicting
   charts may have no Selection orientation. The axes stay fixed until the
   drag ends.
   Shift-drag a face or free boundary edge to extrude. On the gizmo, Shift
   chooses that until the pointer leaves where it pressed; after that the drag
   stays the move or scale it began as, also while a snap still holds it in place.
   On a refined Form, the cap keeps its face identity and the new walls can
   be refined. A mirrored face moves with its partner. If they share a seam,
   the drag follows the mirror plane to keep the seam joined.
   Enable **Soft selection** to influence nearby connected points with a radius
   and falloff. Pinned source rims remain fixed. On a Form with an extruded trim
   wall, soft selection works while its influence stays clear of the wall's two
   outer rim handles. **Snap translations** quantises
   movement in the gesture's axis or plane; its increment is frozen until release.
   **Snap to points** lands a moving point exactly on another point once the
   pointer brings the two within a few pixels: another point of the Form, a
   corner, edge middle or centre of a shown body (the points Move and Measure
   offer), or a point of a shown sketch, on every shown copy of its component
   and only on curves the view draws (not hidden construction or projected
   geometry). The point it landed on is marked as a
   snap point. The point that lands is the one shown on the surface; its cage
   point moves as far as the surface needs. With **Edit** set to **Cage**, the
   dragged cage point itself lands, on another cage point or on the bodies and
   sketches. It applies to drags in the view
   plane and to the gizmo's centre ball, and a point in reach wins over Snap
   translations; arrows, plane squares and Shift extrusion keep their step
   snapping. The moving points are those that take the whole move and land
   where they are pulled (not frozen points, the fixed rim handles of a Form
   Surface, points on a mirror plane, or a point moved together with its mirror
   image) and, unless the gizmo turns about a custom pivot or the Form is
   symmetric or a frozen point or fixed rim handle is selected, the middle of
   the selection; every such point is tried, however large the selection.
   The Form's points the move carries along are no targets: the moved points
   and, except in Cage, those sharing a face with one (two faces out with a
   Match, in Cage too), and on a
   refined Form, whose coarser levels spread a move further, none of its points.
   **Snap scale** scales in whole steps of its increment (0.1 by default) from 1,
   along each scaled axis or uniformly with the centre handle; an axis that is not
   scaled stays at 1, and a factor that would step to zero or below takes the
   smallest positive step. Its increment is frozen until release too. All three
   are off by default.
   The configured manipulator bypass modifier temporarily disables snapping.
   The numeric **Extrude Faces** and **Extrude Edges** actions use the same
   evaluated cap or rim displacement as Shift-drag. Each accepted action creates
   one Undo step; a failed action preserves the source, selection and pivot.
   The viewport readout shows the submitted move, angle or scale request, with
   separate pending, accepted and CAD-fitting states. Symmetry, pinned points
   and soft selection can make point motion differ from the request. Disable
   **Show Form transform values while dragging** in Design preferences to hide it.
   Desktop drags on refined forms process the latest transform target in the
   background. Release accepts the final target and Escape cancels the gesture.
   Set **Edit** to **Cage**, under the Selection filter, to work on the control cage
   beside the surface, as in the T-spline Surface editor. Its points, lines and
   faces can be hovered, clicked, Shift- or Ctrl-clicked and dragged, and the
   surface follows. Points and lines behind the Form are drawn fainter. A
   click takes one of those only where no nearer part is, or with the Points or
   Edges filter. A box or lasso takes the cage points inside it, on both sides
   of the Form; with the Edges or Faces filter it takes those. The selection stays when you change between
   Surface and Cage; a custom pivot is cleared.
   The handles, numeric transforms, soft selection, snapping, symmetry, frozen
   points and Undo work the same way. A dragged control point goes exactly where
   it is put, so the surface moves less than the pointer. Shift-drag extrudes by
   moving the new cage points by the drag. On a refined Form, the cage is the
   one at the finest level. In Edit Face it is the face's own control points.
   The insertion tools still pick on the surface. Cage is greyed out, with the
   reason on hover, on a Form Surface, whose points lie on the face already, and
   on a Form with a cap, a collapsed edge or an extruded trim wall, which no
   control point holds. The choice lasts for the session and is not saved in the design.
   With Edit on Cage, **Cage only**, under More → Display, draws the faces of the cage, flat,
   in place of the smooth surface, for a look at the cage's own shape while you work on it.
   The faces are drawn as they are picked, and what they hide counts as behind the Form.
   The surface's lines and the preview edges are not drawn, and a Join, Cut or Intersect
   preview waits. The surface is drawn instead while an insertion tool or a tool's options
   are open, or while a Shift-drag previews an extrusion, and with Edit on Surface. The choice
   stays through those, lasts for the session and is not saved in the design.
4. Use Insert Edge, Insert Point or Refine Selected Faces for local detail.
   In Insert Point, use Undo or Backspace to take back the last pick and continue the chain.
   The chain can turn corners on a Form without local refinement, dissolved seams or Match: after
   one edge, pick the edge beside it on the same face. That face becomes three four-sided faces,
   with a new point inside.
   Pick the first edge again to close the cut into a loop around one place. A chain with a corner
   has to close like that or run from one open border to another, because a face beside its end
   would get five sides. With mirror symmetry on, half a loop from the mirror plane back to it is
   enough. Such a chain splits the cage, as Insert Edge's **Whole edge loop** does on an unrefined
   Form: the surface moves slightly, and the cut lands nearer the middle of each edge than you
   click, by up to a sixth of the edge. The preview shows about where. A chain that only goes
   straight across faces refines them instead, lands where you click and may end anywhere. After
   that the Form has local refinement, so make the cuts with corners first.
   Insert Point needs circular symmetry off; on a circular Form its card has a button for that.
   The panel shows the active insertion tool's options until you cancel it.
   Tools with an Apply/Cancel preview stage their result before accepting it.
   Delete faces, Delete edges, Delete points, Dissolve edge and Spin edge act immediately and can be
   undone.
   Delete edges and Delete points take the selected edges and points out of the cage of a Form
   without local refinement or dissolved seams: the faces beside a deleted edge merge, the edges
   between selected points go too, and a point left with two edges is removed. Delete neighbouring
   loops by points one at a time, because the edges between the loops would go too. Deleting a
   whole loop that Insert Edge added gives back the faces from before the insert; every other point
   stays where it is. Every face that the deletion changes must end with four sides, and a closed
   ring keeps at least three loops; otherwise the tool says why and changes nothing.
   With symmetry on, the mirrored edges and points go too. The surface changes where points are
   removed; Dissolve edge only hides a seam and keeps every point.
   On a refined Form without dissolved seams, Delete edges and Delete points take out seams that
   Refine Selected Faces or Insert Edge added inside a face: the faces beside them merge back into
   one face, which must be a rectangle. A point that no face keeps as a corner goes, and a selected
   point must go. Unlike Dissolve edge, this gives back an ordinary face, which can be refined, cut
   with Insert Edge and extruded again. The surface keeps its exact shape: a point that was moved
   stays moved, and a crease on a deleted seam stays, but neither can be picked any more; refining
   the face the same way again gives them back. The Form still counts as refined afterwards; only
   Undo gives back the unrefined cage. Edges of the base cage, edges between extruded faces, edges
   beside a cap and Forms with an extruded trim wall are refused with the reason.
   With Insert Edge active, **Whole edge loop** previews a midpoint cut on the
   hovered face. Press **M** to switch between the face's U and V axes. On refined
   forms the loop can continue through aligned T-junctions and existing fine
   seams. Compatible mirrored strips insert together. Clicking accepts the
   preview as one transaction, and Undo restores the previous hierarchy.
   With **Whole edge loop** on, **Position** is **Middle** by default. Choose
   **At cursor** to insert the loop where you point: hover an edge, and the
   preview shows the loop that crosses it there. The position snaps to whole
   percent and to the exact middle, and a label at the cursor shows the
   percentage from the nearer end. Type a **Distance** such as `25 %` or `12 mm`
   to keep the position fixed from the end nearest the cursor. A percentage is
   a share of the edge's parameter, a length is measured along the edge; on a
   strongly bent edge 25 % can lie at about 21 % of the length.
   On a refined Form the loop's points land at the chosen place. The surface
   between them stays when the loop is in the middle, and otherwise moves
   slightly. An unrefined Form splits its cage edges at that percentage, which
   moves the surface: the loop lands where the preview shows it, often further
   from the end than the length you typed, and the label then shows both. When
   the length must hold, first refine all faces along the loop equally. Where
   they are refined to different depths, only some positions work; the panel
   says which, and the Form stays as it was. With mirror symmetry the mirrored
   loop is inserted in the same Undo step, on an unrefined Form too. On a
   refined Form an edge that crosses the mirror plane takes a loop only in its
   middle, and a loop whose mirrored loop cuts the same face in the other
   direction, as across a diagonal mirror plane, is refused.
   The browser does not compute the whole loop's preview, at either Position:
   there the click inserts the loop without one, and Undo takes it back.
5. Choose **Finish Form** to save the editable feature, or **Cancel Form**
   to discard the editing session. Edit the saved timeline feature to reopen it.
   When the body check refuses the CAD body, the Form is fitted once more at a
   fifth of the CAD tolerance, and that body is used if it passes.

The topology section includes Inset faces, Fill Hole, Erase and Fill, Bridge,
Collapse, Weld, Merge Edge, Unweld, Thicken, Bevel edge, creases and uniform subdivision. Fill Hole offers
Automatic, Single quad, Minimal quads and Reduced star on base cages. Single
quad requires a four-edge opening. On a refined Form, select a rim edge or
point and use Automatic to restore a deleted region and its sculpted detail.
Single quad restores one four-edge leaf. In the desktop app, choose **New cap**
to create a new surface on one four-sided opening. Apply keeps one Undo step,
and Cancel restores the previous Form and selection. An independent Form can
hold up to eight caps on disjoint rims. Each cap follows its rim and keeps one
selectable face ID when saved. In the desktop app, click a cap face or use box
or lasso selection. Capped Forms use exact CAD face picking automatically.
Edges and points can also be clicked. Move, rotate or scale a selected cap
with the dragger or numeric fields. Selection orientation follows the cap's
surface normal and parameter direction. Each edit drives the cap's rim and
rebuilds the cap; the whole cap is not constrained to move rigidly. Edits whose
CAD seams cannot be rebuilt are refused without changing the Form or its Undo
history. Dragging uses a background worker and keeps one Undo step.
To remove a cap, select only the cap face and
choose **Delete Faces** or press Delete. Undo restores the cap. Capping the
same rim again creates a new face ID. Browser cap-face transforms remain
unavailable; edits to their rim use a background worker when CAD validation
is required. Extrusion, Match and symmetry require a Form without a derived
cap. Bridge also requires a Form without retired cap faces. Scripts can use
`fill_mode: "new_cap"` or `tool: "delete_faces"` with the cap face ID in
`form.prototype.topology`.

**Slide edge** in the topology section moves selected cage edges across the
faces beside them without changing the cage: no face or point is added or
removed, point numbers stay, and a crease stays on its edge. Select one edge,
one connected path of edges or one closed loop (a double click on an edge
selects its loop). Each point of the selection slides along the one cage edge
that leaves it on the chosen side; an end of a path slides along the edge of
the face beside its last selected edge. **Amount** is a share such as `25 %`
or a length such as `3 mm`. A share moves every point by that part of its own
edge, so the slid edge keeps its proportions between its neighbours where the
edges differ in length. A length moves every point that far in a straight
line and may be at most 0.999999 of the shortest of those edges; a longer one
is refused with the longest length that slides. A negative amount
slides to the other side. The view marks the edges the points can slide
along; drag along one of them to set the share, from 0.1 % to 99 %. The
preview follows, and Apply is one Undo step.

With **Follow the curve of the cage** on, a point that has one cage edge on
the other side as well does not take the straight edge: it follows the curve
through the point behind it, itself and the point ahead, so an edge that
slides over a rounded cage keeps the cage's bulge instead of cutting the
corner. Three points on a line give that line. The surface still changes a
little, because a cage cannot keep its surface exactly when its points move.
A point slides straight where that curve would turn by more than 75 degrees,
at a sharp point, along a selected edge with a crease, and where nothing lies
behind it, as on an open rim.

With **Move control points** off, the points on the surface slide and
SolidCraft solves for the control points that put them there, 256 at once at
most, and fewer at a high display level. With it on, the control points slide
exactly; on an even cage the edge on the surface then moves about two thirds
as far, because its neighbours stay.

Slide edge is refused, and says which point or edge is in the way, when a
point has no single edge on that side: where the selection turns the corner
of one face, where several edges leave a point on that side (the outer side
of a selection that turns at a point, or a point where five or more edges
meet), and at an open rim toward the outside. The same selection may slide to
the other side: the loop around the end of a box slides onto its sides, not
onto the end face. It takes one path or loop at a time and no branches.
Frozen points and the rim of a Form Surface stay while the other points
slide, also when the slide would move every point of the Form; a selection of
frozen points only is refused. With
symmetry on the mirror image slides alike; edges that lie in the mirror plane
cannot leave it, and that slide is refused. A path that crosses the mirror
plane but is not its own mirror image can ask a point and its mirror partner
for places that are not mirror images, as when one ends the path and follows
the curve while the other lies within it and slides straight; that slide is
refused and names both points. Slide the whole mirrored path, or a path on one
side of the plane. A Form with local refinement or
dissolved seams is refused; slide before refining. Scripts use
`form.prototype.slide_edge` with `edges`, `fraction` or `distance`, `path`
(`curved` or `straight`) and `points` (`surface` or `control`); a positive
amount slides toward the face that has the first edge in the direction it is
given.

**Spin edge** changes the way the faces run without moving a point. It turns an edge
between two four-sided faces to the next pair of their six corners, for example to
let a line of edges follow a ridge, or to move a star point. Select one or more edges
and click the button:

- Each edge goes one step anticlockwise, as seen from the side the faces look to, and
  takes its crease along. The two points it leaves have one edge less, the two it
  reaches have one more.
- The edges stay selected. A second click turns them further, and the third brings
  them and the faces back.
- Two edges of one face cannot turn in one click. Select one of them, click, and then
  do the same with the other.
- An edge on the open border or beside a face without four sides cannot turn. Nor can
  an edge whose end lies inside the Form and has only three edges, because each of
  its points needs three.

With mirror symmetry the mirror image turns the other way in the same step, and an
edge that is its own mirror image, on the plane or across it, is refused. With circular
symmetry the turned copies turn the same way. An edge that shares a face with one of its
copies is refused too; turn symmetry off for those. Points keep their numbers, so frozen
points stay frozen, though the surface at them changes. Spin edge takes a Form without
local refinement, dissolved seams, Match or Form Surface. Each click is one Undo step.
Scripts use `form.prototype.topology` with `tool: "spin_edge"` and `edges`; the reply's
`spun_edges` tells where the edges went.

**Add face** builds one face between points the Form already has, to close a
gap or join two sheets. Click 3 points for a triangle or 4 for a quad, in order
around the new face. Lines join them in that order, and once three are
picked the preview shows the face. Click a picked point again to drop it, or
press Backspace or the Undo key or choose **Take back last point** to take back
the last one. The face runs the way the faces beside it do, whichever way round
its points were clicked. It must share at least one edge with the Form. It is
refused, with the reason, where its points lie on one line, where it would give
an edge a third face, lie on a face that is there already or fold back over one
(two of its sides on the same face), touch the Form at a point without sharing
an edge there, or run with one neighbour and against another (its points not
picked in order around it, or neighbours that face opposite ways). With
symmetry on, its mirror image, or
with circular symmetry its turned copies, are added in the same step; a face
that is its own mirror image is added once, and when a copy cannot be added
the whole edit is refused. Every point keeps its number, so frozen points stay
frozen, though the surface at them changes. Add face takes a Form without local
refinement, dissolved seams, Match or Form Surface. Apply keeps one Undo step.
Scripts use `form.prototype.topology` with `tool: "add_face"` and the points,
in order, as `vertices`.

**Inset faces** puts a border of four-sided faces inside the selected faces, so that
a smaller area stays in the middle: the place for a port, a boss or an opening, or a
start for Extrude faces. **Width** goes in along the cage edges, as a share of them
(25 % by default) or as a length such as `3 mm`.

- Selected faces that share an edge are one area and get one border around them all.
  With **Each face on its own** every face gets its own border.
- The selected faces keep their numbers and become the smaller ones in the middle.
  No point of the Form moves; the border's faces and inner points are new.
- At a point of the outline the new point goes along the cage edge that leads
  inwards, the middle one of several. At a corner it goes into the face there, the
  width in from both sides. Where the outline turns outwards, between two edges
  that lead inwards, it goes along the creased one, or into the face between them.
  The Form's open boundary counts as outline too.
- The width must leave room: less than the whole cage edge, or half of it where
  two new points move toward each other. The message names the limit. Just below it
  a face can still fold over where three, five or more edges meet.
- Creases on the outline stay there. A crease that crosses it runs on over the
  border.

With symmetry on, the mirror image or the turned copies of the selected faces are
inset too. Inset faces takes a Form without local refinement, dissolved seams, Match
or Form Surface. Apply keeps one Undo step. Scripts use `form.prototype.topology` with
`tool: "inset_faces"`, `faces`, `distance` in mm or `fraction` for a share, and
`each`.

Bridge joins two openings of one Form with rows of four-sided faces. Select
an edge or a point on each opening. **Segments** (1 to 64) is the number of
rows across the gap. One row adds no points. Each further row adds a ring
with as many points as the opening that has fewer. A ring point lies on a
curve from a point of one opening to its partner on the other. The curve
leaves each opening in the direction in which the Form's faces reach it, so
several rows carry both shapes on across the gap instead of joining them by
straight lines. Where no face edge gives that direction, that end leaves
along the straight line. The rings sit at equal parameter steps along each
curve, which makes the rows about equally wide.

**Blend** (0 to 1, 1 by default) sets how far the curves follow the faces. 0
puts the rings on straight lines between the openings. Lower it where the
curve has no room: an opening in a wall, bridged square to the wall, is
left along the wall towards the middle of the opening, so at blend 1 the
rings there are narrower than the opening, by up to 15 % of the strand's
length on each side for one such opening, and by up to 25 % in the middle
when both openings are of this kind. Two such openings that face each other across a gap of
more than about four times their half width make the middle ring cross
itself; the preview shows it, and Bridge does not refuse it.

The two openings may have different numbers of points when both numbers are
even or both are odd. The extra points are spread evenly around the opening
that has more: some faces there take two of its edges and one point of the
other side, and every face still has four sides. With several rows these
faces lie in the row beside the larger opening. An even and an odd number
are refused, because one face would need three sides; add or delete a point
first.

**Twist** turns the pairing by whole points. 0 pairs the points so that the
total distance between partners is smallest. 1 moves every pair one point on
around the openings, -1 the other way; the positive direction is the one the
faces run around the opening that holds the lowest point number. Bridge
cannot reverse the direction in which the two openings are paired, because
the faces' orientation fixes it.

**Join: Picked edges** joins only the selected edges, not the whole openings they
lie on: the end of one strip to another, or the two sides of a notch. Select two
separate runs of edges on the open boundary, on one opening or on two. Their numbers
of edges are both even or both odd. The direction of the faces gives the pairing, so
there is no Twist, and two pieces that face opposite ways are refused. At the end of
a run the new faces go straight on from the boundary beside it. To close a notch, use
one segment: with more, the new points lie beside the bottom of the notch and leave a
slit there. With symmetry on, select the edges of one side and the copies are bridged
too; a bridge from a run to its own mirror image stays one. A bridge that lies across
the mirror plane needs a pairing that is its own mirror image: the same number of edges
on both sides always has one, three edges to one has none. A bridge beside the plane
whose new points would swing over it is refused; lower **Blend** or use one segment.
This choice needs a Form without local refinement or dissolved seams. The tool starts with it where two or more
edges are selected and all lie on one opening. Scripts add `picked: true`.

Bridge keeps the points and creases of both openings, gives the new edges no
creases, leaves frozen points frozen and is one Undo step. Apply keeps it,
Cancel restores the Form. On a refined Form it first converts local
refinement into regular quads. Scripts pass `segments`, `offset` and `blend`
with `tool: "bridge"` in `form.prototype.topology`; without them Bridge
makes one row between the nearest points.

On a refined Form, select the faces of one four-sided interior region and
choose **Erase and Fill**. Apply replaces that region with a new cap over the
exposed rim in one Undo step. Other openings and caps keep their state.
Cancel restores the original faces and selection. The underlying subdivision controls remain in
the evaluator to preserve the surrounding skin. This operation takes a single
region on an independent Form without symmetry, extrusion or a trim wall.

To **Collapse** a refined boundary side in the desktop editor, select both
free endpoints of one planar leaf side. The midpoint stays on the fitted
source. The new edges and triangular face use the original chart. The
opposite edge and neighboring leaves keep their identities and sculpted
detail. Preview, Apply and Cancel use the normal Form tool controls.
The first refined Collapse supports one triangular trim per Form. Both
endpoints must be exclusive to the same quad and its opposite edge must
retain one uncut neighbor. Subsequent edits must preserve the exact planar
trim. The original endpoint handles and ordinal face aliases are retired.

**Bevel edge** lays a narrow band of faces along the selected edges, so that
the surface turns there in a tight round of a size you set, where a crease
would leave a sharp kink. Select the edges (a double click selects a loop),
choose **Bevel edge** in the topology section and set the **Width**. The band
is two faces wide: a new edge runs beside each selected edge on either side,
at the width from it, measured square to the edge along the cage, and the
selected edge stays as the middle of the band. Every point of the Form keeps
its place and its number. The new points stand on the edges that cross the
selected ones, and on the open boundary where a chain ends there. Where a new
point lies between two selected edges that it does not leave at the same
angle, the width holds for their mean. Apply is one Undo step; scripts use
`form.prototype.topology` with `tool: "bevel_edges"`, `edges` and the width in
mm as `distance`.

A narrower band gives a tighter round. Along a square edge whose neighbouring
rows of points are 10 mm away, the surface passes the cage edge 1.67 mm inside
it on each side, a sixth of those 10 mm. With a band of 3 mm it passes 0.5 mm
inside, a sixth of the width, and each side is flat again 3.67 mm from the
edge: (4 x width + the distance to the next row) / 6. The panel starts with a
fiftieth of the Form's size.

A chain that reaches the open boundary ends square on it, and a closed loop
has no ends. A chain that ends inside the Form closes in a point: its last
edge becomes one four-sided face between the end point and the band, which
leaves a point with five edges at the end and one with three edges beside it.
Such a chain needs at least three edges, or it ends on the open boundary or
meets other selected edges at its other end. Where selected edges meet in a
corner or branch, each fan of faces between two of them gets one new point; in
a single face between two selected edges it lies inside that face. Where three
or more selected edges meet inside the Form, as at the corner of a box, each
of them also gets a new point on it, beside the point where they meet, and one
small face for each fan closes the corner. The corner is then as tight as the
edges: with every edge of a box selected, the result is the box with a row of
points beside every face, and the surface passes each corner a quarter of the
width inside it. Every new face has four sides.

A crease on a beveled edge is removed, because the band takes its place. A
crease on another edge that meets the band stays and still reaches the beveled
point; where three or more beveled edges meet, it ends at the band. Sharp
points stay sharp. Frozen points stay where they are and stay
frozen, and the new points are not frozen. With symmetry on, the mirrored or
turned copies of the selected edges get the same band. Bevel edge works on a
Form without local refinement or dissolved seams. It says why and changes
nothing when a selected edge lies on the open boundary, when a chain is too
short to end inside the Form, or when the band does not fit between the
neighbouring edges; that message names the largest width that fits. The check
is that every edge of the faces beside the band, and every line across such a
face from one corner to another, keeps its direction; on faces that are far
from flat or square the band can still fold, which the preview shows.

**Merge Edge** makes two open rims one, so that the surface runs across where
they met. A rim here is a whole opening or a stretch of one. Select open edges
with the Edges filter and choose **Merge Edge** in the topology section:

- Edges in two separate runs merge with each other, on one piece of the cage or
  on two. Ctrl-click adds the edges of the second run; Shift-click would take
  every edge between the two runs as well.
- Edges in one run merge with another standalone Form, chosen under **Merge
  with**. The tool takes the nearest stretch of that Form's open rims that has as
  many edges, so place the other Form where it belongs first. The whole other
  Form joins the edited one, and Finish replaces it with the joined result, as
  for Weld: a fin or a canopy shaped on its own becomes part of the fuselage's
  cage. It joins as it is shown: a Form Extrude that follows its sketch joins
  with the shape the sketch gives it now. A Form with a matched opening is
  offered when the run is a whole opening with as many edges: the two are joined
  and the match goes with the opening. A merge that would leave the matched
  opening open is refused. A Form Surface is not offered: it reshapes a face of
  its support and has no body of its own.
- A run around the tip of a notch or a slit can instead merge with its own
  other half, which zips the notch shut from its tip. **Merge with** offers
  **Its other half** for an even number of edges whose middle point has three
  or more faces around it. It is never chosen for you: with no other
  Form the list starts on **Not chosen**. Two edges on a straight part of the
  outline are no notch, and the choice is not offered there.

The points pair one to one in order along the rims, so both rims need the same
number of edges, and a whole opening merges only with a whole opening. Where the
numbers differ the tool says so and changes nothing: insert or delete edges
until they agree, or use Bridge, which builds new faces between two openings.
Each pair becomes one point, midway or on either rim (**Merged points**). Where
both edges or both points of a pair are creased, the sharper crease stays. Rims
of one connected piece pair as a seam closes, in opposite directions along the
rim. Rims of separate pieces pair the way that brings their points closest, and
the second piece is turned over when its faces look the other way. Where two
pairings are exactly as near, the one that turns nothing over is taken. A merge
that would leave a face without a side, an edge with three faces, two faces on
the same corners or a surface that touches itself in one point is refused and
says which points are in the way. So is a merge that would put a merged point
exactly where a neighbouring point lies, which would leave the edge between
them without length: move one of the points first, or keep the merged points on
one of the rims. A merge that would bring all corners of a face onto one line
is refused as well, because the face would have no area; that can happen when
the merged points are kept on one rim and the faces of the other have to follow
them there. A refusal numbers the points as they are before the merge, and
a merged pair goes by its point on the first rim. Apply is one Undo step, and
the panel tells how many points merged and the largest gap it closed.

With symmetry on, the merge is repeated for the mirrored or turned copies of
the two rims, and a merge with another Form is refused unless the joined cage
keeps the symmetry. Merge Edge needs a base cage and is not available on a Form
Surface or a Form with a matched opening. Scripts use
`form.prototype.merge_edge` with `first`, `second` or `other`, and `keep`; with
`other` they can name the second rim in that Form's point numbers.

In the Form editor, **Thicken** duplicates an open base cage and joins the two
skins at their rims. **Thickness** is the wall measured on the subdivision
surface: at every control point off the rims the copy lies that far from the
sheet, also where it is curved. In between it is within about 1 % on an evenly
divided cylinder or sphere, and farther off on a coarse cage.

On a fully sharp crease, also where it meets the rim, the copy lies that far
from both sides, so a flat side stays flat. The wall is not exact:

- where the two sides of a sharp crease fold by more than 120°: the copy's
  crease stays at twice the thickness, so the wall is thinner there;
- on the inside of a sharp fold whose faces are narrow: the copy's crease steps
  at most three quarters of their width along them, but never moves by less
  than the thickness, so the wall is thinner there. From a thickness of about
  the width of the faces beside the crease at a fold of 90°, and four fifths of
  it at 120°, the wall there is farther off the thickness than with each control
  moved along its cage normal, and a little beyond that the copy folds over
  itself;
- where sharp edges part the faces round a point into three or more sides, as
  at a corner of three: the point moves along the mean normal of its faces;
- across a tight semi-sharp crease: it is rounded, and the copy follows its
  normal;
- where the surface folds beside a point, as beside a rim corner or the end
  of a sharp crease dragged far in: the point moves as it would on the cage,
  along the normal of its faces there or, on a sharp crease, along the mitre of
  the cage's two sides;
- anywhere in a Form that also holds a closed box of one face a side: no copy of
  that box holds the thickness at every corner, so Thicken keeps the controls
  that come closest, and the rest of the Form is close, not exact.

With **Sharp rims** off, existing rim creases keep their sharpness on both
skins and the wall is thinner at the rim; on, every rim edge is fully sharp on
both skins and the wall holds there too. Where a crease of the sheet meets a
rim creased on both sides of it, the wall's edge to the copy is as sharp as
the softest of the three, and at a sharp rim point as sharp as that point, so
the wall folds where the sheet does. Use **Reverse** to move the copy to the
other side.

To offset the fitted CAD surface by a specified distance, finish the open Form
and apply **Surface Thicken** to the fitted sheet. A negative thickness reverses the offset. The
result is a separate timeline feature and the Form stays editable. Symmetric
thickness grows half the distance on each side. For a coplanar Form with
spline boundaries, SolidCraft joins two exact skins with walls swept from
those boundary curves. When the direct construction on a curved refined Form
fails validation, SolidCraft joins two half-thickness walls and verifies that
both offset skins survive. The feature keeps its chosen construction when the
source changes, and refuses offsets that fold or produce an invalid solid.
The alignment section provides directed or best-fit Flatten and Straighten.
These tools can act on control points or points on the evaluated Form. Some
topology operations require a base cage; unsupported inputs leave the accepted
source intact.

**Pull…** in the same section moves Form points onto a CAD body, so a cowling
hugs a motor, a canopy a fuselage or a fairing a wing root. Choose the **Target
body**; **Pick faces** limits the target to the faces you click (click again to
drop one), otherwise every face of the body counts. The points selected when
the tool opened are pulled; with none selected every point of the Form is.
With symmetry on, of each partner group only the point nearest the target is
pulled, and its partners follow; a point on the mirror plane stays on it and
goes as far towards its place as the plane lets it (where that is nowhere, it
stays where it is and is reported). Each point moves to the nearest point of the
target, measured on its exact faces, or with a **Direction** (the Form's normal
at the point, or X, Y or Z) along that line, either way, to the nearest place
it crosses the target; a picked face counts only where no other face of the
body lies in front of it on that line, otherwise the point stays. By default
the points on the evaluated Form land on the target, through the same inverse
solve a surface drag uses; **Pull control points** (the Align points section's
choice, as for Flatten and Straighten) moves the cage points instead, and the
Form then lies inside them.

A positive **Offset** keeps the Form that far outside the target's material,
for a wall thickness or a clearance; a negative offset puts it inside, at least
that deep. The offset is the measured distance from the whole body, at edges and
in corners too: off a convex edge a point keeps the offset from the edge (the
rounded offset), next to a concave edge or in an inner corner it moves on until
it is the offset from every face. A point with no place at the offset (a gap
narrower than twice the offset, a line that runs along a face nearer than the
offset, a place that lies behind a thin wall of the body) stays where it is and
is reported. A surface body (open sheets) has no
inside: each point keeps its own side of the sheet, and a negative offset is
refused. Where the sheet folds back, a point between two of its walls stays
between them: if the offset has no room there, the point stays where it is and
is reported, and is not put behind the other wall. The points on the fixed rim
of a Form Surface are not pulled; they are reported as staying, and a pull of
rim points alone is refused. Frozen points, and with symmetry on their partners,
which are frozen with them, are not pulled either: they are reported with the
reason `frozen`, and a pull of frozen points alone is refused; unfreeze them to
pull them. Freezing holds the control point: with surface points pulled, the
surface through a frozen point still follows its pulled neighbours. On a refined
Form a frozen finer point that a pulled coarser point would carry along stays
where it is, as in any edit.

**Between the points.** The panel says whether the evaluated Form keeps the
offset over the whole part the pull moves (the faces around the moved points and
the next ring, symmetry partners included), and on a line of its own whether the
rest of the Form does:

- **Kept** is a proof for every point of that part, not a sample. With a
  positive offset no point is nearer the target than the offset less 0.005 mm.
  Without an offset the Form may touch the target and nowhere cuts deeper than
  0.005 mm into it. With a negative offset every point is inside, at least the
  offset less 0.005 mm deep. A pin or ridge of any width is seen.
- **Not kept** means a place was measured that misses the offset; the view marks
  it.
- **Not proved** means neither: the work limit was reached, or the target does
  not allow a proof (a face without an exact enclosure, a face without a
  boundary as an imported whole sphere can have, edges with a tolerance coarser
  than the offset needs). Take it for not kept.

With **Keep the offset between points** (on by default) the pulled points move
further out, along their lines or straight away from the target, where the Form
between them does not keep the offset (further in for a negative offset): by the
smallest amounts found, each at most 5 mm or twice the offset, where that is
more. The Form with the raised points is judged again. If it is then still
measured to miss the offset, no point is raised and the panel says so; refine
the Form there, or pull more points. Raises that leave the offset unproved stay,
and the panel says **Not proved**, never Kept. A point that would land farther
than the **Reach** from where it is stays where it is; a raise comes on top of
the Reach. Apply keeps one Undo step. A surface pull moves at most 256 points at once, symmetry partners
included; pull control points, or fewer at once, for more.

What is proved is the evaluated Form. The CAD body made from it by Finish can be
nearer by the CAD tolerance on top, and a kept offset does not promise that
Finish succeeds.

Scripts use `form.prototype.pull` with `body`, optional `faces` (face indices
of that body), `vertices` (Form point ids; all when omitted, an empty list is
refused, as for `faces`), `points` (`surface` or `control`), `offset` in mm,
`direction` (`"normal"` or a vector `[x, y, z]`), `max_distance` in mm and
`clearance` (`true` by default: raise the points where the Form between them
does not keep the offset). The reply's `pull`, also part of the reply of
`form.prototype.tool.preview`, lists the pulled `vertices`, where they ended
(`points`), how many were `pulled` and `skipped`, each skipped point with its
reason in `skipped_points` (`out_of_reach`, `occluded`, `no_crossing`,
`no_direction`, `touching`, `unclassified`, `unmeasured`, `no_normal`,
`across_sheet` for a place behind another wall of a surface body,
`mirror_plane` for a point of the mirror plane whose place is straight off the
plane,
`locked` for the fixed rim of a Form Surface, `frozen` for a frozen point, or
`offset_unreachable` with the
nearest `distance` reached, and without one where the point's way passes through
the target before it comes to the offset), the `largest_move`,
the measured signed `distance` of the pulled points from the target (smallest
and largest), and `clearance`, with `clearance` off as well:

| Field | Meaning |
| --- | --- |
| `verdict` | `kept`, `broken`, `unproven` or `not_measured`, for the part the pull moves |
| `reached` | `true` only for `kept` |
| `reason` | why it is `unproven` (`work_limit`, `target_surface`, `target_tolerance`, `side`, `failed`) or `not_measured` (`form_kind`, `sheet`) |
| `minimum`, `at` | of the places measured the one that keeps the offset least: its signed distance and where it is. The Form can be a little lower between the places measured; what holds for all of it is `offset` less `tolerance`, when `kept` |
| `raised`, `largest_raise`, `rounds` | how many points were raised, the most any was, and how often the search looked at the Form |
| `looks` | the work of all of this together, the search for raises included, in looks at a piece or a point of the Form. A pull has 1 048 576; the pulled part, the search, the pulled part with the raises and the rest each take at most half of what is left, and one that needs more is `unproven` with `work_limit` |
| `tried` | only when the raises were dropped, because the Form with them was still measured to miss the offset (or a raise would have passed a surface body): the `minimum` it came to and its `largest_raise` |
| `rest` | `verdict`, `reached`, `reason`, `minimum` and `at` for the rest of the Form; `null` when the pull moves all of it |

A missing target, a mesh body, and a pull where no point can be placed are
refused without changing the Form.

**Smooth** in the same section takes bumps and uneven spacing out of the
selected points, or out of every point when none is selected. The mode
**Smooth** steps each point toward the average of the points it shares a cage
edge with; repeated, it shrinks a curved region. The mode **Even out** takes
only the part of that step that lies along the cage, which evens the spacing
and keeps the shape approximately. **Strength** (above 0, at most 1) is the
share of each step a point takes, and **Iterations** (1 to 100) repeats the
step. At strength 1 the finest ripple only flips over at each step; a lower
strength with several iterations settles it. Smooth is refused when no point
would move. Apply is one Undo step; scripts use `form.prototype.smooth`.

In both modes a point on an open rim or on a crease slides only along it,
toward the middle of its two neighbours there, on the straight edges between
the points as they are when Smooth starts. So a straight rim stays straight
and a bump of the rim cannot grow. A round rim with unevenly spaced points
loses a little size, because its points slide on those straight edges; evenly
spaced it does not move. Where a rim or crease turns by more than 75 degrees
it has a corner, and the point there stays, like the corners of a rectangular
hole. Sheet corners, crease ends, points where creases meet, sharp points,
frozen points and the rim of a Form Surface stay too; the points beside a
frozen point take it into their average where it is. The rim of a capped
opening is a rim, and the cap follows it. With soft selection on, the points it
reaches move by their weights, 256 points at most. With symmetry on, the mirror
image of each point moves with it.

**Move control points** is on when Smooth opens, whatever the section has.
With it off the surface points move, and SolidCraft solves for the control
points that put them there: 256 at once at most, and fewer at a high display
level. The same holds for all points of a refined Form. A refusal says how
many points would move. A solved edit changes only the control points of the
points that Smooth moves. The others keep their control values, not always
their place: the surface beside a moved surface point follows it, and on a
refined Form the control points beside a moved one go part of the way with it,
finer ones most.

On a refined Form each control point steps toward the control points of its
own level, at the positions shown, and every edit is a solved one with the
limit above. A control point stays where its level shows another rim or crease
than the Form has. A crease that has faded on the refined Form still guides
the control points of its own level. Where a rim has control points of two
levels, each level slides on its own line and ignores the other: the rim there
can bend a little, and a point that slides far can pass a neighbour of the
other level, selected or not. A refined Form
shows the corner of a sheet inside its control point, and so do surface
points. The rim points beside the corner therefore step toward even spacing on
show, and with more iterations their neighbours follow: a flat, even sheet
stays exactly as it is only unrefined and with control points.

**Interpolate** in the same section moves the control points of the selected
points, or every control point when none is selected, until the surface passes
through where they are now. A Form's surface lies inside its cage (the Display
section's **Control cage** shows it): a corner of a box Form of 12 mm stands
6 mm out along each axis, and the surface under it reaches 3 mm. So a cage
traced from reference points, as for a laminate mold, gives a surface that
misses them. Interpolate keeps the places and moves the cage: the box cage
grows to 24 mm, and its surface passes through the eight places the corners
had. Control points that are not selected stay where they are, and the surface
beside them follows the points that moved.

The panel previews the result and tells how many points the surface now passes
through, how many control points moved and how far, how far the surface was off
before, and the largest deviation that remains. A result that would leave more
than 0.000001 mm at a point is refused, so what Apply keeps passes through the
points. Apply is one Undo step. Scripts use `form.prototype.interpolate`; the
`interpolate` of its reply holds the same numbers.

Frozen points stay, and the surface is not solved for them: the result counts
them. The two rim points of a derived trim wall can be selected, but they are
no control points of the surface: the Form works them out from the trimmed
edge and the wall's offset. Interpolate leaves them out and solves for the
other selected points, and the rim follows its edge as it always does, without
being counted among the points that moved. With
only frozen points or only such rim points selected there is nothing to solve,
and Interpolate is refused: "nothing to interpolate: the points are frozen, or
the Form derives them". With symmetry on, the partners of the given points
move with them. Rims,
creases and sharp points are solved as the Form shows them: a point on an open
rim or a full crease comes to lie on that curve, and a sharp point lies on the
surface already. Interpolate is refused when the surface passes through the
given points already, as it does through every point of a flat, even sheet
but its four corners. Run again, it takes the points as they are then, so the
cage grows once more.

An unrefined Form takes any number of points. A refined Form is solved as
surface points are, 256 points at once at most and fewer at a high display
level; a refusal says how many points would move. There too only the selected
control points move. A control point of a coarser level moves at its own
level, and the control points beside it would go part of the way with it, as
they do after a solved edit of Smooth. Interpolate puts each of those that is
not selected back where it was, frozen or not, and solves with them there.
Where the points beside it are control points, only the point itself moves;
where they are not (beside faces that are not refined) they follow it as in a
drag. Beside a control point that is put back, the surface keeps a small
unevenness: the points around it that are no control points went part of the
way, the control point itself did not. A Form Surface is drawn
through its guide points and needs no Interpolate. With Match on, detach it
first: Match keeps its rim on the support. Edit Face in Form mode shows the
control net of a CAD face, which is not the cage of a Form's surface, and
Interpolate is refused there.

Not every set of places has a cage. The eight corners of a box pushed out and
in by turns leave its surface where it is, so places that differ in that
pattern cannot all be met, and Interpolate says how much would remain. On a
box with one face a side, a single corner moved by d already has an eighth of
d in that pattern, so Interpolate without a selection is refused there: select
the points to move, or add an edge loop.

**Edit by Curve** in the same section shapes a chain of cage edges with a
curve: a sheer line, the outline of a canopy, a ring around a fuselage. Select
edges that join end to end without branching, an open run or a closed ring (a
double click on an edge selects its loop), and open **Edit by Curve…**. A
smooth curve appears through the chain with a few handles on it: 5 on an open
chain and 6 on a closed one, or one on each point where the chain has fewer.
Drag a handle in the view. It moves in the plane that faces the view through
the place it started from, so turn the view to choose the direction. The curve
follows, the preview moves each point of the chain by as much as the curve
moves at that point's place along it, and Apply is one Undo step. Nothing
moves before a handle is dragged: opening the tool and applying it leaves the
Form as it is. **Handles** takes 2 to 16 on an open chain and 3 to 16 on a
closed one, at most one for each point. Another count, **Move control points**
or **Reset curve** starts again from the fitted curve.

The curve passes through its handles. On an open chain it is the natural
cubic spline, which has no curvature at its two ends and bends as little as a
curve through the handles can (a straight line through 2 handles); on a
closed chain it is the closed cubic spline. Each point of the chain has its
place on the curve, which is its share of the chain's length along the
straight edges between the points as they are when the tool opens. The
handles start on points of the chain spread evenly by count, on an open chain
the two ends among them and the others alike from both ends (a lone middle
handle between two points takes the earlier one), and are placed so that the
curve comes as close to all points of the chain as it can. With one handle on
each point the curve passes through every point. With fewer it passes beside
some of them, and each point keeps its offset from the curve: it moves by as
much as the curve has moved at its place since the curve was fitted. A dragged
handle takes its own point with it all the way, the points up to the next
handles by less, and the points beyond those a little the other way, as a
spline does. In a row of five evenly spaced points under four handles, lifting
the second handle by 16 mm lifts the middle point by 11 mm. In a row of nine
under five handles, lifting the middle handle by 56 mm lifts the points beside
it by 34 mm and lowers the points in the two outer spans by 9 mm.

**Put the points on the curve** (off when the tool opens) moves each point
onto the curve at its place along it, and so evens the chain out, before any
handle is dragged too. A straight chain keeps its line and its spacing. A row
that zigzags between 0 and 1 mm under 2 handles becomes level at 0.4 mm, and
16 points on a circle of radius 20 mm under 8 handles move by 0.012 mm at
most. With one handle on each point the two ways are the same. Points that
were put on a curve lie otherwise along the chain than before, and the handles
are fitted anew each time the tool opens: putting the points on the curve once
more fits another curve to them and can move them a little further. Where the
handles are spread evenly along an evenly spaced chain (4 handles on a square
ring of 8 points), for example, it is the same curve again, which moves
nothing.

Frozen points and the rim of a Form Surface stay where they are, the panel
says how many, and a chain of nothing but such points is refused. So is a
chain over the upper rim of a trim wall, which moves only as a whole. Soft
selection takes no part. Freezing holds the control point: the surface through
a frozen point still follows the points moved beside it, and the panel says
so. In a row of five points of a flat sheet with the middle one frozen, lifting
the surface point beside it by 3.2 mm lifts the surface at the frozen point by
0.8 mm.

With symmetry on, the mirror image of each moved point follows it, so a chain
on one side of the plane shapes both sides, and a handle whose point lies on
the plane stays on the plane. Points of the chain on the plane stay on it,
also where the curve leaves it. A chain that is its own mirror image, a ring
around a fuselage or a run across the plane, has handles that lie alike on
both sides and are mirror images of each other: drag one and its mirror image
goes with it, the curve stays its own mirror image, and the points follow it
or go onto it exactly. For that the handles sit on mirrored points, on a ring
at its points on the plane where the usual places do not mirror, and two edges
of the chain that are mirror images of each other count with the same length,
their mean, so that mirrored points have mirrored places along the curve also
where they are mirror images only nearly. Where such a
chain has no point on the plane it takes an even number of handles: the tool
starts with 4 on an open one, and an odd count is refused in words. A chain
that holds partners of its own points without being its own mirror image (a
run across the plane that ends at different places on the two sides) is
refused: select the edges of one side, and the other side follows. A Form with
circular symmetry works alike. A ring around its axis takes the same handles
in every sector, as many as there are sectors or a multiple (it starts with 4
on four sectors, and a ring around more than 16 sectors is edited through the
edges of one), and the turned copies of a dragged handle go with it. A script
that gives mirrored handles places that are not mirror images gets them at
their mean.

With **Move control points** off, the section's setting when the tool opens,
the curve carries the surface points of the chain and SolidCraft solves for
the control points that put them there: 256 points at once at most, mirror
images included, fewer at a high display level, and likewise for every edit of
a refined Form. The refusal says how many points the chain has to move, and
how many with their symmetry partners. The curve is drawn through the points
it carries, so with control points it runs along the cage, not on the surface.

Scripts use `form.prototype.edit_curve` with `edges`, `points`, `on_curve`
(put the points on the curve; false when left out) and either `handles` (a
count: the fitted curve) or `positions` (a place for each handle). The
result's `edit_curve` lists the chain's `vertices` in order,
`closed`, the `handles`, the `stations` (which point of the chain each handle
started on), the drawn `curve` and the `held` points (the frozen and rim
points that the curve does not move; of a frozen point the control point
stays). The command changes
nothing, and makes no Undo step, when no point would move by more than
1e-9 mm. The places along the curve come from the chain as it is, so the tool
opened again on an edited chain fits a new curve to the new shape; it does not
bring the old handles back.

Crease edits on refined forms follow the selected logical edge or point into
the active refinement. The operation is available on forms without Match or a
derived trim wall.

If a saved Match or Form Surface support no longer resolves, normal Edit refuses
it without changing the source. The UI offers **Open retained source**; scripts
use `form.repair {"feature": id}` explicitly. The retained cage and sculpted
offsets remain visible with the source error, while editing and Finish stay
blocked. Choose **Reattach support** to stage a replacement with Apply/Cancel.
For Surface, choose the U/V swap/reverse correspondence explicitly; guide counts
stay fixed and offsets retain their lengths in the chosen logical grid frames.
A qualified Apply makes the repaired source editable; Undo restores the retained
unresolved state. Cancel leaves the saved feature unchanged. Recovery autosaves
retain that unresolved state and its history, never an unaccepted replacement.

Undo/Redo during editing acts on Form actions. A staged tool can be cancelled
without accepting its preview; finishing publishes the Form to document history.
Weld/unweld can stage companion Forms, which are published only when finishing.
Weld and Merge Edge take a saved Form as it is shown, with the shape its path,
profile or matched support gives it now. They take a Form with a matched opening
only where they close that opening, and refuse a Form Surface.
Once taken, its cage is part of the edited Form and no longer follows its
source or the position of its component.
Welding a saved Form transfers whole-body Move, Scale and Remove consumers to
the joined body. References to the consumed Form's faces, edges or vertices
need topology provenance that Weld does not yet retain. Finish refuses those
ambiguous references and keeps the document and editing session intact.
When autosave is enabled, recovery can reopen an unfinished Form with its
accepted edits, staged companion Forms and Finish settings. Apply a tool's
preview before relying on recovery to retain that change.

**Weld** joins rims of base cages. **Weld by → Openings** joins one opening of
this Form with an equal opening of another standalone Form. **Weld by →
Distance** joins every two points on open rims that lie at most the given
distance apart, at the point midway between them; points that chain through
such pairs join as one, at their centre. **Weld with** chooses the partners:
**This Form** welds the Form's own rims to each other, for example two pieces
that an Unweld kept in one Form or a seam that was pulled shut by hand; another
Form welds its rim points to this Form's rim points only. Points inside a
surface never join, and two points of one face never join each other. With
**This Form**, points selected before Weld opened limit it to those. The panel
tells how many points the preview welds into how many. Weld refuses, and leaves
the Form as it was, when no two points are that close, when a chain of close
points would join two points of one face or put a point where another point of
one of its faces already lies (set a smaller distance), and when the result
would not be a valid cage, as when two pieces would touch at a single point or
their faces run opposite ways round. Keep the distance smaller than the
spacing of the points along the rims; for a wider gap use Openings or Bridge.
Apply is one Undo step. For scripts, the
`within` parameter of `form.prototype.topology` (tool `weld`) and of
`form.prototype.weld` does the same, and the reply's `weld` gives `points` and
`into`.

To join two saved refined Forms, choose **Surface → Forms → Weld Refined
Forms**. Pick both bodies in the active component. Each must have one
coincident original opening. The preview checks the entire joined rim.
Apply creates one Weld in the timeline and keeps both source Forms editable.
The first body supplies the joined body's name. To separate the sources,
right-click the Weld in the timeline and choose **Remove Refined Form Weld**.

To split one closed independent refined Form, select a complete separating
seam or a face region whose boundary is the seam, then choose **Unweld**.
Preview shows two open pieces. Each keeps its subdivision controls,
sculpted detail and surviving face identities. Apply stages both pieces,
and Finish saves them at the same fit tolerance. Cancel discards the split.
Detached pieces exclude the sibling's material from selection and automatic
Fill Hole. Use **New cap** to close a qualifying rim. Refined Unweld is a
desktop tool and requires one complete native edge per logical seam side.

### Symmetry

**Symmetry** in the Edit Form panel turns on a mirror about the Form's own YZ,
XZ or XY plane when the cage is already mirror-symmetric about it. While it is
on, a moved point carries its partner, points on the plane stay on it, and a
mirrored face or free edge extrudes with its partner.

**Make symmetric…** sets up the mirror on a cage that is not symmetric yet,
about one of the Form's own planes, a named origin or construction plane, or a
planar CAD face picked in the view. Choose the side that keeps its shape
(**Positive side** is the side the plane's normal points to) or **Average of
both**. Points pair by the cage layout, not by distance, so a side that was
pulled far out still finds its counterpart. The other side becomes the mirror
image, points paired with themselves move onto the plane, creases follow, and
symmetry stays on through later edits, Finish and reopening. A point of the kept
side that strayed onto the plane or across it is put back beside its neighbours.
Both sides must have the same layout, and the plane must lie between them: when
it cuts into the kept side, move the plane or keep the other side. The symmetry
row shows a plane other than the Form's own three as **Other plane**.

**Make circular…** repeats the cage around an axis, for spinners, cowls and
hubs: edit one sector and the others follow. Choose one of the Form's own axes
or a construction axis, the number of **Sectors** (2 to 64), and what is kept:
the **Average of all sectors**, or the **Sector of the selected point**, the
one centred on the point selected when the tool opened. Points on the axis then
move only along it. A layout that does not repeat that many times is refused
with the counts that do fit: a cylinder's square end caps repeat two or four
times around, a tube with eight points around its ring two, four or eight times.
A cage of many hundred points is refused without those counts. A result that
would fold is refused too, as with an axis far off the middle: a face that
would face the other way than all of its copies did, with three or more sectors
an edge that would run across the axis, or a face the axis passes through that
is not its own copy. So is one in which points that belong around the axis
would meet their copies on it, with no neighbouring point to show where they
belong. Faces are not tested against each other, so copies that overlap
anywhere else are made as they are; the preview shows them before Apply. The
symmetry row shows **Circular** with the sector count; choose **Off** to turn
it off.

Both tools work on an unrefined Form without Match or Form Surface, and Apply is
one Undo step.

With symmetry on, the tools that change the layout take the copies of what is
picked along, in the same Undo step, or say why they cannot:

- **Insert Point**, with mirror symmetry, inserts the mirrored chain too. Where
  the chain and its mirror image cut the same edge, the point goes midway
  between the two places, as two moved partners meet midway: on an edge that
  crosses the mirror plane that is its middle, wherever it was picked. A chain
  that is its own mirror image, as one along the mirror plane, is inserted once.
  Circular symmetry refuses Insert Point.
- **Bridge** between two boundaries on one side of the mirror plane also bridges
  their mirror images, and between two boundaries of one sector those of every
  sector. A boundary and its own mirror image are joined across the plane, each
  point to its partner. Two boundaries on different sides of the plane that are
  not each other's image are refused: the bridge and its image would cross in
  the plane. Two boundaries that each are their own copy, as two openings
  across the mirror plane or around the axis, get the shortest bridge that is
  its own copy; when no such bridge exists, as between a square and one turned
  by 45 degrees, Bridge is refused. So is a bridge from a boundary that is its
  own copy to one that is not. Around an axis the copies of a bridge are not
  tested against each other: between boundaries far apart around the axis they
  can cross, so pick two of one sector.

  Segments, Blend, Twist and different point counts work with symmetry on.
  The picked pair is bridged as it is without symmetry, and every copy gets
  the copy of that bridge: its rings at the mirrored or turned places, and
  with a mirror its twist the other way round. So with a twist the side on
  which the two boundaries are picked matters. A bridge that is its own copy
  keeps its ring points in pairs of partners; a ring point that is its own
  partner lies in the mirror plane or on the axis, as the middle ring of a
  bridge from a boundary to its mirror image does. There a twist turns the
  shortest bridge that is its own copy, and one that leaves no such bridge
  is refused with the twists that keep the symmetry: between two openings
  across the mirror plane that is no twist and, where half a turn is a whole
  number of points, half a turn; around an axis every twist. Where two such
  openings differ in point count, both are turned until the faces that take
  two edges of the larger one lie where their copies lie, and of those
  bridges the one with the shortest edges between the openings is made. Ring
  points that would lie in one place, as those of two rows twisted by half a
  turn that cross in the middle, are refused, since partners are found by
  position.
- **Collapse points** on an unrefined Form welds the copies of the selected
  points too, each group at the mirrored or turned place. Points that meet their
  own copies (a point and its partner, or a point on the plane or the axis with
  one beside it) are welded with all those copies into one point on the plane or
  the axis. Points on both sides of the mirror plane that are not partners are
  refused, as their weld and its image would cross in the plane; around an axis
  that is not tested. A weld that would put a point where another point of the
  Form lies is refused, since partners are found by position; so is, around an
  axis, one that would leave several welded points in one place on it.

With symmetry on, **Weld** of another Form keeps it when the joined cage still
has it, as when the other Form continues both sides alike. **Unweld** keeps it
when the seam leaves two separate Forms that each have it, as a ring around a
fuselage does that crosses the mirror plane. Any other Weld or Unweld turns
symmetry off: a cut along the mirror plane, or one that leaves both parts in one
Form, where the seam points lie in the same places twice. The tool says so
before and after Apply, the command replies `symmetry_off: true`, and one Undo
brings the symmetry back.

A saved circular symmetry has to be the cage's own: every point's partner one
sector further around, with the faces and creases to match. A design in which
it is not, which no command writes, opens with that Form's symmetry turned off
and a warning that names the Form.

### Freeze

**Freeze** in the Edit Form panel freezes the selected points; a selected edge
or face freezes its points. Frozen points are drawn in their own colour and keep
their place while you shape the rest: drags, numeric moves, Flatten or
Straighten, Smooth and Pull move only the points that are not frozen, and soft
selection holds them like the rim of a Form Surface. On a refined Form, a frozen
point that a moved coarser point would carry along is held where it is.
Freezing holds control points, not the surface: the surface through a frozen
point still follows its free neighbours, and an edit that adds faces at a frozen
point keeps the point but changes the surface there.

A tool that would move or remove a frozen point, such as Delete of its face, a
Weld that merges it, Make symmetric or Make circular where it has to move it or
a dimension change, is refused and names the point. Tools that leave it in place
keep it frozen, also when they renumber the points: Delete of another face,
Extrude, Insert Edge, Bevel edge, Bridge, Add face and Inset faces. Thicken cannot move a
frozen point, because it leaves the points of the sheet where they are and builds the second
skin from new ones. Make symmetric also freezes the mirror partners of the
frozen points, and Make circular all their turned copies. Unweld keeps each
frozen point in the part it lands in, and a point on the cut stays frozen on
both sides. Weld
refuses another Form that has frozen points; unfreeze them there first. Merge
Edge is refused where it would move a frozen point: put the merged points on the
rim that has the frozen ones, and they stay frozen. Like Weld it refuses another
Form that has frozen points. Refine
adds a finer level; the frozen points keep their place on the coarser level, and
the surface does not change.

Moving or scaling the whole Form, by Place or by moving all its points, takes
frozen points along (Pull and Slide edge leave frozen points out, so they never move them all), and so does a support that Match or a Form Surface follows
when it changes. With symmetry on, a point and its mirror partner freeze and
unfreeze together; with circular symmetry, a point and all its turned copies
around the axis. **Unfreeze** and **Unfreeze all** free them again. Each
change is one Undo step, and the frozen points are saved with the Form. Freezing
a point of a Form Pipe stops it from following its path, like any other
sculpting.

### Cage check

Ripples in a smooth Form, which a laminate mold or a glossy print shows, mostly start where its
cage is irregular. **Check Form Cage** in the **CAD diagnostics** section finds those places
without changing the Form. It counts four kinds and marks them in the view:

- **Star points**, a point where other than four cage edges meet, or more than three on an open
  rim (three is regular there, two is a corner). The patches around one cannot meet as smoothly
  as elsewhere (see the seam kinds below). They are ringed in the warning colour.
- **Faces with other than four sides**, such as a triangle or a pentagon. Subdivision turns the
  middle of each into a star point. Their sides are drawn in the warning colour.
- **T-points**, which only refining makes: a point on the side of a face, where an edge of a
  finer neighbour ends. The surface stays regular there; the mark shows where the refinement
  changes depth. They are ringed in the accent colour. The ends of a dissolved edge are not
  T-points.
- **Free edges**, the edges of one face only, with the number of open rims they make. They are
  drawn in the accent colour.

**Select** beside a count selects every element of that kind and switches the selection filter
to Points, Edges or Faces (with All it stays on All), so the other tools work on them, Smooth
on the star points for example. Points that cannot be picked, such as the fixed rim of a Form
Surface, are left out, and are not marked either, so a count can be higher than the marks you
see. While the check is on and its section open, the counts and marks follow every edit (a drag
when it ends; while a Shift-drag extrudes, the marks wait for its end, as the new faces change
what they mark). Folding the section stops the check and takes the marks away until it is opened
again, so a large cage costs nothing while you do not look; **Hide cage check** turns it off.
The check adds no Undo step.

The check covers the whole Form: with symmetry on, a star point and its mirror partner count as
two. A refined Form, and one with a dissolved edge, keep their faces as a hierarchy over a cage
of four-sided faces: the panel shows the T-point count for them, and for the others the face
count (always zero on a refined Form). On such a Form the star points are counted in the cage
the subdivision runs on (the base cage refined, with its extrusions). A star point inside a
dissolved region is counted, though no face you can select has it, so it is neither marked nor
selectable. T-points and free edges are those of the faces you select; a quad cap or a
boundary collapse counts as such faces. Neither the ends of a dissolved edge nor the tip of a
collapsed side are T-points. A deleted face of a refined Form leaves a rim; its points are not
T-points, and a point on that rim with four edges is not a star point either, since the deleted
cells stay in that cage. Creases and sharp points are not taken into account: a star point on a
crease is still listed. A derived trim wall's faces count toward the free edges and rims; its
own points are not checked for star points or T-points.

Scripts use `form.prototype.cage_check` (no parameters). The reply lists `star_points` (each
with its `vertex`, its `valence` and whether it is on a `rim`), `n_gons` (`face` and `sides`),
`t_points`, `free_edges` (each as its two points, the smaller first) and `open_rims`, with the
same IDs the selection and the other Form commands take.

## Geometry and source references

Local refinement retains logical leaf identities and sparse details over
nested uniform subdivision. It is not a fully adaptive T-spline evaluator.
CAD conversion uses fitted NURBS patches and compatible boundaries; fitting
checks are sampled residuals, not continuous error guarantees. Failed or
unsupported operations must report their outcome and retain the source design.

The CAD check evaluates the active Form without publishing it.
Its report separates fitting, record validation and the geometry backend's
validation. The report covers the active Form before Add/Subtract/Intersect;
staged companion Forms are reported as unchecked. It does not certify continuous
fitting error or global freedom from self-intersections. Reports are discarded
when their source or settings change. Conversion errors and fit summaries stay
visible above the scrolling tool settings.

The report also shows how smoothly the fitted patches meet. Each seam between
two patches has a kind: regular, beside a *star point* (a point where other
than four patches meet, or more than three on an open boundary), ending at a
star point, or a crease (on a creased cage edge). Each kind gets one row with
its largest normal angle (G1) and curvature jump (G2), which the kernel measures
at 33 stations along every seam, its ends included. Seams past 1° or 0.01 1/mm,
Inspect Continuity's defaults, are counted under their row, as are seams the
kernel proves to kink past 1° between the stations; the gap between the patches
is not judged here, the fit's tolerance holds it. Creases are sharp by design
and are not counted. Two cage faces that share a creased and an uncreased edge
are not told apart by edge, so all their seams are counted by their kind, as
are the seams of a sharp cage point (a vertex crease).

Finish fits each patch on its own. At a smooth star point (other than four cage
edges meet there, none of them creased for good) the patches then meet with
normals a few degrees apart, and an inward offset gaps there. A Shell with the
direction Inside, and a Surface Thicken to one side, therefore fit the Form
again, from its definition, with one tangent plane at each such point. They
offset that fit under the body's own face and edge names. Both fits lie within
the Form's tolerance of the subdivision surface, so the outside of the wall can
differ from the Form's body by a little: 0.018 mm was measured at a tolerance of
0.02 mm. The Form itself stays as Finish fitted it, whatever comes after it.

This holds wherever Moves and components have put the body. Offset as they are:

- a body whose shape a feature changed after the Form, and a copy of it;
- a Form with a point where only two cage edges meet, with refined faces, a
  Match, a pipe or a surface filling;
- a Shell with the direction Outside or Both, and a symmetric Thicken.

If an Inside Shell or a one-sided Thicken of another Form with star points fails,
the error says whether the Form was fitted again, and if not, why. The wall still
has to fit the Form: beside a tightly curved star point its offset folds and is
refused.

An open Form thickens if at most two patches meet at each point of its rim, as
after deleting a whole side of a box. Where three or more meet, as after deleting
one of several patches of a side, the surface bends too sharply at the rim for
the fit, and Thicken is refused.

In the browser, Check Form CAD runs in a background worker for independent
Forms within its source and refinement limits. It checks the saved refinement
and extrusion steps using the same CAD conversion as the desktop command.
Use the desktop CAD check for a Form with retained CAD or sketch supports.

Match retains named CAD face or closed-wire references and supports G0, G1
and bounded G2 checks. Compatible supports can be matched with symmetry and
hierarchical refinement enabled. Refining a matched opening preserves the
original support coordinates, and a candidate that fails its continuity
checks leaves the existing edit intact. Form Surface retains a source face's
boundary and edits interior guides with G0/G1 continuity, optionally
partitioning the result into selectable CAD cells. Form Pipe follows sketch
curves or CAD edges, with per-chain overrides, closed loops and supported
junctions. Sculpting a pipe freezes its cage until explicit regeneration
replaces it.

Form Pipe finishes the free ends of its path, the ends no other segment meets,
as **Start** and **End** say: Start where a segment's path begins, End where it
stops. On one curve the start is where the curve begins; the panel marks the
start of the selected segment with a dot. **Soft**, the default and the only
end before, closes an end with one grid of quads that the surface rounds off.
**Flat** puts the same grid behind a sharp rim, so the end is a flat face.
**Round** bends the grid onto a half sphere of the pipe's diameter, and
**Point** draws it into a cone one radius long, to a tip that stays sharp for
three subdivision levels and is then rounded off a little, so Finish can fit it:
at the default 0.05 mm it did on pipes of 10, 20, 40 and 80 mm diameter, and
of 160 mm at subdivision level 5, the sizes measured. Each grid is 2 by 2
quads at one section segment, 4 by 4 at two, and its middle point has four
edges whatever the number. Round and Point reach one radius beyond the end of
the path with their controls; Soft and Flat end at it.
The surface goes less far than the controls: at one section segment a Point
reaches about 0.85 of a radius and a Round 0.44, more with more section
segments. **Open** leaves the end open, and the pipe finishes
to a surface. A closed loop has no ends, and an end at a junction joins the
other segments there, so neither reads Start or End. The `form.pipe` command
takes them as `start` and `end`: `soft`, `flat`, `round`, `point` or `open`.

Form Extrude starts a Form from one closed, flat profile of sketch curves or
CAD edges and moves it along the normal of its plane: a sketch's own normal,
or for CAD edges the normal the loop runs anticlockwise about. A negative
distance goes the other way, and **Symmetric** splits the distance to both
sides. **Around** sets the segments around the profile: their points are set
on the profile at equal lengths between its corners, and the cage is solved so
that the Form's surface passes through them. **Along** sets the segments along
the distance. The profile is followed from the exact form of its curves, so
the points lie within 0.001 mm of it, from a sketch as from CAD edges. A
corner is where two curves meet, or two pieces of one curve such as the
straight spans of a control point spline of degree 1 or the two sides of a
kink in an edge, never on a curved stretch. One that turns by more than the
**Corner angle** takes a point of its own and stays a sharp edge along the
distance. **Close ends** fills each end with one grid of quads behind a sharp
rim, so that the ends are flat and the Form finishes to a solid; it takes an
even number of segments and raises an odd one by one. Like a pipe, the cage
follows its source until it is sculpted, and regenerating replaces the
sculpted cage.

Form Extrude refuses a profile that is open, branches, has more than one loop
(a hole inside an outline), does not lie in one plane, or crosses or touches
itself, with open and with closed ends. Two parts of a curved profile that
touch are refused wherever its points fall, and two that stay more than 0.0011
mm apart are not; in between it depends on where the points fall. A thin tip,
such as a trailing edge, is no touch, and neither is a part that stays within
about 0.0015 mm of another all the way to the tip where they meet. A profile
is at most 128 sketch curves or edges: draw a run of many short lines, such as
an imported airfoil, as one spline through its points. A curve of a 3D sketch
that is known only as points, such as one taken from a mesh body, is refused:
draw the curve, or pick the edges of a body. The cage has at most 1875 faces,
those of closed ends included, so the largest numbers of segments do not go
together: with open ends 125 around the profile take 15 along the distance. In
the panel the profile is one closed loop of whole curves of the chosen sketch,
or picked CAD edges. The only such loop of a sketch is taken at once; of
several, choose one under **Loop**, and in a 2D sketch the viewport outlines
the chosen one. **Loop** also shows when the Form's own curves are no loop of
its sketch any more. An outline that other curves cross or cut into regions,
such as two overlapping circles or a rib with a spar line across it, is not
offered, and one that another curve touches can drop out as well; a line that
only runs into an outline from inside leaves it whole. A sketch in which the
panel finds no such loop is given whole, and the command says why it is not
one. The command also takes a list of curves.
Closed ends are refused for a profile with a sharp corner that turns inward,
such as an L or a T, and where no grid of quads fills the outline
without folding: clear **Close ends** and close the Form with Fill Hole. The
grid's four corners go where the outline turns. On an outline of straight
sides whose corners cannot all be corners of the grid, such as a triangle, one
lies on a side; Finish is then slower and can ask for a larger CAD fit
tolerance.

Form Revolve starts a Form from one profile of sketch curves or CAD edges and
turns it about an axis. The profile is one chain of curves, open or closed, in
a plane through the axis and on one side of it. The **Axis** is a straight
line of the profile's sketch, a centerline or another construction line first,
or the X, Y or Z axis; the command takes every axis a Revolve takes, and saves
it the same way: also a line of another sketch, the sketch's own x or y axis,
a construction axis, a component's origin axis, a straight CAD edge or the
axis of a round face, and a point with a direction, whose point may follow
parameters. The axis of a profile drawn in a sketch lies in the plane of that
sketch, as a Revolve's does. A positive **Angle** turns such a profile towards
the side the sketch normal points to, whichever way the axis points, exactly
as a Revolve turns it. A profile of CAD edges or of curves of a 3D sketch has
no such plane and turns right-handed about its axis: a stated direction as
given, an edge as a Revolve reads it. 360 degrees closes the turn on itself.
**Symmetric** splits the angle to both sides of the profile. **Along profile**
sets the segments along the profile and **Around axis** those around the axis;
the points are set on the profile as for Form Extrude and turned about the
axis, and the cage is solved so that the Form's surface passes through them. A
corner that turns by more than the **Corner angle** takes a point of its own
and stays a sharp circle around the axis.

A profile may meet the axis at its ends. Each such end is a pole: the rings
of quads stop short of it, and a grid of quads closes the Form over it, of
four quarters for a full turn and one for each started quarter of a part of a
turn. The segments around the axis are then raised to a multiple of 8 for a
full turn, and of two for each started quarter of a part of one. Where the profile
leaves the axis at more than half the corner angle from square to it, so that it
turns into its mirror image across the axis by more than the corner angle, the
pole is a sharp tip, as on a cone; otherwise the surface is round there, as on
a ball. Beside a sharp tip the cage takes a few short rings of quads, which
count toward its faces: they keep the surface close to the cone, by about
0.005 mm at most on the cones this was measured on, which is no guarantee for
every profile. A tip so
blunt that it stays round can fail to finish; see the limits below. A
closed profile may lie along the axis with one whole side, which is then left
out: a half disc on its diameter turns into a ball. The lines with which an
open profile starts or ends on the axis are left out in the same way, and so
is a line drawn on the axis apart from the profile, so the centerline of a
sketch may be part of the selection. A closed profile off the axis makes a ring, and for a
part of a turn **Close ends** fills both ends as Form Extrude does, so that
the Form finishes to a solid. A full turn keeps to its circles within 0.007 %
of their radius with 16 segments around the axis. A part of a turn runs out
straight at its two ends, as every open edge of a Form does, and lies inside
the circle beside them: by 0.05 % of the radius with 16 segments in 90
degrees and by 0.19 % with 16 in 180 degrees; more segments around the axis
bring it closer. Like a pipe, the cage follows the sketch of its profile and
what gives its axis until it is sculpted: a line of another sketch, also one in
another component when either component moves, a construction axis, a CAD
edge, the origin axis of a component where that component is placed, and the
parameters of a stated point. Regenerating replaces the sculpted cage.

Form Revolve refuses an axis that is not straight, a profile that branches or
makes more than one run beside the axis, one that crosses the axis, lies out
of a plane through it, or touches it anywhere but at its ends or along one
whole side, and one that crosses or touches itself, open or closed, as Form
Extrude refuses it. The two ends of an open profile that come as close as that
to each other touch as well: close the profile. An end or a closed profile
that lies just off the axis, nearer than a thousandth of the profile's widest
radius, is refused as well: put it on the axis or move it clearly away. So is
a turn whose rings of controls would lie closer together than two points of a
Form may, as with many segments around a small angle close to the axis: take
fewer segments around the axis or a larger angle. So is a profile whose curve
through its stations swings onto or across the axis between them, as one close
to the axis with few segments can: use more segments along the profile. A profile
that meets the axis at both ends takes at least 3 segments, a closed one at
least 3, and a full turn at least 3 around the axis. Each segment around the
axis spans less than a half turn, so a part of a turn of 180 degrees or more
takes at least 2: between two rings a half turn apart the cage would pass
through the axis, and further apart it would run the short way round, against
the turn, with its faces inward. A profile that meets the axis has enough
segments from its poles. Closed ends are refused
for a part of a turn of a closed profile that lies along the axis with one
side; make a full turn, or clear **Close ends**. An open profile takes no
closed ends, so the setting does not matter for it.
The limits on the source and the cage's 1875 faces are Form Extrude's.
Form Revolve does not refuse a round tip that Finish cannot build, as no simple
rule tells it in advance: the CAD kernel's own check refused the round tip of
a cone of 76 degrees half angle, at a corner angle of 30 with 8 segments along
the profile, with 48 and with 64 segments around the axis, and passed it with
56. A corner angle below twice the angle at which the profile leaves square to
the axis makes the tip sharp, which finishes: for that cone, whose side leaves
at 14 degrees, below 28; 13 and 10 finished with 64 segments around.

Form Loft starts a Form from 2 to 32 sections, each one closed loop of sketch
curves or CAD edges in a plane of its own, and joins them in their
order. The first section is the Form's source and the others are saved beside
it. **Around** sets the segments around every section: each section takes the
same number between its corners, shared out by the lengths of its sides added
up over all sections, so that a point of one section joins the same point of
the next and a corner a corner. **Along** sets the segments along the loft,
shared out by how far apart the middles of the sections lie, at least one
between two sections. The points are set on every section as for Form Extrude,
and the cage is solved so that the Form's surface passes through them: between
two of its points a curved section, such as a circle, is followed only as
closely as the segments around it allow. Between the sections the surface
follows the natural cubic spline through those points, so two sections are
joined in straight lines, as a frustum of two squares is. Every section has as
many sharp corners, and each stays a sharp edge along the loft. Each section
starts where it lies nearest to the one before, so the loft does not twist:
seen from the middles of the two, at the corner, or for a section without
corners such as a circle at the point, from which its corners or points lie
least far from those of the one before, summed as squares. A section drawn the
other way round, or the list of sections in the other order, still makes a
Form that faces outward and closes. **Close ends** closes the first and
the last section flat in their own planes, so that the Form finishes to a
solid. In the panel each section has rows of its own that choose its source
the way Form Pipe's do: a whole sketch, or a body with **All edges** or the
edges clicked in the view while the section's **Pick section edges in view**
is on. The choice between a sketch and CAD edges is offered while the design
has both. A loft opened without sketches offers the bodies, and each section
waits for its edges. **Add section** and **Remove last** change the number of
sections. The command also takes a list of curves for a section. A reopened
panel keeps each of the Form's sections, its CAD edges and chosen curves
included, until its own rows are changed: changing one section leaves the
others as they are saved, and a section added and removed again changes
nothing. Like a pipe, the cage
follows all its sections until it is sculpted, and regenerating replaces the
sculpted cage.

Form Loft refuses a section that Form Extrude refuses as a profile, sections
with different numbers of sharp corners, two neighbouring sections whose
middles lie at one place or a section between two whose middles do, and a
section that lies within 5 degrees of the way from the section before it to
the one after it. It refuses a section at which the loft turns back, so that
it would run through the section's plane to the other side than the way from
the section before it to the one after it leads, as at the second of three
sections at heights 0, 10 and 5 mm: give the sections in the order in which
the loft passes them. A loft that turns without turning back, as through the
sections of a bent tube that each lie square to it, is not refused. It refuses
two sections that meet where the loft joins them, such as two squares hinged
on a common side or two circles that touch where one is tilted about their
common tangent, and sections that lie so unevenly for the segments along the
loft that the cage would run back along it: take more segments along the loft
or space the sections more evenly. It refuses sections between two of which
the loft would fold through itself: where the spline swings so far past narrow
sections that two points of the cage's rings meet or pass one another between
those rings, so that the Form narrows to nothing and comes out inside out, or
its walls pass through each other. Circles of radius 10, 1, 1 and 10 mm that
lie 10 mm apart do so between the two small ones, where the spline through 10,
1, 1 and 10 comes to -0.35; with a third small circle half way between those
two, or with radii 10, 6, 6 and 10, which narrow to 5.4 mm there, they are
lofted. Add a section where the loft folds, or make the sections beside it
less different. An arch through level sections, of which one faces up and the
next down, would be flat between those two and is refused the same way: turn
each section square to the loft.
Form Loft does not look for sections that cross each other elsewhere.
Closed ends are refused for an end section with a sharp corner that turns
inward, as for Form Extrude. The cage's 1875 faces are Form Extrude's: with
open ends 125 segments around the sections take 15 along the loft.

Form Sweep starts a Form from one profile of sketch curves or CAD edges and
carries it along a path of sketch curves or CAD edges. The profile is one
chain of curves, open or closed; the path is one chain of curves without
branches, open or closed, at most 128 curves like the profile. The profile
stays where it is drawn, and the path carries it from its start: the end of an
open path nearer the profile, or the point of a closed path nearest it. The
profile need not touch the path: one beside a straight path makes the same
cage as one on it. On its way the profile turns only as the path bends; about
the path it turns no further, except that round a closed path that does not
lie in one plane it turns as much as it needs to meet itself again, spread
evenly along the way. So along a straight path the cage is a Form Extrude's of
the same profile, and along the polygon of a circle's chords a Form Revolve's
of it about the circle's centre: the same controls where the rings fall on the
polygon's corners, and otherwise within 0.001 % of its volume in the cases
checked. A corner of the path that turns by more than the **Corner angle** is
a mitre: the ring there lies in the plane that halves the corner and stays a
sharp edge, and the legs on either side stay straight. A profile drawn up the
path from its start, or slanted across it, keeps where it is drawn at an open
end, and its points run straight from there into the mitre. Where the point of
a closed path nearest the profile is a corner, the profile is the section of
the leg beside it that it lies across more squarely, and that leg runs into
the mitre there as any other. A corner of the profile that turns by more than the
corner angle stays a sharp edge along the path. **Around** sets the segments
around the profile, as for Form Extrude, and **Along path** those along the
path, set at equal lengths between the path's corners. **Twist** turns each
ring right-handed about the direction of travel, in proportion to the length
travelled, by the twist in degrees at the end, and **End scale** grows or
shrinks each ring about the path in the same proportion, to the end scale at
the end. A closed path makes a ring of the profile that closes on itself,
which takes only whole turns of twist and an end scale of 1. **Close ends**
fills both ends of a closed profile on an open path as Form Extrude does, so
that the Form finishes to a solid; an open profile makes a sheet. Like a pipe,
the cage follows its profile and its path, with the sketches and edges that
give them, until it is sculpted, and regenerating replaces the sculpted cage.
In the panel the **Path** is a sketch other than the profile's, all its curves;
a path of CAD edges, or one drawn in the profile's sketch, is given by command
(`path_body` and `path_edges`, or `path_sketch` with `path_curves`).

Form Sweep refuses a profile as Form Extrude does, but for one that is open,
and a path that branches, makes more than one run, does not join end to end or
turns straight back on itself. It refuses a profile that lies along the path
where the path starts, a profile and a path that share curves, and a profile
that reaches further into a bend or corner of the path than the path is long
there, since the Form would fold: the refusal says how far the profile reaches
and how much room the path leaves, the length between its corners and ends or
the radius of its bend. A twist other than whole turns, or an end scale other
than 1, is refused on a closed path. A closed profile takes at least 3
segments around it, a closed path at least 3 along it, and each leg between
two corners of the path at least one; the point a closed path starts at cuts
it too, unless that point is a corner. Twist is at most 1440 degrees
either way, as for a Sweep, and the end scale 0.01 to 100. The cage's 1875
faces are Form Extrude's. From one ring to the next the profile turns about
the path by less than a half turn: at a half turn the Form would pinch onto the
path between two rings, and beyond it the rings would lie where a smaller
twist puts them. A larger twist takes more segments along the path, four turns
at least 9. On a path that does not lie in one plane the rings turn about it of
themselves as they follow it, and round a closed one by as much more as makes
the last ring meet the first: that turn counts with the twist, so a twist one
way can take more segments than the same twist the other way. An open profile
is refused too when two neighbouring points of the swept profile lie along the
path where the path starts, since the strip of the Form between them would have
no width: draw the profile across the path there, or use another number of
segments around it.

Preferences on the Design page control greedy selection, mesh feedback while
dragging, the interactive fit tolerance, adjacent-face matching and the
editable Surface face grid. Saved features retain their own source data.
The Forms region-selection preference keeps the previous empty-space drag
behaviour available when disabled. Region queries run beside the desktop window
and apply only if the source, selection and view still match their captured state.
An unsupported or ambiguous query reports an error and preserves the selection.

For **Add**, **Subtract** and **Intersect**, enable **Show combined result**
to preview the same CAD operation that Finish will evaluate. The panel reports
when the preview cannot produce a combined body. The browser computes this preview
in a worker for small independent Forms and designs. Use the desktop app for
larger results or Forms with retained support. A matched opening can join to a
concave or curved support when the mating plane separates both shapes.

## Commands and interchange

The UI calls the same typed engine commands as scripts. Commands never open
file pickers; their host UI supplies file paths. Useful entry points are:

| Command | Purpose |
| --- | --- |
| `form.prototype.create` | Start a primitive Form |
| `form.prototype.inspect` | Inspect the active editor |
| `form.prototype.validate` | Check the active Form without changing it |
| `form.prototype.cage_check` | List the star points, faces with other than four sides, T-points and free edges of the active Form's cage |
| `form.prototype.refine` | Add local hierarchical leaves |
| `form.prototype.insert_edge`, `form.prototype.insert_points`, `form.prototype.insert_loop` | Insert topology |
| `form.prototype.slide_edge` | Slide cage edges along the edges beside them |
| `form.prototype.match` | Associate an opening with CAD support |
| `form.prototype.symmetry`, `form.prototype.make_symmetric` | Mirror about the Form's planes, or make a cage symmetric about any plane |
| `form.prototype.make_circular` | Repeat a cage around an axis and keep circular symmetry |
| `form.prototype.pull` | Move Form points onto a CAD body, optionally an offset off it |
| `form.prototype.interpolate` | Move Form points until the surface passes through where they are |
| `form.prototype.edit_curve` | Move a chain of points with a curve through a few handles |
| `form.prototype.freeze` | Freeze or unfreeze points so that edits leave them where they are |
| `form.prototype.merge_edge` | Merge two open rims into one, on one Form or with another Form |
| `form.edit_face.move` | Move points of an open Edit Face by expressions that the feature keeps |
| `form.surface`, `form.pipe`, `form.extrude`, `form.revolve`, `form.loft`, `form.sweep` | Start source-driven Forms |
| `form.prototype.commit`, `form.prototype.close` | Finish or discard editing |
| `form.prototype.finish_options` | Stage the CAD tolerance and output operation |
| `form.edit` | Reopen a saved Form feature |
| `form.blend.import`, `form.blend.export` | Blender interchange |

Consult each command's input/output schema for exact parameters and limits.
Blender import reads bounded mesh cages, units, supported object transforms,
creases and supported Mirror/Subdivision modifiers. It bakes the saved state
of static relative or absolute shape keys into the editable cage before
applying modifiers. Animated keys and unsupported objects are reported.
Cage export retains editable quads and subdivision settings. Export with `surface: true`
writes evaluated CAD triangle meshes without a subdivision modifier; evaluating
an active Form for export does not finish or mutate the live editor.

## Known gaps and review boundaries

- With symmetry on, refined Unweld, the `unweld` tool of
  `form.prototype.topology` (it detaches faces, for scripts), refined Erase and
  Fill, refined Collapse, New cap, derived caps, trim walls and Form Surface
  stay unavailable. Circular symmetry also refuses Match, Insert Point and
  refined Insert Loop, and does not keep a mirror inside each sector. With as
  many sectors as faces around the axis, a side face touches its own copies, so
  it extrudes along the axis only. Make symmetric and Make circular do not add
  or remove points.
- Pull is a one-off edit: the Form keeps no reference to the target, so it
  does not follow when the body changes; pull again. Whether the Form keeps the
  offset between the points is told only for a Form evaluated straight from its
  cage (no refinement hierarchy, Match or Form Surface grid). On a surface body
  pulled without an offset nothing is told either: the sheet has no inside. A
  fit whose smallest distance is within a few ten-thousandths of a millimetre of
  the offset less 0.005 mm can stay not proved, and so can, without an offset, a
  creased Form edge that runs along an edge of the target. Many points pulled
  from a concave side crowd along the corner the offset leaves there, and the
  finished CAD body of such a Form can be refused. Mesh bodies cannot be targets.
- Merge Edge pairs points one to one. It does not fan a rim with more edges
  onto one with fewer, it does not move the other Form into place, and it does
  not check that the merged surface stays clear of itself. With another Form the
  panel takes the nearest stretch; only a script can name a different one. Only
  a script can zip a whole opening flat, by naming its two halves as the two
  rims; each end of such a seam keeps two edges. References to the consumed
  Form's faces, edges or vertices are refused at Finish, as for Weld.
- Some topology operations require a base cage. Shift extrusion also supports
  trimmed boundary edges, mirrored free boundary edges and matched faces.
  Extrusion retains the matched opening; a candidate that fails the requested
  continuity checks leaves the previous Form intact. Unsupported combinations
  report an error instead of changing the source.
- Add face joins only points the Form has: it does not place new points in
  space, and it builds triangles and quads, not faces of more sides. The points
  are picked in the order they run around the face. Add face does not measure
  whether a face crosses itself; it checks only that the face can run the way
  all the faces beside it do. So a crossed order is refused where it would run
  with one neighbour and against another: that is the case where the faces
  beside its shared edges face the same way, as around a gap in a sheet whose
  corners are picked crosswise. Where those faces face opposite ways, as
  between two sheets of which one is turned over, the crossed order is the one
  that runs with both: it gives a crossed face, which the preview shows before
  Apply and Undo takes back.
- Bridge cannot reverse the direction in which two openings are paired or
  follow a guide curve, and refuses an even and an odd number of points. With
  several rows it does not check that the rings have room: lower Blend where
  they cross.
- Mixed-depth whole-loop insertion follows stations on the subdivision grid.
  Off-grid cuts, some chart-corner transitions, dissolved seams and trim walls
  require additional topology support. Mirrored strips must use compatible
  stations and seam directions where they overlap. Refined Fill Hole and
  Erase and Fill add four-sided caps one opening at a time. The separate Weld
  command joins two saved refined Forms at coincident rims. Interior Collapse
  and the in-editor Weld and Thicken tools still require a base cage.
- Slide edge works on a Form without local refinement or dissolved seams and
  slides one path or loop at a time. It does not pass a point where several
  edges leave on the side it slides to, and it never slides past the next
  edge. The slid edge follows the cage, not the surface as it was: the
  surface changes between the old and the new place of the edge.
- Region selection requires complete exact face and guide mappings. Unsupported
  analytic routes, periodic seam ambiguities, near-plane intersections and
  exhausted work budgets return an error rather than a partial selection.
  Exact region selection runs on desktop. The browser's CAD check supports
  independent Forms within its worker limits.
- The opt-in exact CAD face picker uses the current fitted surface for
  face clicks and Insert Edge. Some trims, seams and overlapping surfaces
  require a different click point.
- Coincident-wall Cut supports contained planar contacts. Other contacts and
  general intersections still depend on the kernel's Boolean support. The
  editor reports a warning when it retains a separate Form after a failed
  operation.
- Blender interchange covers a subset of the evaluator. Animated keys and
  unsupported modifiers or transforms require a cage evaluated in Blender.
- Earlier browser checks covered primitive creation, surface selection, insertion,
  scaling, extrusion, draft recovery and source-only reopening on WebGPU and
  WebGL. Fresh checks are required after integration; those earlier cases do not
  qualify every topology or support combination.

The implementation includes kernel changes and needs an explicit upstream
scope decision while kernel work is paused. The author's AstoCAD Forms source
was consulted as a behavioral reference with their authorization. The Rust
implementation and UI are original; this history does not satisfy a policy
that prohibits reading that reference, and needs maintainer agreement before
the draft can be accepted.
