# Frames and weldments

Frames and weldments (#4003) are structural members (tube, angle, channel, beam, an aluminium
extrusion of your own) laid along the lines of a frame sketch. This page covers what has landed:
members and their profiles, corner cuts, the weld gap, end caps, mounting plates, bolted end plates,
attached gusset plates, trimming or extending to members, planes and faces, and retained round-tube
copes with printable DXF templates. Welds and the cut list follow.

## The workflow

1. **Sketch the frame**: lines and circular arcs in a sketch, or a 3D sketch for a frame that leaves one plane
   (`sketch.options sketch_3d: true`, then `sketch.line3d` and `sketch.arc3d`). Drive the sizes with parameters as
   usual; members follow.
2. **Choose a profile**: a standard steel size by name (`{"size": "RSC 203x89"}`, below), a
   built-in one from its dimensions (below), or your own drawn in a sketch
   (a vendor's extrusion: insert their DXF with `sketch.insert_dxf`). A profile sketch's origin is
   the point that sits on each line, and its x and y are the profile's.
3. **Add members**: **Frame Member** (WELDMENTS › CREATE, `frame.member`) makes one body per selected
   line or arc. Enable **One Continuous Member** to make a connected tangent line–arc–line run
   into one tube. Select its segments in path order. Repeat for another physical member.
4. **Trim them**: **Trim/Extend** (WELDMENTS › MODIFY, `frame.trim`) butts members against the
   members they meet, or trims or extends them to a plane, face, line or point (below).

```json
{"command": "frame.member", "params": {"sketch": "Frame", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}}
{"command": "frame.member", "params": {"sketch": "Frame", "lines": ["l5", "l6"], "profile_sketch": "45x45 section", "anchor": "bottom_left", "angle": "90 deg"}}
```

A run drawn as several lines end to end makes one member per line. To make it one member at its
full length, select the lines in the sketch and use **Merge Lines** (SKETCH › MODIFY or the
right-click menu, `sketch.merge_lines`, #20317). The first selected line keeps its id and runs the
whole length. Its direction relations stay and the pieces' lengths go. A line ending between the
pieces stays on the merged line. A Frame Member already built on the sketch names the merged line
in place of the ones that went, and drops their names and corner overrides; a Rotate step on a
line that went turns the merged member. Separate Frame Members on different lines of the run each
name the merged line, so they overlap: delete the extra ones. Merge Lines takes lines of a 2D
sketch; 3D sketch lines (`sketch.line3d`) are refused with `unknown curve`.

```json
{"command": "sketch.merge_lines", "params": {"curves": ["l1", "l2", "l3"]}}
```

Members are ordinary bodies: mirror, pattern, move, drill and combine them with the usual
commands. Where members meet they overlap unless you choose a corner type (see Corners) or use Trim/Extend.

## Round-tube cope templates

`frame.cope` cuts a round-tube member to the **outside** of one or more straight mating round
tubes. It fills the mating bores for the subtraction, so it removes the whole end stub instead
of leaving disconnected material inside a mate. The target keeps its name and physical-member
identity; the saved feature retains the member names and selected path end. Profile and path
edits, rename, undo/redo and reopening reevaluate the same cut. Change the treatment with
`timeline.redefine` and `command: "frame.cope"`.

```json
{"command":"frame.cope","params":{"member":"Rail","tools":["Post","Brace"],"end":"start","name":"Rail joint"}}
{"command":"frame.export_cope_dxf","params":{"member":"Rail","end":"start","seam":"30 deg","tolerance":0.01,"path":"rail-start.dxf"}}
```

Both commands are available through the command registry, CLI, MCP and desktop control channel.
They currently have no dedicated interactive dialog. `end` is required: `start` or `end` of the
original ordered member path. Export omits `path` to return DXF text. It does not change the
design or undo history; file output uses the scoped VFS and an atomic replacement, after the
entire drawing has been validated.

The template develops the **outer** cylindrical surface, with X from zero to `OD × π` and Y
measured inward from the original stock end's section centre. Keep the material on the positive-Y side of
`CUT_PROFILE`. Two copies of the seam terminate this open polyline; there is no closing segment
across the sheet. `seam` is in radians, or an angle expression, from the member's effective
section X, including Rotate Member on straight stock and transported frames through bends.
Wrap direction follows the right-hand rule about the inward axial direction. At the
far end the section Y is reversed, so the same convention still points into the stock. The
reply and DXF notes identify the component, original endpoint, inward direction, seam radial
direction, member and end. Coordinates and tolerances are **millimetres**, regardless of the
design's display units. Print at **100%**, turn off fit-to-page and measure the 100 mm scale
check before using the template. No kerf allowance is applied.

For a member radius r and mate radius R, with axes meeting at the datum and joint angle a,
write w = radial(theta) · mate_axis. The exit station is
`(cos(a)*w + sqrt(w*w + sin(a)^2*(R*R-r*r))) / sin(a)^2`. The largest exit station among the
mates selects the surviving side. Equal perpendicular tubes give `r * |cos(theta)|` when the
mate lies along the section X. This is the same cylindrical envelope used by the solid cut.

Sampling does not depend on viewport tessellation. Each exit function has the conservative
derivative bound `L = r*(1+|cos(a)|)/sin(a)`; their maximum has the largest such bound, even at
cusps and cutter switches. With angular step h, axial interpolation error is at most `L*h/2`
and wrapped radial sag at most `r*h*h/8`. Each gets half the requested tolerance. The default is
0.01 mm, allowed range 0.001–1 mm. Output is capped at 65,536 segments and 16 cutters; requests
that exceed the bound fail before writing a file and suggest a larger tolerance.

Supported stock is a built-in round-tube member with a straight cylindrical terminal. A straight
member's datum follows its actual section centre, including an anchor offset and Rotate Member's
turn about the profile centre. A target containing tangent bends must keep its round section
centred on the path; its terminals use the transported frames. Mates must be straight round-tube members in
the same component, at least the target OD. A mate may already be coped at its ends when the
joint stays clear of those copes, so a brace can be coped after the rail it lands on. The
reverse is not checked: coping a mate's end after another member was coped against it does not
test whether that end cut reaches the earlier joint, so keep end cuts clear of joints. Their
axes must meet at the selected endpoint (sketch roundoff up to 0.0000001 mm is snapped to that
datum), with joint sine at least 0.001, and their caps must be clear of the cut. Conservative
clearance bounds refuse a cutter that may also touch a bend or another portion of the target,
and end cuts that may cross. Rectangular sections, off-axis joints, smaller mates, arc-only
ends, modified/offset/transferred bodies, flattening bends and machine cutting programs are
refused. Each refusal names the mate and the condition that failed, such as how far the end is
from the mate's axis. Unsupported geometry never produces a nominal-stock template that could be
mistaken for the actual cut. The fit, the reach of the cut and the template are computed by
solidcore's `tube_cope` kernel module.

Retained cope/export stock requires **Corner Type: None** (the default), no overrides, Fit Ends,
Coped, Flip or explicit gap. Point-pair and mixed sketch/pair members keep their physical member
identities under None. Auto and other corner/finishing modes still build normally, but their
fitted, notched, split or otherwise finished bodies do not receive nominal-stock certificates;
cope/export refuses them explicitly. An open-end hint or a display centreline is not proof of
pristine stock. Saving, thinning and reopening a cache cannot restore a certificate for an
ineligible source frame.

The **Weldments** ribbon tab gathers the frame commands: New Sketch, Frame Member, End Cap,
Mounting Plate, Gusset, Trim/Extend and Parameters. Like Sheet Metal it is always there, and it selects itself when a
frame member, end cap, mounting plate or gusset is the selected body (or the last body of the active component).

## The Frame Member dialog

- **Path**: pick the frame sketch's lines or circular arcs in the view (2D or 3D). **All Lines**
  makes a member on every line of that sketch instead, including lines drawn later.
- **One Continuous Member**: turn off **All Lines** and select lines and arcs in connected,
  tangent path order. Backwards curves are reversed automatically. Sharp joins need an explicit
  tangent bend arc. A continuous member cannot include point pairs.

Curved and continuous stock currently requires **Corner Type: None**, no corner overrides,
Fit Ends, Coped, Flip or gap. Unsupported combinations are refused before changing the design.
Curved and continuous members cannot yet be combined with multiple placement groups.
They also take world Z as up: an **Up Axis** other than Z is refused for them.
Separate curved members may share a plain None feature with point-pair members. Ordinary straight
members and point pairs retain Auto, corner, fitting and gap behavior described below.
- **Section (optional)**: pick the section's region in another sketch (the ring between two
  circles makes a tube). With nothing picked, **Profile** chooses a built-in profile and its
  dimensions follow; optional ones left empty take their defaults.
- **Corner Type**, **Flip** and **Corner Overrides** cut the members where two of them meet, as
  under Corners below, and **Gap** leaves a weld gap at each welded end (see Multi-trim and the weld
  gap). A new Frame Member and the command both start on None.
- **Anchor**, **Angle**, **Mirror** and **Up Axis** place the section on each line, as below.
  **Name** names the members (default: after the profile).
- **Offset A** and **Offset B** move the section from its anchor by a length, along the
  section's own axes as drawn (A across its width, B across its height; they turn with **Angle**,
  so they are not the world's X and Y): Anchor **Bottom Middle** with Offset B `50 mm` puts a
  tube's bottom 50 mm above its line. Both empty: the anchor sits on the line. The offsets are
  your intention: once typed (or set by an arrow or the marker in the view), changing a
  dimension of the profile, the **Anchor**, **Mirror** or **Angle** keeps them and moves the
  member to keep them (Bottom Middle with Offset B `50 mm` on a 40 mm tube, then a height of
  60 mm: the tube's bottom stays 50 mm from its line; Anchor **Top Middle** then puts its top
  there). They are saved as the member's `offset`, measured from the anchor, so the member also
  keeps them when a parameter changes the size of its section later. **Edit Feature** shows a member
  made with `locate` as the offsets from its anchor too; it keeps its `locate` until you type an
  offset or change its **Anchor** or the size of its profile. A member placed by its anchor alone has both offsets
  empty. Offsets that
  cannot be applied (more than 20000 mm, or the
  section cannot be laid out) are refused at **OK**, naming Offset A and Offset B; a value that
  is not a length yet leaves the section where it was until it is one.
- **Hot points**: while the dialog is open, the view draws the section at the start of the first
  chosen line, as the member will be placed (angle and mirror applied), with a dot at each anchor
  (origin, centre, centroid and the corners and edge middles of its bounding box; anchors that
  fall on the same point share one dot). The anchor in use is ringed. Click a dot to make it the
  **Anchor**; Offset A and B are emptied (the anchor wins). Drag the marker at the line's start
  over the section, or past it to put the member off its line, to put that point on the line
  (Offset A and B are written from the anchor, rounded to 0.1 mm; hold Alt or Ctrl for no
  rounding); let go near a dot and it takes that anchor instead.
- **Arrows and arc**: an arrow labelled **A** out from the middle of the section's +A side and
  one labelled **B** out from the middle of its +B side drag the section along that axis: they
  change Offset A or Offset B and keep the other as typed (an expression stays an expression).
  Each drag adds whole steps (1 mm; 0.1 mm with Alt or Ctrl) to the offset as it was at the press,
  so a press that does not move a step changes nothing and a typed `20.3 mm` becomes `21.3 mm`
  one step on. An arrow's label is its letter alone while its offset is 0 or empty, and the
  letter with the offset once it is not (`A 5.0 mm`, in the design's unit, 0.1 mm shown), live
  while it drags. An arc past the section's corner farthest from the line turns the section about
  the point on the line, adding 15° steps (1° with Alt or Ctrl) to the **Angle** at the press
  (`7 deg` becomes `22 deg`). Dots, arrows and arc are hidden while the section is too small on
  screen or seen edge-on.
- While they are drawn, presses on the drawn section, the arrows, the arc and a margin of about
  24 px around them belong to the hot points: one that misses a handle there does nothing, so a
  slightly missed arrow never starts a box selection that would empty **Lines**. Elsewhere the
  view picks and box selects as usual.
- Only the first line of the group shown gets the section; the anchor is the same on every line
  of the group. Nothing is drawn until the lines and the profile make a member.
- **Groups**: one feature can lay several groups of lines in the same profile, each with its own
  lines, **Anchor**, **Angle**, **Mirror** and **Name** (uprights turned one way, rails another).
  **New Group** starts an empty group and shows it; click a group to show and edit it, **Remove
  Group** removes the one shown. A line belongs to one group only.
  With a **Corner Type** other than None, or Corner Overrides, the groups are one frame: their
  corners are finished across the groups exactly as in a frame of one group, and a Corner Override
  between a member of one group and a member of another sets that one joint's type, Flip and
  **Gap**. The groups then share one section, so they must agree on **Mirror** (turn a group with
  **Angle** instead). Under None each group is laid on its own, as before, and **Flip**, **Fit
  Ends**, **Coped** and the weld gap are refused. Point pairs still need a Frame Member of their
  own. Later flat frames can fit their ends to earlier grouped members, using each group's actual
  anchor, mirror and rotation. **Offset A**, **Offset B** and the hot points act on the group shown
  and are kept with it.
- The preview shows the members as you change the values. **Edit Feature** reopens the dialog with
  the feature's values; the members keep their names through the edit, and a new **Name**
  renames them all. A member made with a whole profile sketch keeps it (the **Section** row shows
  the sketch; untick it for a built-in profile).

## Corners

**Corner Type** (`corner`) cuts the members where two of them meet: `none` (the default, members
overlap as before), `mitre`, `butt` or `auto` (shown as **Auto**, **None**, **Mitre** and **Butt**).
**Auto** is described in its own section below. A new Frame Member made in the dialog starts on None.

**Coped** (`coped`, a tick box to the right of Fit Ends to Earlier Frames, unticked by default) copes
every butt joint of the frame: the tube that gives way is cut to the other tube's real outer shape
(its outline with its radii, hole filled), not flat to its face or to its squared outline. That is a
Butt corner's butting member and the butts Auto chooses (each coped as below), a tube ending on the
middle of another, the tubes fitted where three or more end, the pieces where tubes cross, the
notches and splits where tubes overlap, and with Fit Ends to Earlier Frames the ends fitted to earlier
frames' tubes. Mitres stay mitres (a Mitre frame's corners, Auto's mitres and Mitre overrides). Auto's
angled butts at nearly in-line corners stay flat too: there the short tube meets the long tube's
square end, not its side. A round tube's squared outline is already its real one, so there Coped
changes only the butt corners. The box is greyed under None, which cuts nothing. A design or script
from an older build that says `coped_butt`, as the frame's type or an override's (in `frame.member`
or `timeline.edit`), is read as `butt` with `coped` ticked; on a None frame such an override is
then a plain Butt.

A **corner** is a point where two or more of the feature's members end, within 0.001 mm, and no
other member passes through: sketch-line members and members between two points (`pairs`) alike.
Where exactly two end, they make the corner. Where three or more end (a rectangle with a brace from
corner to corner), the two that come first in Auto's laying order (see Auto below: outer tubes first,
longest first, never the pick order) make the corner, finished with the frame's type and flip
exactly as if they were alone there, and every other tube ending there is cut to fit the tubes laid
before it there, as Auto fits it, whatever Fit Ends to Earlier Frames says: a brace fits into a
rectangle's mitre or butt. Where sketch lines cross, Mitre and Butt split the tubes exactly as
Auto does (see Crossings under Auto below: one stays whole, the others are cut into pieces fitted to
it, with the same piece names, Crossing overrides and Remove Tube), and a tube ending where they cross
(a post up to the middle of an X brace) is fitted there to the tubes laid before it, as under Auto.
A piece counts as its whole line wherever tubes are ranked: its line's place in the laying order, and
its line's length for which member of a butt runs through. A tube ending on the middle of another
(a post standing on a rail, a sketch line, a pair or a 3D-sketch line alike) is always fitted to it,
whatever Fit Ends to Earlier Frames says and whichever is laid first: the tube whose end lies there
gives way. Tubes that still overlap after that are notched or split (see Overlaps under Auto below).
None leaves crossing and overlapping tubes as they are. Two members in line (within 0.01 degrees)
stay square whatever the type.
A corner sharper than 5 degrees inside is refused: "Corner at (x, y, z) is too sharp to finish".

- **Mitre**: both members are cut on the plane that bisects the corner.
- **Butt**: one member runs through and the other butts against it. Unflipped, the longer member
  runs through; members within 1 mm of each other in length count as equal, and then the one nearer
  the sketch's X axis runs through, then the one drawn first. In that drawing order the sketch's
  lines come first and the point-to-point members after them, in their `pairs` order; a Frame Member
  of pairs alone (no sketch, so no X axis) goes by the pairs' order. **Flip** (`flip`) swaps them. The
  through member ends flush with the outside of the other, and the other is cut flat on the near
  face of the through member. A butt whose through member would run past the far end of the other
  member is refused: "Corner at (x, y, z) is too flat to butt".
- **Butt** with **Coped**: the through member is as for Butt. The butting member is cut to the
  through member's full outer shape, so it fits exactly (a fishmouth on round tube). It keeps its
  largest piece on its own side of the through member, and a member that lies wholly inside the
  through member is refused.

**Corner Overrides** (`corners`) give single corners their own type, member order, weld gap and
Coped (`coped` on the entry; empty: the frame's), so one butt can be coped and the next left plain.
Where three or more members end, the corner's Coped goes for the ones fitted against its first two as well.
Each is saved by the ids of the members that meet there, in order (a line's id, or a pair's
`pair1`, `pair2`…; a point where three or more end takes an override only under Auto), not by the
point, so it survives a dimension change while the members still meet. The first member runs
through a butt (see Member order under Multi-trim and the weld gap). If they no longer meet, the
feature fails with "A corner override is not at a corner of the frame", and Edit Feature still opens
with that override listed so it can be removed (or `frame.multi_trim` with `remove` takes it away).
Changing the feature's Corner Type leaves existing overrides alone; a new override starts as the
feature's type.

A member cut away completely fails with "the member on line `id` was cut away completely", and one
its corners cut into pieces with "the member on line `id` is cut into pieces by its corners".

An **End Cap** needs a square open end. This includes an uncut end and the through member's
square end at a 90° Butt corner. A mitre, the butting member's end, a cope and a fit where
three or more tubes meet do not give a square open end.

In the dialog, a box drag in the view picks the frame sketch's straight lines (not construction,
projected lines or arcs), and the corner points when Corner Overrides is active (Shift adds). Each
override is one row, **Corner 1**, **Corner 2**… in pick order: its type, its **Flip** (greyed for
None and Mitre) and a bin that removes it, with a **Gap** row and a **Coped** row under it (Coped
greyed but for a Butt or Auto corner; left alone it follows the frame's Coped, and it is saved only
where it differs). With two or more corners picked, **All n corners** rows above them give
them all one type, Gap and Coped at once (the type shows a dash while they differ). The arrow on the Corner
Overrides line folds the rows away; picking another corner opens them again. Pointing at an overridden corner in the view lights
its row (or the Corner Overrides line while the rows are folded).

```json
{"command": "frame.member", "params": {"sketch": "Frame", "profile": {"kind": "round_tube", "diameter": 40, "wall": 3}, "corner": "butt", "coped": true}}
{"command": "frame.member", "params": {"sketch": "Frame", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}, "corner": "mitre", "corners": [{"members": ["l1", "l2"], "kind": "butt", "flip": true}]}}
```

**Known limits.** Each section is placed from world Z and the line's own drawn direction. Where two
members' sections come in turned or offset differently (lines in a vertical plane, lines drawn head
to head, or 3D sketches), a rectangular, off-centre, angle or channel section will not meet wall to
wall at a mitre or butt: the cut planes are right, but no section is turned to match. Square and
round tubes centred on their lines always meet. Corners of 3D-sketch lines cut (the tie falls to
drawing order) but cannot be picked in the dialog; set them through `corners` in the command or
with `frame.multi_trim`. Nor can a corner where a point-to-point member ends: Corner Overrides takes
the frame sketch's points and finds corners among its lines alone. Set those the same way with the
pair's id; Edit Feature
keeps them, each listed by its type with a bin to remove it, and Remove Tube drops the overrides that
name the tube it takes out. A box drag in the dialog doesn't pick 3D-sketch lines: click them one by
one, or list them in `lines`.

## Auto

**Corner Type Auto** (`corner: "auto"`) works out every joint of the frame for you. It is first in the
Corner Type list and a new dialog starts on it; the command's default stays `none`. Where the other
types finish only points where members end, Auto also handles T-junctions, crossings, and a different
joint for each corner by its angle.

**Laying order.** Tubes are laid in this order, and each is fitted to the ones before it: outer
tubes (the outline of the frame), longest first; then inner tubes that span the frame, squarest
first; then other inner tubes; then bridges. Tubes within 1 mm of each other in length tie; the tie
goes to the tube nearer the sketch's X axis, then to the drawing order. Member ids, body names and
face names do not depend on the laying order.

**Joint by angle.** At a corner of two tubes the angle is how far the short tube swings from in line,
rounded to 0.01 degrees:

| Swing from in line | Joint |
|---|---|
| 30° or less | angled butt |
| over 30° and under 60° | mitre |
| 60° to 120° | butt: the long tube runs through, the short tube is cut to fit |
| over 120° | mitre |

Between two different sections a mitre is replaced by a butt. A corner sharper than 5 degrees inside
is refused as before. Under Auto the frame's own **Flip** is hidden: an override's first member is
the long tube at its corner, and its Flip swaps which tube is long and which is short from Auto's
own choice.

**Fits.** A tube that ends against the side of another (a T-junction), or one of three or more tubes
ending at a point, is cut to fit the tube it meets, only near its end: flat on a box tube, with the
radii squared, and a fishmouth on a round tube. On an open section (an angle, a channel) the end
reaches across the open side to the face beyond, the far leg or the web, and an inside corner's
fillet is kept, not squared.

**Tubes in no sketch plane.** Point-to-point tubes (`pairs`) and 3D-sketch lines are laid after every
group, chained among themselves: where two of them end together they are mitred (or joined as an
override there says), and a third one ending there is fitted to the tubes already there. Their free
ends are fitted where they meet this frame's tubes or, with Fit Ends to Earlier Frames, earlier ones.
A tube of this kind that ends on one of the frame's sketch tubes, or where sketch tubes end, is fitted
to it, not mitred, whether or not Fit Ends is ticked; when two of them end at such a point, the second
is fitted to the sketch tubes and the first.
The same goes for tubes of this kind that end on the middle of one of their own kind: two posts of a
3D sketch on either side of a rail both end at it. A corner override naming the two still joins them to
each other.

In the dialog a point-to-point tube is one **Path** row ("Tube n: a → b"). A first point waits with the
prompt "Pick the second point" and is not a row yet.

Pointing at a **Path** row lights its member in the view, and pointing at a member lights its row,
scrolled into view while the list is open. The Endplate Connector's **Member Ends** rows and their
plates light each other the same way. In both lists a click in the view on something already picked,
or on its member or plate, keeps it and marks its row until the pointer is on another row or item;
a member stands for its whole row, a tube between two points too. The row's ✕, or Ctrl+click in the
view (Shift+click too, unless Preferences make Shift only add), takes it out. Ctrl also hides the
preview, so a Ctrl+click lands on what the member or plate covers: the sketch line or the end face.
A curved path lights only through its first curve's row, and a continuous path through none. Like every list of picked
items, these show ten rows before they scroll.

**Lined-up sections.** Under Auto the sections of all tubes are lined up: up is the sketch's normal
and the outer tubes run round the outline anticlockwise, so square and rectangular sections meet wall
to wall in any plane. A tube drawn against that direction is reversed; its face names stay the same.
The section line-up limit under Corners (Known limits) applies only outside Auto.

**Crossings.** Tubes of the sketch that cross are split at the crossing, under Auto and equally under
Mitre and Butt (None leaves them overlapping). The earliest in laying order
stays whole; each other tube is cut into pieces, each fitted to the tube that stays whole, so nothing
overlaps. Where more than two tubes pass through a point, or tubes also end there, the earliest stays
whole and the rest are cut and fitted in laying order. A crossing override (**Crossing** row, picked
at a sketch point lying at the crossing, also where another tube ends there) has **Flip** and
**Gap** only: its first member stays whole (with Flip, the other tube of the pair does). Its type is
ignored; its gap stands the pieces' ends off the tube that stays whole. Edit Feature lists an
override of a crossing with no sketch point as a Crossing row with a bin; it still applies.

Tubes are split only where they are in line. Where tubes sit at different heights off the sketch plane (groups
with different offsets, or a **Rotate** move), a tube that the one staying whole doesn't cover from side to side
is not split: where the two overlap it stays one tube with a notch, and where they are clear of each other
it is left whole. **Flip** then notches the other tube, and the gap is ignored: a notch is never welded. The
rectangle round each section is what counts, so round tubes go by their full width.

Each piece is a tube of its own. The first piece keeps its line's name; a later piece is named
`<line's name> · <crossing tube's name>`. Piece names are pinned like line names, so renaming a piece
sticks. **Remove Tube** on a piece removes its whole line. Overrides name lines, never pieces: a
`corners` entry naming a piece is refused. End Cap and `names` accept pieces.

**Overlaps.** Under Auto, Mitre and Butt, two tubes of the frame whose solids still overlap
where no corner, crossing or fit joins them are resolved too: tubes in no sketch plane (pairs, 3D-sketch
lines) crossing each other or sketch tubes, and tubes that only clip each other where their lines
miss. The later of the two in laying order gives way (a piece of a crossing takes its line's place);
it is cut by the other's filled tube, only where they overlap. One piece left is a notch: the tube
keeps its name. Two or more is a split: the piece from the line's drawn start keeps the name, and each
later piece is named `<tube's name> · <name of the tube that cut it>`, its id `L>X` (L the tube's
line or pair id, X the cutting tube's; where the cutting tube is a piece of a crossing, X and the
name are its line's, so a crossing elsewhere on that line renames nothing). A piece wholly inside the
cutting tube is dropped; one that sticks out is kept. With Fit Ends to Earlier Frames, every tube
also gives way where it overlaps an earlier Frame Member's tube or a copy of one, which never changes; a
piece split off there that lies wholly past its line's start or end (a corner or a fit inside the earlier
tube built the member on through it and out) is dropped too, so nothing sticks out of the frame, unless every
piece lies past: then all are kept, as the member is never dropped whole this way. X is then `<feature id>:<member
id>` for an earlier Frame Member's own tube, so renaming that tube keeps the piece's id, or the body
name of a Move, Mirror or Pattern copy; the piece's name uses the tube's body name either way.
None leaves overlaps as they are. Split pieces behave like crossing pieces: their names are pinned
once renamed (`names` accepts `L>X`), **Remove Tube** on one removes its whole line or pair, and End
Cap goes on a piece's line end but refuses the end where it was cut ("not an open end"). To make the
other tube give way, add a `corners` entry (or `frame.multi_trim`) naming the two tubes' line or pair
ids, the one to stay whole first, or with Flip; its type is ignored, it takes no gap (an overlap is
notched, not welded), and an entry for two tubes that no longer overlap fails the frame with "A
corner override is not at a corner of the frame".

**Fit Ends to Earlier Frames** (`fit_ends`, ticked by default in the dialog, false when absent)
fits the tubes' free ends to the tubes of Frame Members made earlier in the timeline, to the Move,
Mirror and Pattern copies of those, and to this frame's own tubes laid before them. A corner that lies
inside an earlier tube, or on two of them, is fitted rather than jointed, and braces ending at such a
corner are fitted to each other. So is a corner of tubes in no sketch plane that lies inside an earlier
tube or one of this frame's own sketch tubes. On a Mitre or Butt frame only free ends (ends at
no corner) are fitted, to this frame's tubes before them in drawing order too, whether or not an
earlier Frame Member exists; None never fits. An open section's free end that meets or nears an earlier
member is built on across its open side to the leg or web beyond. So is a box tube's, round tube's or
bar's free end that, as drawn, meets an earlier open section (an angle, a channel, an I-beam), where that
changes its fit: a box tube at an angle to an I-beam lies flat on its web. Such an end that meets nothing
as drawn, however near, is left as drawn, and one meeting only earlier box tubes, round tubes or bars is
only cut. Earlier tubes are never changed. A tube whose end is fitted
so deep that its middle lies inside the earlier tube keeps what comes out of it; one wholly inside fails.

**Overrides.** Under Auto a `corners` entry may name any points where two or more tubes meet:
`members` holds 2 to 1000 distinct ids, the point-to-point tubes ending there included. Auto is in the
override type list only on an Auto frame; an Auto override on another frame builds as that frame's
type, with the override's own member order. While Corner Type is Auto the frame's Flip row is hidden,
and Flip lives on each override row.

```json
{"command": "frame.member", "params": {"sketch": "Frame", "profile": {"kind": "rect_tube", "width": 25, "height": 25, "wall": 2}, "corner": "auto", "fit_ends": true}}
```

**Known limits of Auto** (and of crossings and overlaps under Mitre and Butt). Which tube
gives way at an overlap can be set only through the command's `corners` or `frame.multi_trim`:
these overlaps usually have no sketch point to pick, so the dialog has no row for them. A tube
passing through another at a very shallow angle is cut along the whole of their overlap, so it may lose a long sliver, as cut to fit
does elsewhere. A piece cut by a copy of an earlier tube has that copy's body name in its id, so
renaming the copy unpins the piece's name. One tube cut into three or more pieces by a single other
(a tube through both flanges of a channel or an I section), or by two pieces of one crossing line, gives
its later pieces the same id: only the first one's name is pinned, and the others keep theirs unpinned.
Under Auto, a tube ending on the middle of a tube its plan doesn't fit it to (a sketch tube ending on a
pair's middle, say) touches it end on middle and keeps overlapping it, as Auto always built it. A
piece is found from its name, and the longest tube name it starts with wins, so where tube names
themselves hold ` · ` a piece can be matched to the wrong line. A name pinned to a piece stays in
`names` when only the tube that cut it is removed; it is simply unused, and no other overlap piece is given
that name. A Move, Mirror or Pattern copy of an earlier frame's tube is fitted to only while that frame still has
the original tube: once the original is removed, later frames don't fit to the copy. A copy of one piece of
an earlier frame's split tube may not be fitted to by later frames.
When
a crossing or an overlap first cuts a line, references to that line's far end (an End Cap, a face pick)
stay on the line's first piece, which no longer has that end, and fail with an error. A short piece past a
crossing keeps only what lies past the tube that stays whole: a stub wholly inside that tube is
dropped (it has no body, and its pinned name is simply unused), and a stub that comes out past it is
kept, fitted to that tube's face. Typical X braces have no sketch point where the diagonals cross, so
their Flip can only be set through the command's `corners` or `frame.multi_trim`. A fitted face is
named after the cutting tube's piece id, so its name changes if that piece's id changes. With an off-centre anchor a piece's
crossing end can reach past the whole tube, and a later frame's end landing in that sliver is fitted
to air. A copy of a piece shorter than about twice the crossing tube's width may not be recognised as
a tool, and a later frame's end meeting it is left overlapping. A frame has at most 1000 members,
counting pieces. A flat end meeting a round tube's seam in some layouts is refused by the kernel with
an error. A member's face numbers can change when its line moves, because the kernel's face order
follows placement; faces fitted against a reversed tube can be renamed if its direction flips. A
brace landing at a very shallow angle can leave a small step.

## Multi-trim and the weld gap

**Multi-trim** is how a Frame Member cuts a tube by the shapes of other tubes: the cuts at corners,
copes, ends fitted to a tube's middle or where three or more end, the pieces at crossings, the
notches and splits where tubes overlap, and the ends fitted to earlier frames. It is SolidCraft's own
code in `crates/doc` (`frame_multi_trim.rs`). A frame stays one timeline entry: only the corners you
change are saved (Corner Overrides), and the frame works out every other corner each time it
rebuilds, so sketch edits keep working. `frame.multi_trim` (below) changes one corner of a frame.

**Gap** (`gap`, the row under Fit Ends to Earlier Frames and Coped; a length or an expression,
default 0) leaves room for a weld at every welded end. It must be 0 to 1000 mm: "`gap` must be
0…1000 mm, not 1200 mm". Members that run through keep their length; only the ends that meet another
member move back:

| Joint | With gap g |
|---|---|
| Mitre | each cut plane moves g/2 back along its member, measured square to the mitre plane |
| Butt | the butting member's cut moves g away from the member that runs through |
| Auto's angled butt | the long tube keeps its square cut; the short tube's cut moves g back |
| Butt with Coped | the butting tube is cut by the other tube's real outline grown outward by g |
| An end on another tube's middle, the fitted tubes where three or more end, Fit Ends to Earlier Frames | the end is fitted to the other tube's outline grown outward by g |
| Pieces where tubes cross | their ends are fitted to the outline of the tube that stays whole, grown outward by g |
| Overlap notches and splits | no gap |

A grown tube's own cut ends move out by g as well, so the clearance is g all round, also next to
that tube's cut face. On a 600 × 400 Mitre rectangle of 45 mm square bar, gap 3 makes every bar
3√2 ≈ 4.24 mm shorter (1.5√2 at each end); on a Butt rectangle, gap 2 leaves the two 600 mm bars as
they are and makes the 400 mm bars 4 mm shorter. With Fit Ends to Earlier Frames, a frame's ends stand
off the earlier frames' tubes by its own gap. The row is greyed under None, which cuts nothing. A gap
that leaves a member no length fails as any over-cut member does ("the member on line `id` was cut
away completely"), and an outline that can't grow by the gap (an inside corner rounded less than the
gap, or an arc meeting a side at a sharp corner) fails with "not supported yet: a weld gap of 20 mm
round this member profile…". At gap 0 every frame builds exactly as before.

A corner override's own **Gap** (`gap` on a `corners` entry; empty: the frame's) takes precedence at
its corner: at a crossing it stands that crossing's pieces off, and where three or more end it also
stands the fitted tubes off. An override of tubes that overlap takes none: "A corner override of
tubes that overlap takes no `gap`: an overlap is notched, not welded".

**Member order.** An override is saved as `{"members": [{"line": "l1"}, {"line": "l2"}], "kind":
"butt", "gap": "2 mm"}`: its members in order (a line's id or a pair's `pair1`…), its `kind` (`auto`,
`none`, `mitre` or `butt`), and its `gap` and `coped` only when it has them. The order is fixed and decides the
build, whatever later sketch edits do to the members' lengths:

- Two members: the first runs through a Butt (coped or not) and is Auto's long tube at a butt or
  angled butt. A Mitre ignores the order.
- Three or more: the first two make the corner, in that order; the rest are fitted in laying order,
  whatever order they are listed in.
- A crossing: the first stays whole and the others are cut into pieces.
- An overlap: the first stays whole and the other gives way.

`kind: auto` is the frame's own type at that corner (Auto's table on an Auto frame) with this order.
A crossing's or an overlap's kind is ignored: only its order counts. Corners nobody overrode keep the
frame's own rules, the frame-wide **Flip** included.

**Flip** on an override is given, never saved. `frame.member`'s `corners`, `frame.multi_trim` and
`timeline.edit` take `flip` on an entry: the members are put in the order the frame's rules give
them now (the member that runs through or stays whole first) and, with `flip: true`, the first two
swapped. An entry without `flip` is saved in the order given. A member may also be written
`{"feature": …, "line": …}` (in `frame.multi_trim` and `timeline.edit`; a new frame has no name
yet): the frame's own name is dropped as the override is saved, and another frame's is refused ("not
supported yet: a corner with a member of another frame"). A design saved by a test build of this
change still opens: a member given as a bare id reads as `{line}`, `corner` as `kind`, `coped_butt`
as Butt with Coped ticked, and a saved `flip` is dropped, the members keeping their written order
(flip such a corner again where it needs it).

**`frame.multi_trim`** (Multi-Trim Corner; no ribbon button, as the dialog's Corner Overrides rows
are its UI) sets, changes or removes one override of a Frame Member in place, as one undo step:

```json
{"command": "frame.multi_trim", "params": {"feature": "Frame Member1", "members": ["l3", "l7"], "kind": "butt", "flip": true, "gap": "3 mm"}}
{"command": "frame.multi_trim", "params": {"feature": "Frame Member1", "members": ["l3", "l7"], "remove": true}}
```

- `feature`: the Frame Member, by id or name.
- `members`: 2 to 1000 line or pair ids (or `{feature?, line}`), in order, which must meet at a
  corner, crossing or overlap of the frame ("a corner override is not at a corner of the frame"). A
  piece of a crossing (`L>X`) is refused, as in `frame.member`: name its line.
- `kind`: `auto` (the default), `none`, `mitre` or `butt`. `flip` and `gap` as above. `coped`: a butt
  here copes the butting tube, and every further member fitted there (default: the frame's `coped`).
- `remove: true` takes away the override of these members (in any order), and the corner goes back
  to the frame's own rules; `kind`, `flip`, `gap` or `coped` with it is refused. It also removes an override
  whose members no longer meet after a sketch edit.

It replaces the override of the same members (in any order) or adds one, and returns the edited
feature as `frame.member` does.

In the dialog, the frame's **Gap** sits under Fit Ends to Earlier Frames and Coped, and each picked
Corner Overrides row has a **Gap** of its own, empty for the frame's (shown as its hint). Rows listed
with only a bin have none: an overlap takes no gap, and an X-brace crossing's, or that of a corner of
pairs or of a 3D sketch with no sketch point to pick, is set with `frame.multi_trim`. A row's **Flip**
shows ticked when its saved order differs from the order the frame would choose now: after a sketch
edit that changes which member is longer a row can show ticked, and its saved order still holds. A
row whose Flip is left alone goes back in its saved order on OK.

## Mounting plates and bolted end plates

In **Weldments > Create > Mounting Plate**, select a planar member end, including the
ring at a hollow tube's opening. Choose a rectangular or round plate, its dimensions,
thickness, offsets and rotation, and optional four-hole rectangular or bolt-circle patterns.
The plate is a separate body; its holes do not drill the member. Preselection, live preview
and Edit Feature work as for a frame member.

The plate centres on the current face's area centroid and follows its persistent identity.
A lost support produces an error rather than attaching to a nearby member. See the
[Mounting Plate command guide](book/command-guides/frame.plate.md) for `frame.plate`,
placement axes, expressions and hole-pattern limits.

## frame.member

- `sketch`: the frame sketch. `lines`: the curve ids to lay members on (2D or 3D sketch
  lines and circular arcs), each once; left out, every straight line drawn in the sketch: not construction, not
  projected or otherwise linked (a sketch on a face projects the face's edges; they are
  references, not members), and with a length.
- `continuous`: false by default. When true, explicitly selected `lines` form one physical
  member, in path order. Their ends must meet within 0.000001 mm and their tangents within
  0.000001 rad. Open line/arc paths are supported; splines and closed members are refused.
  The section starts with the orientation below and rotates through each bend, carrying that
  orientation into subsequent straights and bends in other planes. A bend whose axis crosses
  the anchored section is refused. This models nominal geometry, not tube deformation or springback.
- `profile` (a built-in profile) or `profile_sketch` (a sketch), one of them. A profile sketch's
  section is its material as nested loops alternate (an outline is material, a loop inside it a
  hole, a loop inside that material again), so two circles make a tube; pick other regions with
  `profiles` as `solid.extrude` takes them. Like `solid.extrude`, only what was drawn counts:
  projected edges are left out unless the drawn curves make no profile. It must be one piece.
- `anchor`: the profile point on the line: `origin` (the default: a built-in profile's centre, a
  profile sketch's origin), `center` (of its bounding box), `centroid`, or a corner or edge middle
  of its bounding box (`bottom_left`, `top`…).
- `locate`: `[x, y]`, the profile point on the line in mm from the built-in profile's own origin (a
  bar's or an angle's bottom-left corner, the middle of a channel's web back, the centre of the
  others; a profile sketch's origin). It takes precedence over `anchor`. A bounding-box anchor moves
  with the section when its size changes; a located point does not, so a member stays attached at
  the same point of its section (`[0, 0]` keeps an angle's heel on the line whatever its leg
  lengths). Edit Feature keeps it.
- `offset`: `[a, b]`, how far the profile is moved from its `anchor`, in mm along its own axes as
  drawn (Offset A and Offset B). It is measured from the anchor at every rebuild: a beam whose top is
  30 mm below its line (`"anchor": "top", "offset": [0, -30]`) stays there when its height changes.
  Give `locate` or `offset`, not both.
- **Orientation**: the profile's y points up (world +Z) as far as the line allows and its x is
  square to the line and to y (x × y runs along the line, so on a line along +X the profile's x is
  world +Y); a vertical member's x is world +X. `angle` (an angle expression) turns the profile
  about the line, counter-clockwise looking back from the line's end; `mirror` mirrors it across
  its y axis first. A line leaning less than 10⁻⁶ rad from vertical counts as vertical, so
  rounding in a 3D sketch never turns a post a quarter turn.
- `up`: `X`, `-X`, `Y`, `-Y`, `Z` or `-Z`, the world axis that is up for the profile (default `Z`,
  saved only when it is not). A part drawn with Y up takes `Y`: its members need no `angle`, and
  lines along Y are its vertical members, their x along world X (world Y when X is up).
  Under Auto, a member whose section Auto lines up (one in a sketch plane, or in a chain of
  members in one plane) takes that plane's normal as up instead (see Auto).
- Bodies are named after `body_name`, or the standard size (`RSC 203x89`), the profile
  (`Rect Tube 40x40x3`) or the profile sketch, then numbered on past names already taken (`(2)`, `(3)`…). Each member's name is kept
  with its line (the feature's `names`), so deleting or adding a line, or deleting another
  feature, leaves the other members' names alone; `body.rename` renames a member on its line.
  `names` (`{line id: name}`) gives names to keep, as Edit Feature (`timeline.redefine`) passes
  them unless the edit changes `body_name`.
  A continuous member uses `names: {"$path": "Main hoop"}` so its name survives reversing
  the path or changing the first selected segment.

- `groups` (`[{lines, anchor?, locate?, offset?, angle?, mirror?, body_name?}]`): several groups of lines
  in the feature's one profile, each placed and named its own way. Each group lists its lines, and
  no line is in two groups. With `groups`, give `lines`, `anchor`, `locate`, `offset`, `angle`, `mirror`
  and `body_name` in each group, not beside them. A feature with one group saves as before, so designs without
  groups don't change. `corner`, `corners`, `flip`, `fit_ends`, `coped` and `gap` stay beside the
  groups and finish the whole frame (a `corners` entry may list lines of different groups); with
  them every group has the same `mirror`.
- **End finishes.** Each build records how it finished both ends of every body it made, at its line's start and
  end (`ModelState::member_ends`, by the feature): `plane` (a mitre, butt or angled butt cut, set back by the
  weld gap: its origin and its normal, pointing into the member), `coped` (a Coped Butt's short tube), `fitted`
  (cut to the tubes it meets: a butt's short tube under Auto, a T-junction, a third end at a point, a crossing,
  an end fitted to an earlier frame, or the end of a piece where an overlapping tube split it) or `square`. A cut
  list reads its end angles from it. An overlap notch is not recorded, nor an end an overlap cuts away: that
  end keeps its own finish. Later features leave the original end cuts in place on this record.
  Trim/Extend stores the current end planes separately on the member record
  (`ModelState::frame_member`, normals out of the member). For a fitted end, the plane locates
  its tip and the member record also keeps the cut needed to rebuild the fit. Stock along a path
  or an arc records no ends.

### A bent chassis tube

Draw a line from `(100, -200)` to `(100, 0)`, a quarter-circle arc with centre `(0, 0)` from
`(100, 0)` to `(0, 100)`, and a line to `(-300, 100)`. With those curve ids `l1`, `a1`, `l2`:

```json
{"command":"frame.member","params":{"sketch":"Chassis","lines":["l1","a1","l2"],"continuous":true,"profile":{"kind":"round_tube","diameter":20,"wall":2},"body_name":"Main hoop"}}
```

The result is one tube, with two straight lengths of 200 and 300 mm and a 100 mm centreline
bend radius. Its nominal centreline length is `500 + 50π` mm. Grouping three separate
members or combining their solids does not record this continuous manufacturing path.

Bend-list output is a subsequent fabrication step tracked under #9795. Straight cylindrical
terminals of continuous round-tube members support retained copes and DXF templates, above.

Every built-in profile is SolidCraft's own parametric definition, built in code
(`solidcraft_doc::frame`). Standard steel sizes (below) fill in a profile's dimensions from a
published table; for other stock you give the dimensions of what you buy. Any other section, a
vendor's aluminium extrusion for example, comes from a sketch: draw it or insert the vendor's DXF.

## Material

`frame.member` and `frame.end_plate` take a `material`, by the name `material.list` gives it, or an
`entry`, a library material's id, which is copied into the design with a receipt in the same undo
step. The feature keeps it, so a piece the frame gains later (a cut, a longer line, another end) has
it too.

```json
{"command": "frame.member", "params": {"sketch": 1, "profile": {"size": "SHS 100x100x5"}, "material": "Steel"}}
```

A body's material is the first of these that is there:

1. its own (`material.assign`), `Default` included on a body of a frame or a connector;
2. for a copy, the material of the body it was copied from;
3. the one its Frame Member or Endplate Connector gives. A connector's `"member"` gives each plate
   its own member's material;
4. the default.

- Left out, a Frame Member's material is not set and its bodies weigh as the default. A new Endplate
  Connector's is `"member"`.
- `null` is not set. An edit (`timeline.redefine`) that leaves `material` and `entry` out keeps the
  feature's; one that gives `null` clears it.
- A material called `member` is given as `{"named": "member"}`, which works for any name.
- `material.assign` with `follow: true` takes a body's own material away, so that it has its frame's,
  connector's or source body's again. It is refused for a body that comes from none.
- `material.delete` counts the features that use a material; with `replace` they get the new one.
- A connector saved before this has no material and stays that way: its plates weigh what they did.
  Give it `"material": "member"` to have them follow their members.

### In the dialogs

Frame Member has a **Material** row under the section, and Endplate Connector one under its placed
ends. The list is searched by typing. It has *Same as member* (Endplate Connector only), *Not set*, the
materials in this design, those starred or used lately, and the library's, each with its density and,
where its card has one, its yield strength.

- A first frame starts as *Not set*; the next one starts with the last frame's material.
- A new connector starts as *Same as member*. The line below says what that comes to, such as
  "S355J2 on 3, S275JR on 1" when its members differ.
- Editing a frame says how many members have a material of their own. *Use the frame's material for all*
  takes those off on OK.
- The preview doesn't show the material: a library material is copied into the design by OK, and one
  Undo takes back the edit and the copy.
- A saved material that is no longer in the design is named as missing, and doesn't stop other edits.

Physical Material on a frame's or connector's body, or on a copy, starts its list with *From the
frame*, *From the connector* or *From the original* and the material that gives. Choosing it takes
the body's own material off.

## End caps

**End Cap** (WELDMENTS › CREATE, `frame.end_cap`) closes open ends of members with plates, one
separate body per end, named after the member (`Post End Cap`). Pick a complete flat end face
square to the member's line. An open end can still take a cap after a square trim,
including a trim to several rails with a gap for the plate. A level patch
on a ridge or valley cut covers only part of the section and cannot take a cap. You can still
cap the other end if it is open and square. A mitre, a cope and the butting member's end
at a Butt corner are refused.
Curved or multi-piece continuous members are refused until End Cap supports their transported
terminal frames. A continuous member consisting of one straight line retains both open ends.

- The plate covers the outside of the profile: on a closed section (a square or rectangular
  tube, a pipe, a bar) it is the profile's outer outline; on an open section (an angle, a
  channel, a beam, an extrusion with slots) it is the profile's outside edges with their rounds
  and chamfers, and each inward stretch (a slot, between flanges) is closed straight across
  along the rectangle round the profile, so the whole end is closed.
- **Offset** sets the plate in from that outside edge: tick it, then give the inset as a
  **Ratio of thickness** (0.5 puts a 6 mm cap 3 mm in from the edge) or a **Length**. Unticked,
  the plate is flush with the outside of the profile. A rounded corner keeps its rounding less
  the inset; a corner rounded less than the inset becomes sharp.
- **Thickness** is the plate's thickness. **Outward** puts it past the end, so the frame gets
  longer by the thickness; **Inward** cuts the member back by the thickness and puts the plate
  where the end was, so the frame keeps its length.
- **Corner Chamfer** cuts each outside corner along both edges, measured from where the edges meet. On a
  rounded corner it must be at least the rounding, which it cuts away; a round cap has no corners
  to chamfer.
- Caps follow the member: change its profile, its line or the frame sketch and they move and
  resize with it. Renaming the member keeps them. A cap whose member or face is gone reports an
  error instead of picking another end.
- Caps follow any outline of lines and arcs. On an open section the chamfer cuts the
  plate's outside corners. An inset that leaves no plate is refused, as is a chamfer longer than its
  edges allow.

```json
{"command": "frame.end_cap", "params": {"faces": [{"face": [18.5, 0, 300], "body": "Post", "index": 7}], "thickness": 6}}
{"command": "frame.end_cap", "params": {"faces": [{"face": [18.5, 0, 0], "body": "Post", "index": 6}], "thickness": "cap_t", "offset": 2, "chamfer": 4, "direction": "inward"}}
```

`faces` are picks as the view makes them: a world point on the face, its body and face index
(`path` for a face in another occurrence). Give the inset as `offset` (a length) or `ratio`, not
both. **Edit Feature** reopens the dialog with the faces and values.

## A member's own turn

In **Edit Frame Member**, each line of the Path list has a small angle box and a ↻ button: the box
is that member's own turn and ↻ turns it another 90°. A turn other than 0 shows in the accent
colour. The command takes it as `turns`, by line or pair id, in degrees, and saves it in the
feature, so it lasts through save, undo and edits.

- The row's turn is **about the centre of the profile's box**, as Rotate Member turns a member: the
  member stays where it is, and a channel turned 180° keeps its place with its open side flipped.
- The group's **Angle** turns the profile **about the anchor** (the point on the line). The two
  orientations add, but the pivots differ: with an anchor off the centre, a 90° row turn moves the
  section off its line's corner.
- The turn is applied before corners, crossings and fits, so members that butt, mitre or are
  fitted against the turned member meet its real faces; Trim/Extend, Fit Ends to Earlier Frames and
  the Endplate Connector see it turned. A Rotate step's turn adds to it.
- Straight members only, as for Rotate Member: a turn on an arc, or on a continuous member other than one straight line,
  is refused (not supported yet), and the dialog shows no box on arc rows or a continuous member's rows.

```json
{"command": "frame.member", "params": {"sketch": "Frame", "profile": {"kind": "channel", "height": 200, "width": 90, "web": 7, "flange": 14}, "anchor": "top_right", "turns": {"l1": 180, "l3": 180}}}
```

## An end plate's own turn

In the **Endplate Connector**, each **Member Ends** row starts with its plate's name and has a small angle box and a ⇅ button: the box is
how far that end's plate is turned, and ⇅ flips it 180° (again puts it back). A turn other than 0 shows
in the accent colour. The command takes it as `turn` on a pick in `faces`, in degrees, and saves it with
the end, so it lasts through save, undo, edits and Split.

- The end plate and its face plate turn together with their holes, in the plane of the end, **about the
  profile's centre**, anticlockwise seen from outside the member. The member stays where it is, and the
  Mating Surface's holes go with the plate.
- Turned plates stay in the same type, with the same mark and numbers: one plate to cut, mounted another
  way round.
- A turned plate that no longer covers its member, or has a hole on the member's steel, is built, and
  named under the checks.
- The Edit Plate sketch shows the plate as drawn; when the first end is turned, its profile is shown
  turned behind it.

```json
{"command": "frame.end_plate", "params": {"faces": [{"face": [18.5, 0, 300], "body": "Post", "index": 7}, {"face": [18.5, 0, 0], "body": "Post", "index": 6, "turn": 180}]}}
```

## Rotate Member

**Rotate Member** (WELDMENTS › MODIFY, `frame.rotate_member`) turns one member about its own line
after the Frame Member is made: pick a flat side of the member, then give the **Angle**, or pick a
line for **Parallel To** and the side is turned to lie parallel to it. The member spins about the
centre of its profile's bounding box, so it stays where it is.

- `angle` is the turn to, counter-clockwise looking back from the line's end, measured from the
  profile as the Frame Member laid it (0 leaves it as laid). It is a number or parameter
  expression, so a parameter can drive it.
- **Parallel To** is worked out once, when you pick the line, and stored as that number. It is not
  a lasting constraint: moving the picked line afterwards does not turn the member again. The line
  may be a straight edge, a sketch line or an axis; a line along the member, or a curve, is refused.
- A side can lie parallel to a line in two ways, 180° apart. The command takes the one nearest the
  member's current turn; to get the other, type the angle yourself and add 180.
- **Line 1** and **Line 2** move the turned member square to its own line, without tilting it, until its outside just
  touches both, seen along the member. It stays on the side of each line its centre is on. With only one of them
  picked, the Parallel To line is the second; with no Parallel To either, the member moves straight to the one line.
  The outside is the profile's real outline, rounded corners included. Lines that are parallel, run along the member
  or pass through its centre are refused.
- The move is worked out once and stored as **Move Across** and **Move Up**, along the profile's x and y as they lie
  before this turn; the lines are not stored. Edit the two lengths, or set them to 0 to put the member back on its
  line. Its corners, trims, end caps and connectors follow it.
- Each OK adds one **Rotate** step to the timeline after the Frame Member. A later step for the
  same member wins over an earlier one, its move included. A step whose angle or move does not evaluate reports its error
  alone, and the member stays as the steps before it left it.
- Names don't change: the member keeps its body name, and its end caps and other references follow.
- Members inside components are not supported yet: the command refuses a member in another
  component or in a placed occurrence.

```json
{"command": "frame.rotate_member", "params": {"face": {"face": [20, 0, 150], "body": "Post", "index": 4}, "angle": "30 deg"}}
{"command": "frame.rotate_member", "params": {"face": {"face": [20, 0, 150], "body": "Post", "index": 4}, "parallel_to": {"sketch": "Ref", "curve": "ref"}}}
```

`face` is a pick as the view makes it (a world point on the face, its body and face index);
`parallel_to` is a `{sketch, curve}` line or an edge or axis pick. Give `angle` or `parallel_to`;
when both are given, `parallel_to` wins. `line_1` and `line_2` take the same picks as `parallel_to`; without them
`move_across` and `move_up` give the move (default 0). **Edit Feature** reopens the step with its angle and move.

## Trim/Extend

**Trim/Extend** (WELDMENTS › MODIFY, `frame.trim`) moves the ends of members to what they meet.
It accepts straight members, including pieces split at crossings and members with joints, fits
or copes made by **Frame Member**. You can pick these as members to trim or as targets.

- **Another member** gives a flat butt joint. Its line and profile determine the side, so the
  joint follows sketch and parameter edits. Widen the frame and the rails between the posts grow
  with it. Several members meeting at a corner can shape one end together.
- **A plane or a planar face**: an origin or construction plane, or a flat face of any body. A
  face that slants across the member cuts its end at that slant. A face is attached as a sketch on
  it is, so the trim follows the face: make the plate under a post thicker and the post stands on
  its new top.
- **A straight line**: a straight model edge (a member's too), a sketch line or an axis. The end is
  cut in the plane through the line that comes nearest square to the member: square to it when
  the line is, otherwise slanted through it. Trim a tube that meets an I-beam at an angle to the
  edge along the beam's web and its whole end lies on the web.
- **A point**: a vertex (a member's corner too), a sketch point, a construction point or the
  origin. The end is cut square to the member through the point.
- **A curved face or a body**: the end is run on past it and cut by the face's surface, or
  coped to the body's real shape.

An end short of its target grows to it. The member keeps its body name. You can butt cross
members against rails that you have already trimmed to the posts.

```json
{"command": "frame.trim", "params": {"members": ["Rail", "Rail (2)", "Rail (3)", "Rail (4)"], "to": ["Post", "Post (2)", "Post (3)", "Post (4)"]}}
{"command": "frame.trim", "params": {"members": ["Brace"], "to": {"plane": {"face": [0, 200, 500]}}, "gap": "1.5 mm"}}
{"command": "frame.trim", "params": {"members": ["Tube"], "to": {"line": {"edge": [400, 2.25, 38.5]}}}}
{"command": "frame.trim", "params": {"members": ["Rail"], "to": {"point": {"construct_point": "Stop"}}}}
```

- `members`: the members to trim, each a member's body name or `{feature, line}` (its Frame Member
  feature and its line's id). A trim keeps them by feature and line, so renaming a member or its
  feature keeps the trim.
- `to`: what to trim them to, one or a list: a member (its body name, or `{member, side}` with
  `side` one of `right`, `left`, `top`, `bottom` of its profile; by default the side the trimmed
  member meets), or `{plane}` as `sketch.create` takes it (`XY`, a construction plane,
  `{origin, normal}`, or `{face: [x, y, z]}` for a planar face, with `body`, `index` and `path` for
  the exact face picked), or:
  - `{line: …}`: a straight line, as `construct` reads one: `{edge: [x, y, z]}` (a straight model
    edge through or nearest the point), `{sketch, curve}` (a sketch line) or `{axis: name}`;
  - `{point: …}`: a point, as `construct` reads one: `{vertex: [x, y, z]}`, `{sketch, point}`,
    `{construct_point: name}`, `{type: "origin"}` or a snap point;
  - `{surface: {face: [x, y, z]}}`: a face, flat or curved, whose surface cuts the end;
  - `{body: name}`: a body (a member's too) the end is coped to.

  Edit Feature gives saved lines and points back as saved (`{type, …}`), and takes them so.
- `end`: `auto` (the default: for each target, the end of the member nearer it), `start` or `end`.
- `gap`: the weld gap between each end and its target, a length expression (default 0, at most
  1 m).

For a single member target the line through the middle of the trimmed profile must pass
through the target's profile box within its length. When you select several rails, the
section can reach a corner or an adjacent parallel rail even if its middle line misses one rail.

- Level rails, including pipes, can share one cut. A picked planar face, plane, named
  side, straight edge or point sets the furthest the post can extend, allowing for
  the weld gap. For example, pick the top edge of a drilled rail and a pipe beside
  it. The post stops at the edge unless it needs to stop sooner to clear the pipe.
  On a sloping face, side, edge or plane, the cut keeps the slope and moves back
  only as far as needed to keep the gap. For example, a cut that rises toward
  a spliced square tube stays in place if it clears both lengths by at least
  the requested gap.
- A post on a beam stops on the beam when the legs end below it. A lower joint or a
  neighbouring ridge that just touches the cut at its crest leaves that cut in place.
- A diagonal brace can butt against a split rail even where its wall thickness or size
  changes. The cut must clear both lengths and any other member selected at the joint.
- At a mitred ridge or valley with flat sides the cut follows the exposed planes. The gap
  moves each plane along its normal. At a butt or an unmitred ridge one supporting plane
  can stop the post clear of the other rail. At a joint with rails running in different
  planes, a square cut can seat the post on the first material its walls reach.
- At a straight splice between two pipes of the same diameter on one axis, older trims
  keep their flat tangent cut. Sketches and End Caps stay on the original face. A new
  trim to both lengths can follow the cylinder when the post crosses the splice at right
  angles and fits strictly inside the pipe's width. A centred post as wide as the pipe
  or wider stops flat. A rectangular tube also keeps a flat foot if the splice crosses
  only its rounded corners.
- At a mitred pipe corner the lengths change direction. The cut can use a flat butt
  or two supporting planes. Sloping pipes without a shared seat can require separate trims.
- For a sketched oval or upright slot with no flat side facing the post, Trim/Extend
  uses the ordinary profile box. The middle line must meet the chosen length.
- Picking whole bodies explicitly requests a cope. Two flat-sided frame bodies can supply
  a pair of cutting planes across the section. You can trim that planar fit again.
  Separate partial body cuts that would leave material sticking past the rails are refused.

On plain and jointed members, trimming a fitted end again replaces that cut. Trimming the
opposite end keeps the fit. A warning names targets that no member in the batch used,
including a rail that lies short of a common flat cut.

A trim is refused when a member meets none of the targets, when the same end needs incompatible
cuts, when a chosen side faces away, or when a line target runs along the member or is curved.
A single body or surface must cut across the whole section.

A body changed after its member was made cannot be trimmed or used as a member target.
This includes drilling, symmetric rotations that leave the outline unchanged, transfers to
another component and free-form copes to a body or surface made by Trim/Extend. Trim before those
steps, or pick a planar face to follow the modified target. Members in another component
are unsupported.

### The Trim/Extend dialog

- **Members**: pick the members to trim (their bodies or faces of them).
- **To**: what each pick means:
  - a member's body, or a face of an unmodified member: butt that member;
  - a face on a modified member or on any other body: that face's plane, or its surface when it
    is curved;
  - a body that isn't a member: coped to it;
  - a straight edge, of a member or any other body: that edge's line; a curved edge of an
    unmodified member: butt that member;
  - a corner (vertex), of a member or any other body: that point;
  - a window: the edges it takes are lines, except that several edges of one unmodified member
    are that member, so a window over the posts butts the rails against them;
  - a plane, a sketch line or axis, a sketch or construction point: the plane, line or point.
- **End** (Nearer End, Start, End) and **Gap** as above.
- **Edit Feature** reopens the dialog with the trim's picks and values. Targets a pick can't show
  (a member's chosen side, a face, a line, a plane given by its origin and normal) are listed as **Keep:
  n more targets**, kept while ticked; untick it to drop them all and pick again.

## Built-in profiles

A profile is JSON with a `kind` and its dimensions, each a number in the design's units or a
length expression over its parameters (`"tube_wall"`, `"2 in"`): a member follows a parameter
change like any feature. Dimensions marked *optional* default from the profile's size when left
out, made smaller where a thick section leaves less room for a radius;
`frame.profile.properties` returns the profile in millimetres with every default written out.

| Kind | Required | Optional (default) |
|---|---|---|
| `bar` | `width`, `height` | `corner_radius` (0) |
| `round_bar` | `diameter` | |
| `rect_tube` | `width`, `height`, `wall` | `outer_radius` (2 × wall), `inner_radius` (outer − wall) |
| `round_tube` | `diameter`, `wall` | |
| `angle` | `width` (leg along x), `height` (leg along y), `thickness` | `root_radius` (thickness), `toe_radius` (thickness / 2); together at most the shorter leg's inside length |
| `channel` | `height`, `width` (flange length), `web`, `flange` (thicknesses) | `root_radius` (web, at most the room in a flange and half the web's inside height), `toe_radius` (0), `flange_slope` (0: parallel flanges) |
| `i_beam` | `height`, `width`, `web`, `flange` | `root_radius` (web, at most the room in a flange and half the web's inside height) |

The profile's bounding box is centred on its origin, x across and y up. Angles have their heel at
the bottom left; channels open towards +x.

`flange_slope` is an angle (a number of degrees, at most 20) that tapers a channel's flanges,
thicker at the web, as on taper flange channels: `flange` is then the thickness at the middle of a
flange's inside length, between the web and the toe, as their tables give it.

## Standard steel sizes

`{"size": "RSC 203x89"}` is a profile too: the named size with the dimensions its standard
publishes, given alone (a size with dimensions is refused). Spacing, case and `×` don't matter,
a channel's mass may follow (`RSC 203x89x30`), `EA` or `L` name equal angles (`L 60x6` is
`RSA 60x60x6`), an `RSA` or an `L` with unequal legs is the UA it is, `HE 200 A` (as EN 10365
writes it) names `HEA 200`, and a square named as an RHS is found as the SHS it is. The design
saves the size's dimensions beside its name, so it keeps its section whatever later tables say,
and members are named after the size.

| Family | Kind | Standard | Example |
|---|---|---|---|
| RSC | `channel`, 5° flange slope | BS 4-1:1993 taper flange channels (withdrawn) | `RSC 203x89` |
| PFC | `channel` | BS 4-1:2005 parallel flange channels | `PFC 200x90x30` |
| RSA | `angle` | BS EN 10056-1 equal angles | `RSA 50x50x5` |
| UA | `angle`, the long leg its height | BS EN 10056-1 unequal angles | `UA 100x50x8` (long leg × short leg × thickness) |
| SHS, RHS | `rect_tube`, corners 1.5 × wall outside and 1 × wall inside | BS EN 10210-2 hot-finished | `SHS 100x100x5`, `RHS 200x100x6.3` (depth × width) |
| CHS | `round_tube` | BS EN 10210-2 hot-finished | `CHS 42.4x3.2` |
| IPE, HEA, HEB, HEM | `i_beam` | EN 10365 parallel flange I and H sections | `IPE 200`, `HEA 200` or `HE 200 A` |
| UPE | `channel` | EN 10365 parallel flange channels | `UPE 200` |
| UPN | `channel`, 8 % flange slope (4.5739°) up to UPN 300, 5 % (2.8624°) above | EN 10365 taper flange channels | `UPN 200` |

The European sizes are named by their designation, not their depth: an `HEA 200` is 190 mm deep
and an `HEM 200` 220 mm. A UPN's `flange` is a channel's own, the thickness at the middle of the
flange's inside length. The tables give the 8 % sizes' thickness half the flange width from the
back of the web instead, so `frame.profile.properties` shows a UPN 200's flange as 11.16 mm, not
the table's 11.5: the same section, measured 4.25 mm further out. The 5 % sizes' tables give it
where a channel does.

`frame.profile.list` lists every size by name with the table its dimensions were read from; each
size's built section is within 0.5 % of the area that table gives.

Dimensions are refused, with the dimension named, when they are not finite, are outside
0.01 mm–10 m (radii: 0, or 0.01 mm–10 m), or do not fit: a wall of half the tube or more, a radius
given larger than the room for it.

## Commands

- `frame.profile.list` `{family?}`: every kind, its dimensions and a working example; and the
  standard sizes by name, family by family.
- `frame.profile.properties` `{profile, density?}`: the section, worked out exactly from its lines
  and arcs: `area` (mm²), `centroid` (mm from the bounding box centre), `ixx`, `iyy`, `ixy` (mm⁴
  about the centroid), `width`, `height`; with `density` (kg/m³), `mass_per_m` (kg/m); `size` when
  the profile is a standard size.
- `frame.profile.insert` `{profile, at?, anchor?, angle?, fixed?, sketch?}`: draws the profile into
  the sketch being edited, its `anchor` point (`center`, `centroid`, or a corner or edge middle of
  the bounding box such as `bottom_left`) on `at`, turned by `angle` radians. The curves are locked
  (`fixed`, default true) so solving the sketch keeps the shape. The outline and each hole are
  separate sketch regions: extrude the material region (pick it with `profiles: [{point}]`).

```json
{"command": "frame.profile.insert", "params": {"profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}, "at": [0, 0], "anchor": "bottom_left"}}
```

## Gussets

**Weldments › Create › Gusset** (`frame.gusset`) adds a separate reinforcing plate between two planar support faces. Select the faces in order, enter the two leg lengths and thickness, and use the preview to check placement. The window opens with legs of 75 mm and a thickness of 6 mm. Once both faces are picked it makes each of them no larger than fits there, until you type your own. A triangular outline uses zero outer clipping; **Clipped Tips** cuts equal distances from the two outer tips. **Corner Relief** removes the inside vertex, leaving room at the existing weld corner. The plate is named **Gusset**, then **Gusset (2)** and so on, unless you give it a name.

The legs follow the selected faces into their outward-facing joint space. This also supports non-right-angle joints. The three thickness-placement icons show the plate on the negative side, centred on the gusset plane, or on the positive side. Click an icon to update the live preview; the selected button stays highlighted and its tooltip names the placement. Positive direction is the cross product of the first and second support normals; swapping supports reverses it. **Joint Offset** moves the plate along that direction from the centre of the faces' common span.

```json
{"command":"frame.gusset","params":{"supports":[{"body":"Post","index":2,"face":[20,0,100]},{"body":"Rail","index":5,"face":[100,0,40]}],"leg1":"80 mm","leg2":"100 mm","thickness":"6 mm","relief":"10 mm","clip":"0 mm","placement":"center","offset":"0 mm","body_name":"Joint plate"}}
```

Face indices in this example are illustrative: obtain the current exact picks from selection or `model.faces`. The saved feature holds persistent face identities, not those transient indices. Length numbers use the design unit; picked point coordinates are world millimetres. Every length can instead be a parameter expression.

The entire contact strip must fit on material on both finite faces. Oversize legs/thickness, holes crossing a contact strip, parallel faces and lost or replaced supports return an error. The supporting bodies stay separate and unchanged; the gusset is not a weld or a strength calculation. The first tool requires planar faces. Curved/coped supports and fastener patterns remain separate work.

Edit Feature restores both exact picks and dimensions; preview, undo/redo and save/reopen use the same command. Frame-member supports also retain the producing sketch line, so another line cannot silently take over an attachment through a reused body name.

## Joint plates

`frame.joint_plate` lays a flat plate over the frame members meeting at a joint, such as the node
of a truss where braces meet a chord. Pick a planar face of one member on the side the plate goes,
and the 2 to 6 member bodies meeting there. The plate sits on the highest member face; its outline
runs from member to member, each corner `reach` from the joint along its member. With
`sides: both` a second plate goes under the lowest face. A member whose face stops 0.5 mm or more
short of a plate gets a packer filling the gap; a thinner gap gets none and is reported. Hole
lines along each member (`lines: one|two`) are cut through the plate and the packers, and
`fit_holes` sets each member's reach to the shortest that fits that many holes. A member's holes
stop `edge_distance` short of its own end, where the plate reaches past it. One feature can
plate up to 64 joints; the bodies are named `Joint plate`, `Joint plate (2)`… with each joint's
packers, `Joint plate packer N`, after its plates.

```json
{"command":"frame.joint_plate","params":{"joints":[{"face":{"body":"Chord","index":3,"face":[-400,0,50]},"members":[{"body":"Chord"},{"body":"Brace"},{"body":"Brace (2)"}]}],"reach":"260 mm","thickness":"10 mm","sides":"one","lines":"one","pitch":"60 mm"}}
```

The other settings are `edges` (`straight` or `arc`), `cutback` (corner cut-back), `setback`
(edge set-back), `pattern` (`opposite` or `staggered` for two lines), `hole_diameter`,
`edge_distance`, `gauge`, `end_clearance`, a member's own `reach` and `rules` (below).
`frame.joint_plate.check` takes `{feature}`, a joint plate, or `{params}`, the parameters
`frame.joint_plate` would take, and changes nothing. It returns the checks as
`{checks: [{level, text, clause?, edition?, confidence?}]}`, `level` being `ok`, `info`, `warn` or
`error`: the rule set's limits, met or broken, each with its clause, edition and confidence
(`checked` or `unconfirmed`), ending with its weld checks (below); then the weld checks every set
has: the fillet leg's limits, the weld runs' lengths and a member with no weld; then the layout's
notes: the packers it adds, gaps too thin to pack, an arc refused or a cut-back limited, and
members that can't fit their holes.

The members must be rectangular or square hollow sections, or timber, square to the plate (not
turned about their axes), parallel to it and meeting at one point within 0.5 mm.

**Timber.** A member is timber when it is a `bar` and its body's material is wood: the built-in
Oak, or a design material whose physical card's family is Wood. Assign the material to the member
bodies (`material.assign`) before plating them; a bar of any other material is refused. A joint's
members are all steel or all timber: a mixed joint is refused. A bar may lie either way up: the
holes go through the depth it has under the plate. Timber takes wood screws or bolts (below), and
no welds: the edge preparation must be `square`, `overhang` is ignored, no weld runs are drawn and
no weld checks are made, so `lines: none` is refused ("a timber joint plate needs hole lines:
timber takes no welds"); a saved one says so in its warning and checks. Top and hole chamfers
still apply to the plate. Timber members of different depths get packers as tubes do. Each
member's `loaded` (default true) says whether its end at the joint is loaded, which sets its end
distance under the Timber set; the checks name each member and whether its end is loaded. A member
that runs through the joint (a chord) has no end there, so it gets no end distance check and the
dialog shows no Loaded End tick for it. The holes are all that hold a plate on timber, so a member
with no hole on it fails ("Can't fit a hole on <member>", an error under Enforce, else a warning):
fit the reach to the holes or give it a longer reach, or make the end clearance or the bolt or screw
smaller (on a narrow face the side distance a₄ can leave a big fastener no room).

**Edges and welds.** `weld` sets how the plate is welded to the members; every key is optional:

- `prep`: `square` (the default, fillet welded), `bevel_top` or `bevel_under`. A bevel is cut from
  the plate's outer face (`bevel_top`) or the face against the members (`bevel_under`), only along
  the stretches of edge that sit on a member's face, at `angle` from the plate's normal (over 0° to
  70°, default 45°) leaving a square `land` (0, or 0.01 mm to under the thickness; default 2 mm).
- `leg`: the fillet's leg with a square edge, 2 mm to the plate's thickness (default 6 mm, or the
  thickness when thinner; under AISC at most J2.2b's thickness − 2 mm from 6 mm, so a 6 mm plate
  takes 4 mm). A plate under 2 mm thick takes its thickness.
- `top_chamfer`: a chamfer round the outline's outer edges, up to a third of the thickness;
  `hole_chamfer` (beside `weld`) chamfers the holes' outer edges, up to a third of the thickness
  and at most 5 mm, and is refused without hole lines or with plug welds. Both default to 0, none.
- `overhang`: `flare` (the default: a flare-bevel weld along each member's side edge under the
  plate's overhang; on a packed member a fillet to the packer) or `none`.
- `process` (`gmaw` default, or `smaw`) and `finish` (`paint` default, or `galvanized`) are read by
  the checks.

A key that doesn't apply to `prep` is kept. The weld runs are drawn in the 3D view, solid along the
plate's edges and dashed under the overhang; they aren't modelled as solids. The checks list the
runs' lengths and, on a plate with no hole lines, a member with no weld. Under no rule set only
geometry is checked: the leg's 2 mm to thickness and the other limits above, with the toe, open-lap
and galvanizing checks below. Where a plate is too
thin for a rule set's minimum (a 3 mm throat, P3's 2 mm chamfer), the check names the plate
thickness it needs. With Eurocode they
also check the fillet's throat (0.7 × leg, at least 3 mm: a leg of at least 4.29 mm, refused under
Enforce), the shortest run against max(30 mm, 6 × throat), the fillet's toe against the tube's
corner radius, a bevel's angle (35°–60°), land (1–2 mm) and plate thickness (3–10 mm), the
flare-bevel throat as a guide, open laps on a painted plate, the vents a galvanized plate's sealed
laps need, and the 2 mm top chamfer edge grade P3 needs. Under AISC the leg is held to Table
J2.4's least by the thinner part and J2.2b's greatest along the plate's edge, the shortest run to
4 × leg, a bevel to AWS D1.1 BTC-P4 (45°–55°, land at least 3 mm), and the flare-bevel throat is
the rule (a radius under 10 mm makes it a reinforcing fillet only). AS has no confirmed weld
limits: one note says so. The toe, open-lap and galvanizing checks run under every set, and under none.

**Fixings.** `fixing` says what goes through the holes, and so which members they cut:

- `bolt` (the default): the hole goes through the plate, both walls of the member and, with
  `sides: both`, the far plate. Through timber it is one hole through the plate and the whole
  timber, ending at the timber's far face or, with `sides: both`, through the far plate.
- `rivet`: a hole of the `hole_diameter` you type (required: take it from the rivet maker) through
  the plate and the near wall, and with plates on both sides the far wall too.
- `setscrew`: the plate's clearance hole, and the near wall (the far wall too with plates on both
  sides) drilled at the thread's tap drill with a cosmetic thread. Without a rule set give
  `thread`, an ISO metric coarse size from M3 to M36 such as `M12`, and the plate's
  `hole_diameter`; with one the thread is `rules.bolt`, the hole is its clearance, and `thread` is
  refused.
- `plug_weld`: a hole of the plug's diameter (`hole_diameter`, required) in the plate only.
- `wood_screw` (timber only): the plate's clearance hole, and a pilot hole in the timber from each
  plated side, `pilot_depth` deep (required). The pilot starts at the timber's face, under any
  packer, and must stop short of the timber's far face; with plates on both sides the two pilots
  share an axis, so twice the depth must be under the timber's depth. Without a rule set give the
  plate's `hole_diameter` and the `pilot_diameter`, under it; under Timber both come from the screw
  (ISO 273 medium, and 0.7 d), and `pilot_diameter` is refused. A wood screw into a member that
  isn't timber, or that stops being timber when its material changes, fails by the member's name.

`thread` with any other fixing is refused, and so are `pilot_depth` and `pilot_diameter`, and a
`hole_diameter` as wide as a member's flat face. Under a rule set a rivet's or plug weld's hole is no bolt's: `rules.bolt` and the `minimum`
and `typical` presets are refused, a rivet needs every spacing and its typed hole is d₀ for the
spacing limits (the hole itself isn't checked), and a plug weld's spacings left out are the defaults
(edge 30, pitch 60, gauge 55, end clearance 30 mm) with no limits until welds come. `rules.steel`
is the members' steel (below): under Eurocode a setscrew's tapped wall is checked against 1.11 d
for an 8.8 setscrew in S355 (EN 1993-1-8:2024 Table 5.10); any other grade and steel, and AISC and
AS, which give no value, get a note to check it by hand. A setscrew's thread is ISO metric coarse,
so under AISC an inch `rules.bolt` is refused for a setscrew: pick a metric bolt.

**Rule sets.** Without `rules` (or with `rules: {"set": "none"}`) the hole sizes and distances are
what you enter, and only the geometry is checked. `rules: {"set": "eurocode", "bolt": "M20"}` lays
the holes out by EN 1993-1-8:2005 and EN 1090-2:2018, `"set": "aisc"` by AISC 360-22 with AWS
D1.1:2025's welds, `"set": "as"` by AS 4100:2020 with AS/NZS 5131, and `"set": "timber"` by
EN 1995-1-1:2004 + A1 + A2 (timber only; the others are for steel members, and each is refused on
the other). Every set is a **draft**: its
values are not yet signed off against a bought copy of the standards, and its checks say so. A
limit no public source confirms (marked ? in the design's Appendix A, such as AISC's and AS's end
distance) is never passed or failed: its check is an Info ending "unconfirmed: check by hand", and
a rule a set gives no value for (AS punching and welds, AISC and AS setscrew engagement) is one
such note. With a set:

- The hole is the bolt's normal round hole, so `hole_diameter` is refused, and a hole edited to
  another size is a break. Eurocode: EN 1090-2 Table 11 (M12–M14 + 1 mm, M16–M24 + 2 mm, M27 and
  up + 3 mm). AISC: Table J3.3M for M12, M16, M20, M22, M24, M27, M30 and M36 (no M14 or M18), and
  Table J3.3 for the inch bolts `1/2 in`, `5/8 in`, `3/4 in`, `7/8 in`, `1 in`, `1-1/8 in`,
  `1-1/4 in`, `1-3/8 in` and `1-1/2 in` (`3/4 in` takes 13/16 in, 20.6375 mm; inches convert at
  25.4 mm). AS: d + 2 mm to M24, d + 3 mm above. `bolt` is one of the set's: Eurocode and AS take
  M12, M14, M16, M18, M20, M22, M24, M27, M30 and M36; another set's bolt is refused by name.
- The spacing limits multiply d₀ under Eurocode and the bolt's d under AISC (2⅔ d, shown as
  2.67 d) and AS (2.5 d). AISC's least edge distance comes from Table J3.4M or J3.4 where the bolt
  is listed (else 1.25 d). AS's depends on how the plate's edges are cut, `edge_cut`: `sheared`
  (the default, sheared or hand flame-cut, 1.75 d), `machine` (machine flame-cut, sawn or planed,
  1.5 d) or `rolled` (1.25 d). `edge_cut` is kept under the other sets but changes nothing.
- `preset` fills the spacings you leave out: `minimum` (the limits themselves, rounded up to
  0.1 mm so each passes its own check: AISC M20's 2⅔ × 20 = 53.33 mm pitch is 53.4 mm), `typical`
  (the default: the minimum × 1.25, rounded up to a whole 5 mm) or `custom` (every spacing given;
  a plug weld's left out are the defaults). Staggered lines keep every pair of holes
  apart, two holes of one line too: 2.4 d₀ under Eurocode (M20: pitch 52.8 mm and gauge 45.8 mm
  for Minimum, 70 mm and 50 mm for Typical), 2⅔ d under AISC and 2.5 d under AS, between centres.
- `mode: "enforce"` (the default) refuses a plate breaking a limit, with the rule's clause and the
  fix; if a later edit, such as a thinner tube wall, breaks it, the feature fails with that text
  and the rest of the design still builds. `mode: "warn"` keeps the values and lists the breaks.
- `bolt_grade` and `steel` (the members' steel) are the set's own, and default to its usual pair:
  Eurocode `4.6`, `5.6`, `8.8` (default), `10.9` and `s235`, `s275`, `s355` (default), `s420`,
  `s460`; AISC `a307`, `a325` (default), `a490` and `a500c` (default), `a1085`, `a847` (bare
  weathering steel: the greatest pitch is 14t ≤ 180 mm, not 24t ≤ 300); AS `4.6/s`, `8.8/s`
  (default), `8.8/tb`, `8.8/tf` and `c250l0`, `c350l0` (default), `c450l0`. One from another set is
  refused by name, and a saved plate holding one fails its rebuild, naming it and both sets.
- `exc` (`exc1`–`exc4`, default `exc2`; Eurocode only, kept under the others), `edge_grade` (`p1`
  default, `p2`, `p3`), `holes` (`drilled` default or `punched`) and `exposed` (default true: the
  greatest edge distance applies) are recorded and read by the checks.
- `company` takes a company set in full, as one set of a rule-set file
  ([joint-rule-sets.md](formats/joint-rule-sets.md)) without `edition`: bigger spacings and only
  the listed bolts (from its base set's), thicknesses and hole making. Its `base` is `eurocode`,
  `aisc`, `as` or `timber`, and `set` must be it; a looser value is
  refused, and the set's restrictions are checked like the limits. Scripts carry the set
  themselves: the command never reads your preferences.

Under `"set": "timber"` the fixing is a wood screw or a bolt:

- `bolt` names a wood screw (`4 mm`, `5 mm`, `6 mm`, `8 mm`, `10 mm` or `12 mm`, the screw's outer
  thread diameter d; default `6 mm`) or a bolt (M12 to M36). A screw's plate hole is ISO 273
  medium (6 mm: 6.6 mm) and its pilot 0.7 d (EN 1995-1-1 10.4.5); a bolt's hole is d + 1 mm
  through plate and timber (10.4.3, unconfirmed: an Info to check by hand).
- `plate` is what the plate is made of: `steel` (the default) or `plywood` (refused under the
  steel sets). A plywood plate's body gets no material: assign it for its mass.
- The grain runs along each member. A screw up to 6 mm follows the nail rules, a bigger screw or a
  bolt the bolt rules: pitch a₁ (nail rules 5 d) and gauge a₂ (3 d), × 0.7 under a steel plate and
  × 0.85 under plywood; bolt rules 5 d and 4 d, with no factor. The end distance a₃ follows each
  member's `loaded`: nail rules 12 d loaded, 7 d unloaded; bolt rules max(7 d, 80 mm) loaded, 4 d
  unloaded. The side distance a₄ (3 d) keeps the holes off the timber's sides. Under the nail rules
  a plywood plate's edges are 7 d at a loaded member and 3 d at an unloaded one (8.3.1.3, a nailed
  panel's clause); under the bolt rules, and for a steel plate, the plate's own edge distances
  aren't an EN 1995 rule, and one Info says so, as one does for staggered lines.
- `preset` fills the spacings left out as under the steel sets (`typical` by default): the edge
  distance is a plywood plate's loaded edge under the nail rules or, for any other plate, a₄ as it
  is (Typical doesn't raise it: no rule asks more); the end clearance the loaded end. A 6 mm screw
  in a steel plate takes edge 18, pitch 30, gauge 20 and end 90 mm; an M16 bolt 48, 100, 80 and
  140 mm.
- `bolt_grade` and `steel` are kept (default `8.8` and `s355`) but Timber checks neither; `exc`,
  `edge_grade`, `holes`, `exposed` and `edge_cut` are kept as under the other sets.
- A company set may have `base: "timber"`; its `bolts` then list the set's screws and bolts, its
  `edge_factor` scales a₃, a₄ and the plywood edges and its `pitch_factor` a₁ and a₂.

The plate keeps the rule set's numbers as they were when it was made or last edited, so a later
edition of a built-in set doesn't change it.

Joint Plate on the Weldments toolbar opens a dialog. Pick a face of a member on the plate's side:
`frame.joint_plate.joints` `{face}` lists the joints of 2 to 6 members in that face's plane,
nearest the picked point first, and the dialog ticks the nearest; tick the others to plate them
too. Add Joint adds a joint of the members picked under it, on the picked face. Each ticked joint's
members can have their own reach. The Rules section chooses the rule set and, with one, its mode,
bolt, preset and fabrication choices: the hole then shows as the bolt's ("22 mm (M20 + 2)"), the
spacings are filled from the preset, and typing one makes the preset Custom. Choosing another set
keeps the bolt if the set has it, else takes M20, and moves the grade and steel to the set's
defaults; Execution Class shows under Eurocode only, Edge Cutting under AS only. Under Custom and
Enforce a bigger bolt moves each spacing below its new minimum up to it, with a note per value moved
("Edge distance 28 → 36 mm for M27"); under Custom and Warn only they're kept; a preset refills
them. On timber a new plate fits its reach to the holes, and an empty Pilot Depth is a hint worked
out when the plate is made: half the depth under the plate (measured along the picked face's
normal), or 0.4 of it with plates on both sides. The Checks section lists
`frame.joint_plate.check` `{params}` for the dialog's values, each
rule's check with its clause, edition and "checked" or "unconfirmed": under Enforce every break
is listed and OK is disabled until they're fixed or you switch to Warn only.
Editing a joint plate opens the dialog with each joint on its own face. A joint whose member was
deleted stays ticked and says which line is gone: OK is refused until you untick or remove it, so
no joint is dropped without you seeing it.
