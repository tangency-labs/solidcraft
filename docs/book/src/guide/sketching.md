# Sketching and constraints

A sketch lies on a plane: an origin plane, a construction plane or a planar face. Start one with
**Create Sketch** (`sketch.create`) and click a plane, or pick a face first. Right-clicking a
plane, in the view or on its browser row, offers **Create Sketch** on that plane too. In a design
that holds nothing yet, double-click an origin plane, in the view or on its browser row, to start
the first sketch on it.
While Create Sketch waits for its plane, the origin planes are shown, and the plane under the
pointer (in the view, or its row in the browser) lights up and takes the grid, so you see which
plane the sketch will lie on before you click.
**Finish Sketch** returns to the model. **Cancel Sketch** (`sketch.cancel`) returns without
keeping what changed since the sketch was created or opened for editing: a new sketch is removed,
an edited one goes back to how it was, as one step that Undo brings back.

## Step by step

A first sketch: a 60 × 40 mm outline with a 12 mm hole in it, on the Top plane.

**1. Start the sketch.** Click **New Sketch**. Each origin plane lights up as the pointer passes
over it; click the flat one (Top, XY). The sketch opens with the view facing it.

<video src="../media/sketching/create.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Clicking New Sketch, hovering two origin planes so each lights up, then clicking the Top plane: the view turns to face the new sketch"></video>

**2. Draw.** Pick **Rectangle**, click the origin for the first corner and type the sides: 60,
Tab, 40. Click (or press Enter) to place it. Then pick **Circle**, click a centre inside the
rectangle, type 12 for the diameter and click. Each value you type becomes a dimension.

<video src="../media/sketching/draw.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Drawing a rectangle from the origin with 60 and 40 typed into its value boxes, then a circle inside it with a 12 mm diameter typed"></video>

**3. Dimension.** The rectangle is pinned by the origin and its two sides, but the circle can
still move. Pick **Dimension**, click the circle's centre, then the left side, click where the
dimension goes and type 20. Do the same from the bottom side. With nothing left free, the sketch
is fully constrained and its curves turn white.

<video src="../media/sketching/dimension.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Dimensioning the circle's centre 20 mm from the left side and 20 mm from the bottom side; the sketch becomes fully constrained"></video>

**4. Finish.** Click **Finish Sketch** to go back to the model; the shaded region is a profile
that Extrude can use ([Solid features](features.md)).

<img class="dark-ui" src="../media/sketching/parts.png" alt="The finished sketch, numbered 1 to 5">
<img class="light-ui" src="../media/sketching/parts.light.png" alt="The finished sketch, numbered 1 to 5">

**1** Sketch tools · **2** A constraint (this side is vertical) · **3** A dimension ·
**4** The sketch's state · **5** Finish Sketch

**Two more tools.** **Offset** (O) draws a copy of curves at a distance: click one side of the
rectangle and the whole outline comes along (**Chain**), type 4 and press Enter for a wall 4 mm
inside it. The distance is a dimension like any other.

<video src="../media/sketching/offset.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Offsetting the rectangle's outline 4 mm inward with one click on its bottom side"></video>

**Trim** (T) removes the piece you click. **Break** splits off the same piece and keeps it.
On a line, arc, circle or spline, each tool looks along the curve for the nearest crossing
or constrained sketch point on either side. To mark a cut yourself, place a point on the
curve with the point-on-curve snap.

To trim a notch, draw a circle across the rectangle's top side. Click the piece of the side
inside the circle, then click the half of the circle outside the rectangle.

<video src="../media/sketching/trim.mp4" autoplay loop muted playsinline controls width="100%" aria-label="Trimming a notch: removing the piece of the top side inside a circle, then the circle's upper half"></video>

## Working in a sketch

Opening a sketch turns the view to face it; to keep the view as it is and face the sketch only with **Look At**, turn off Preferences › Sketch › **Turn to face a sketch when it opens**. When the sketch ends, the view stays where it is by default. Preferences › Sketch › **When a sketch ends** changes that: **Return to the previous view** goes back to the view from before the sketch, and **Return unless rotated** goes back only when you panned or zoomed the sketch view but didn't turn it.

In an assembly a new sketch belongs to the active component and is listed in its Sketches
folder. Turn on Preferences › Sketch › **Sketching on a part's face makes that part active** to
keep sketches with the part they are drawn on: a sketch started on a face of another component's
body first activates that component, at the placement you picked, and is made there, as if you had
activated the part yourself. The part stays active afterwards, so an extrude or cut made from the
sketch lands in the same part; activate the design or another part again as usual. Off (the
default), the sketch belongs to the active component. In scripts the same is
`sketch.create {"plane": {"face": …}, "activate_part": true}`; the reply's `activated` names the
component and placement it activated.

In scripts, `XY`, `XZ`, `YZ` and their `Top`, `Front`, `Right` aliases name origin planes.
Preferences › Interface › **Origin plane names** shows them as Top, Front and Right in the
browser, dialogs and lists; scripts and saved designs keep XY, XZ and YZ.
These names are reserved: a construction plane cannot be created with or renamed to one
(case-insensitive). If an older design already has a construction plane with such a name, a
string argument naming it is ambiguous and is rejected; use the other alias (`XY` for `Top`)
for the origin plane, the construction feature's numeric ID to select it, or an explicit
`{origin: [x,y,z], normal: [x,y,z]}` plane. Existing saved references retain their meaning;
opening a design does not reinterpret old sketches.

An explicit plane's `origin` takes numbers or length expressions over the design's parameters:
`sketch.create {"plane": {"origin": [0, "station + 2 mm", 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}`.
An origin whose expressions name parameters is kept, so the sketch moves when they change.

**Positioning a sketch or construction plane from references**

Scripts can pass an optional `attachment` to `sketch.create`, `sketch.redefine` and
the `construct.plane.*` commands. To put the sketch origin over one construction
point and aim its X axis at another, use these inputs with `sketch.create`.

```json
{
  "plane": "XY",
  "attachment": {
    "origin": {"construct_point": "Pin"},
    "toward": {"construct_point": "Target"},
    "offset": ["gap", 0, 0],
    "rotation": [0, 0, "15 deg"]
  }
}
```

Define the points and the length parameter `gap` first. The support sets the plane,
including its own offset, flip or reversal. SolidCraft projects the origin and
direction onto that plane each time the model changes. To align Y with an edge,
use `"axis": "y"` and `"along": {"edge": [20, 0, 0]}` in place of `toward`.
A direction perpendicular to the support has no in-plane direction and is refused.

The local offset moves the origin along the aligned X, Y and normal directions.
Rotations then turn the frame around its new origin, about local X, then the
rotated Y, then the rotated Z. Each triple accepts numbers or expressions.
Bare lengths use the design unit and bare angles use degrees.
Omit either triple for zero movement. To share the frame, give the attachment to
a named construction plane and select that plane in each sketch. When redefining
a sketch or construction plane, omit `attachment` to keep it or pass `"attachment": null` to clear it.

**Plane Through Axis And Point** (Model > Construct) creates a plane containing an
origin or construction axis, straight model edge or sketch line, and a point off that
line. Pick the axis first, then a vertex, sketch point or construction point. A point
on the axis leaves infinitely many possible planes, so choose an off-axis point.
The plane follows its references when they change and can support a new sketch.
Scripts use `construct.plane.axis_point`, for example:

```json
{"axis":{"axis":"Z"},"point":{"point":[10,20,30]},"name":"Fence"}
```

Curves adapt to the current zoom and display scale. Picking and highlighting use the same
visible boundary, including small circles at Fit and sketches in rotated components.
Profile shading follows those curves while preserving holes. Zooming changes the display
without changing sketch geometry, dimensions, or undo history.
On short windows or enlarged displays, the Sketch Palette's options scroll while its
constraint status and **Finish Sketch** button remain visible.

Hover over a circle or arc centre, or the midpoint of a straight sketch edge, then move
horizontally or vertically to see a dotted alignment guide. The guide connects that reference
to the cursor's projection on the sketch axis, within the viewport; it disappears when you
move away from the axis. SolidCraft keeps the two most recent of these references and can
draw both guides. One guide on its own does not move the cursor. While a drawing tool (Line,
Rectangle, Circle, Arc, Polygon, Slot, Point…) waits for a point, any sketch point is a
reference too: the end of a line or arc, a rectangle's corner, or a free point. Preferences ›
Sketch › **Alignment guides from end points and corners while drawing** turns that off and
keeps only centres and midpoints. Preferences › Sketch › **Auto snap to recent
centers and midpoints** is off until you turn it on. With it on, a drawing tool snaps the
cursor where the horizontal through one reference meets the vertical through the other. On a
rectangle, the top midpoint and a side midpoint then meet at the rectangle's centre, so that
point can be placed without a construction line. Holding Shift for midpoint-only snapping
skips the crossing. This works while editing and before a drawing tool's first click.
Placing the point adds no geometry or constraint of its own. Esc, leaving the viewport, or
ending the sketch clears the references. **Center and midpoint alignment guides** turns the
guides off, which also leaves the cursor unmoved; the configured snap-suppression modifier
does the same for that gesture.

### Choosing the snap

Where several curves and points lie close together, a drawing tool snaps to one of them by
itself. To choose another, press `]`: the snap moves to the next element near the cursor, going
outwards from the nearest, and lights it up. `[` goes back. The elements are the sketch's points,
the crossings of two curves, the midpoints of lines and the curves themselves.

The snap you stop at is held. On a line, circle, arc or spline, the point slides along that curve
as you move, and nothing else takes it. On a point, crossing or midpoint it stays there. Click to
place the point with the usual constraint. Esc lets go of the snap and keeps the tool, and so does
moving well away. The keys work in every 2D sketch tool that places points, also while the value
boxes show, until you type a value: then the box takes them as typing. They are **Next Snap** and **Previous Snap** in Preferences › Keyboard Shortcuts, where
you can give them other keys: on some keyboard layouts the brackets need AltGr. A letter, a digit,
`.`, `,` or `-` types into a value box that has the keyboard, so there it doesn't step the snap.

To keep the snap the tool has taken by itself, hold down `\` (**Hold Snap**). While the key is
down, the snap doesn't jump to a neighbour, however far you move: on a curve, or on a line level
with or parallel to something, the point slides along it; anything else stays where it is. Click to
place the point, or release the key to let go. A click also ends the hold: press the key again to hold the next snap.

## Geometry

**Point** is available directly on the default Sketch **CREATE** toolbar. Click it, then
click in the sketch to place a point. Existing toolbar customizations are kept; use
**Reset Toolbar** from the toolbar's context menu to restore the default buttons.

Lines and polylines (L), rectangles (two-point R, three-point, centre), circles (centre C,
two-point, three-point, tangent), arcs (three-point, centre, tangent), polygons, slots, ellipses,
fit-point and control-point splines, conics, points and text. **Construction** (X) turns curves
into reference geometry that doesn't form profiles. It switches selected points too: a
construction point is drawn as an open square and a Hole from the whole sketch leaves it out.
A Hole already made keeps its sites. Preferences › Sketch › *X switches selected points to construction* (on by default) controls this: off, points are left out and X with only points selected switches the drawing mode, as it always has. Modify tools include trim (T), extend, break,
fillet, chamfer, offset (O), mirror, patterns, move/copy and scale. With trim on, click a
piece to remove it, or press and drag a path across several pieces: the ones it crosses light up
and all go when you let go, in one undo step (`sketch.trim.path`). Removing a whole curve
that an offset of lines and arcs was made from releases that offset: the copy stays where it is, and
keeps a distance dimension only to the source curves that remain. Fillet also rounds a corner
where a conic or a non-periodic control-point spline meets a line, an arc, a conic or another
such spline: the curve is cut back exactly to the
tangent point and keeps its id. A spline keeps its degree and its knots past the cut. Such a
corner cannot stay as a virtual sharp corner, so a corner that a dimension measures to is refused
there, and so is a constraint that holds something on the cut curve. Fit-point splines are not
supported yet. Chamfer cuts a corner with an arc, a conic or a spline side the same way: each
side is cut back exactly, on its own curve, to its point at the chamfer distance from the corner,
and a line joins the two cut ends. Fillet and chamfer take
several corners at once: pick the corners, set the size once, and every corner is rounded or
cut alike in one undo step. A fillet radius that needs the whole length of a line removes that
line, as when both ends of a slot are rounded. A message names the line and offers **Undo**,
because a smaller radius later does not bring the line back. Where the line ended at a corner, a
construction line takes its place, and points held on the line stay held on it, unless holding them
would stop the sketch from solving or move its geometry. The message names the kinds of constraint
that were removed with the line.

Set **Continuity** to **Curvature (G2)** in the Fillet window for a corner that flows out of its
lines instead of an arc that starts at once. The curvature climbs gradually from each line to the
middle, where the round touches the arc of the same **Radius**. In a square or sharper corner that is
its one peak; in a more open corner the curvature dips a little in the middle. That needs room: the
round starts 1.91 times as far along the lines as the arc would, so a 10 mm radius reaches 19.1 mm
along each side of a square corner. The radius is an ordinary dimension: change it, or the angle of
the corner, and the round follows. Equal, Mirror and patterns take the round as they take an arc. It
works between two straight lines on the sketch plane, and each line has to keep a part of its
length. **Lead-in** makes the round start closer in where a line has no room for that: at 0.5 it
starts 1.46 times as far out as the arc, at 0.2 it starts 1.18 times as far. For an arc, a conic or a
spline side, use an arc, or join the two curves with **Blend Curve** at Curvature (G2). Scripts pass
`type: "curvature"` and `lead_in` to `sketch.fillet`.

Scripts can change a round that is already in the sketch with `sketch.fillet.edit`: from an arc to a
curvature-continuous round and back, or to another lead-in. The round keeps its radius dimension and
whatever is built from it, and the lines beside it get longer or shorter to meet it.

Line draws a chain: each click adds a segment from the last point, and a right-click or Esc
ends the chain. A click on the chain's first point closes the outline and ends the chain; the
Line tool stays on, and the next click starts a new chain. To draw one separate line with a press, a drag and the release instead, turn on
**Preferences › Sketch › Press and drag draws one line**: the line runs from where you press to
where you let go, snapping and lining up as clicks do, and ends there; clicks still draw a
chain, and a drag shorter than about 24 points is still a click.

To round corners without changing tool, turn on **Preferences › Sketch › Rest on a line's last
point to switch to a tangent arc**. With a segment drawn, move the pointer away from the chain's
last point, bring it back and hold it still for about a third of a second: a label next to the
pointer says Tangent Arc, and the next click ends an arc tangent to the last segment. The same
gesture goes back to lines. Arcs and lines join into one chain, each click is one undo step, and a
right-click or Esc ends the chain as usual.

While the **Line** chain is still active, choose **Round last corner** in **Feature Options**.
This option appears when the last two segments are ordinary straight lines. Enter the radius in
**Fillet**. The preview marks the part of each line to trim. Choose **OK** to round the corner
and keep drawing from the same endpoint. **Esc** leaves the corner sharp. **Undo** restores
the sharp corner in one step.

Closing the outline ends the chain. To round a corner on a closed outline, choose **Fillet**
on the **Sketch** tab and pick the corner.

To start an arc square to the last line as well, turn on **Arc start follows the pointer** under
Feature Options in the Sketch Palette while the Line tool runs. A **Draw** row appears there: with
a segment drawn, choose **Arc**, then move the pointer off the chain's last point.
Moving on straight ahead, or up to 45 degrees to either side of that, makes the arc tangent to the
line. Moving off further to one side, or backwards, makes it leave the line square, on that side,
with a Perpendicular constraint. The choice holds however far you go on. To choose again, move back onto the point and leave it another way. If the pointer has not
been on the point since you chose Arc, the preview changes with the side the pointer is on, and a
click draws the arc it shows. Click where the arc ends.

The tool then goes on with arcs until you choose **Line** in the Draw row. An arc that follows an
arc is always tangent to it. Turning the option off also goes back to lines. Undo takes back one arc
and stays on arcs. Esc, a right-click or a click on the chain's first point ends the chain, and the
next chain starts with lines. While you drag an arc, Esc only drops that arc, and the chain goes on. To switch without the palette, give **Switch Line and Arc** a key in
File › Keyboard Shortcuts: a function key, or a combination with Ctrl/Cmd or Alt/Option. A single
character is typed into the value box beside the pointer instead.

For a single arc, press on the chain's last point and drag: the arc ends where you let go, and a
tool that was drawing lines is back on lines. With the option on, the way you drag off the point
chooses its start too.

Tools with several variants (line and midpoint line; two-point, three-point, centre and rounded
rectangle; the circle, arc, slot, polygon and spline variants) share one toolbar button with a
drop-down. The button and the family's shortcut start the variant you picked last, so a
shortcut such as L can start a Midpoint Line; pick the variant you want from the drop-down to
change it ([Keyboard shortcuts](shortcuts.md)).

While you draw a spline in a flat sketch, a second click on the point just placed is ignored.

Once a shape's first point is down, value boxes (a line's length and angle, a rectangle's width
and height, a circle's diameter, an ellipse's major and minor radius…) follow the cursor. Typing goes into the first box, Tab moves to
the next and Enter places the shape; each typed value becomes a dimension. A value is an
expression (`25`, `1 in`, `d1 * 2`), or `width = 20` (also `#width = 20`), which also adds the
user parameter `width` and dimensions with it, as when [placing a dimension](parameters.md). A
box that does not become a dimension (a polygon's sides, a rounded rectangle's corner radius)
takes a value only.

To move or resize [imported SVG or DXF curves](files.md), edit their sketch and box-select
the curves. Choose **Sketch tab → Modify → Move/Copy Sketch Entities** (`sketch.move`) to
move or copy them, or **Sketch Scale** (`sketch.scale`) in the same panel to resize them.
The Model tab's Move/Copy moves bodies. In scripts, `sketch.insert_svg` and
`sketch.insert_dxf` also accept `at: [x, y]` and `scale` to position and size curves during import.

A DXF from a 3D scanner or a survey has points at different heights. The Insert DXF window
flattens it onto the sketch plane unless you tick **Keep Z (3D sketch)**. Then lines, points and
polylines keep their Z and come in as 3D lines in a 3D sketch, one sketch per layer. Arcs, circles
and polyline bulges come in as 3D arcs. The file's units apply. **Place by: Middle** puts the middle
of the drawing at the origin in X and Y, and **File origin** keeps the file's own X and Y; both keep
the file's heights. The **Z** box (`at_z` in scripts, in millimetres) moves the placed heights up or
down, as X and Y move them across, so a floor surveyed at -1978 comes in at 0 with Z set to 1978.
Splines and block inserts are left out, and the reply counts them. Text is left out too, unless
you tick **Text in its own sketch** (`text_sketch: true` in scripts): the text then comes in flat, at
each label's X and Y, in a sketch named `Text` that lies at the height of the file's points (the
middle height when it has none) and moves with the Z box. Text inside blocks is left out with them.
That box also works without Keep Z, where it takes the text out of the drawing's sketch. Insert as group and Simplify do not
apply. In scripts, pass `three_d: true` to `sketch.insert_dxf`. Three more keys apply then:
`layers` reads only the named layers, `by_layer: false` puts everything in one sketch, and
`flatten: 2` snaps each closed loop that lies within 2 mm of a plane (measured after the drawing is
placed) onto that plane. Measured corners are never exactly flat, so without `flatten` SolidCraft
finds none of them as planar 3D loops; with it, it finds the loops that are flat enough.

The Sketch Palette's **Sketch Grid** option, under **More**, hides the open sketch's grid. New
sketches start with the choice you made last, in other designs and after a restart too. A sketch
you already have keeps its own choice. **Grid on Faces**, right below it, shows the
grid on the face you sketch on, which hides it otherwise. Outside a sketch, **Grid** in the view bar's
**Display** menu decides: with it off, selecting a plane shows no grid either.

The Sketch Palette's **Construction Geometries** option hides construction curves while you
work. A hidden construction curve cannot be picked by a click or by a box. Nothing invisible
is selectable. The option belongs to one sketch and is saved with the design. Centerlines are
a line type of their own and keep showing. Projected geometry that carries the construction
line type, such as the trace of a plane, answers to **Projected Geometries** instead. The
option changes display only. Construction curves were already outside every profile.

The **Construction Line** drop-down in Sketch **CREATE** draws infinite reference lines
directly. It contains two-point, horizontal, vertical, angle, parallel, perpendicular, tangent
through an external point, tangent at a curve point, common tangent, and angle-bisector tools.
These lines remain construction geometry regardless of the Sketch Palette's drawing line type.
Turn off **Extended construction line tools** in Preferences > Sketch to restore the earlier menu.

For horizontal or vertical lines, click the point to pass through. For a line at an angle,
click its point, then type the angle from sketch X in the inline box and press Enter, or click
the direction. Angle expressions can refer to parameters and follow their later changes.
Parallel and perpendicular lines ask for a straight sketch line, then a point;
the reference stays picked so you can place several lines. Right-click clears the current
points and references; Escape ends the tool.

The horizontal, vertical, parallel and perpendicular tools show a **Length** box beside the
pointer, which stays empty (infinite) until you type a digit: letters still start other tools.
With a length, the first click sets the start and a second click the side the segment runs to;
the angle tool has the Length box beside its Angle box. The segment gets a length dimension
that follows the typed expression. An empty box keeps the infinite line. The
**Construction | Normal** switch under the Length box makes such a segment a normal sketch line,
ready to close a profile; it starts at Construction, is greyed out while the line is infinite
(an infinite line is always construction), and leaves the Sketch Palette's line type alone.

A command call can cut a horizontal, vertical, angle, parallel or perpendicular construction
line to a length instead: `length` makes a segment from the point `at`, running towards `near`,
and adds a length dimension that follows its expression (#10258). With `construction: false` that
segment is a normal sketch line, ready to close a profile.

Tangents through an external point take a circle or circular arc, the external point, and a
click choosing the desired preview. A common tangent takes two circles/arcs and a click choosing
the solution. Contacts outside an arc's drawn sweep are excluded. With the Sketch Palette's Line
Type at Infinite it is an infinite line; with any other type it is a segment of that type that
ends at the two touching points and follows them as the curves change (`bounded` in a command
call). With Preferences › Sketch › **Classic construction line tools** on, the Line Type leaves this
tool alone and the line is always infinite. Like any point held on an arc, an end stays on the arc's
circle when the arc is shortened past it later. A tangent at a curve point takes a circle/arc and a contact point, or an endpoint of an
open spline or conic. Interior free-form contacts and ellipse tangents are not supported by these
tools yet. A bisector takes two intersecting straight lines; click near the desired one of the
two preview lines. Parallel or coincident references have no unique angle bisector and are
refused.

Each placement is one undo step. Direction, parallel, perpendicular, tangency and bisector
relations are kept as ordinary sketch constraints; the reference geometry follows later edits
within those constraints. Programmatic callers can use `sketch.construction_line` with `mode`,
or one of its named variants. `near` chooses the closest solution; `solution` chooses its
zero-based index. For example:

```json
{"command":"sketch.construction_line.parallel","params":{"curve":"l1","at":[20,10]}}
```

Polygon tools show their edge outline while positioning the second point, so the orientation
can be checked before placement. Inscribed and circumscribed polygons retain their support
circle and update the outline when the inline **Sides** value changes. A polygon drawn **By side**
has a **Length** box for the side from the first click and the same **Sides** box; a typed length
becomes a dimension of that side, and the other sides stay equal to it.

**Text** is set in the built-in font (Liberation Sans) unless it is given another: `sketch.text` and
`sketch.edit_text` take a `font`, the family or full name of an installed font ("DejaVu Sans") or the path
of a `.ttf` / `.otf` file, and the **Edit Text** dialog has a **Font** field for it. An unknown font is an
error, and the font is kept with the text in the design, so the text stays editable in it. **Bold** and
**Italic** (`bold`, `italic`) take the font's own bold or italic. In a font that has none, the letters are drawn
heavier, as high as before, or slanted. `SOLIDCRAFT_FONT_DIRS`
adds folders to the ones searched for installed fonts. On Linux, SolidCraft also finds fonts
registered with Fontconfig when its `fc-list` tool is available. On Windows, SolidCraft reads installed
font files from the current user's and machine's `Software\Microsoft\Windows NT\CurrentVersion\Fonts`
registry keys, including absolute file paths outside the standard Windows and per-user Fonts
folders. Restart SolidCraft after installing fonts to refresh the cached list. A text's `height`, its
`angle`, each coordinate of its `at`, its `letter_spacing` and its `line_spacing` (a factor) can be
expressions of the design's parameters, given as strings (`"height": "plate_height / 10"`,
`"at": ["plate_width / 2", 5]`, `"line_spacing": "leading"`), in the commands and in the **Edit Text**
dialog's fields: the text keeps the expression and follows the parameters when they change, and
saves it with the design. A number takes the place of an expression, and so does moving the text or dragging its
handles (what moves becomes a number; turning a text leaves its height as it was). A value typed as
`name = value` (`"letter_spacing": "gap = 2 mm"`) adds that parameter and the text follows it. Any other string
that names no parameter is the number it comes to. The same two commands refuse a `text` that is not a string, an `at` that is
not two numbers or expressions, a `height` or `angle` that is neither (or a `height` that is not positive) and an
expression that cannot be worked out with a message, instead of drawing the text with a default; left out, they
keep their defaults.
Both commands return the text's `size`, the `width` and `height` of its outlines in mm, so a script can fit
a label into a gap. A turned text is measured along its own lines, a text on a path along the sketch's X and Y.

To share a font across labels, create a text parameter called `LabelFont` and set its value to
an installed font family such as `Liberation Sans`. Choose `=LabelFont` in **Edit Text** under
**Font** for each label, or use `"font": "=LabelFont"` in `sketch.text` or `sketch.edit_text`.
Changing the parameter updates the linked labels and keeps their individual sizes and styles.
Choosing an unavailable family or a file path gives an error; rebuilding a design on a
computer without that family keeps the outlines with a warning, while an empty value, a file
path or a missing parameter gives an error. Choose a font directly to stop following the
parameter. A name such as `=Fonts.ttf` refers to a parameter in the `Fonts` group. Use
`./=Fonts.ttf` for a file with that name.

Right-click a letter's filled interior or outline and choose **Edit Text**. You can also
start **Edit Text** first and click the letter. All outlines belonging to that text are
highlighted while the dialog is open. A profile bounded by multiple text sources or other
geometry cannot identify one text: use **Select Other** to choose its outline instead.
Change the text, font, baseline X/Y, height or angle, then confirm with **OK**; **Cancel**
keeps the original text. Position and height use the document's units. The four fields take
expressions: one that names a parameter (`plate_width / 2`) stays an expression, is shown as typed
when the dialog is opened again, and keeps the text following the parameter.

The **Text** tool starts each new text with the font and height of the one placed before it, until
SolidCraft closes. To place several, choose **Apply** instead of **Done**: the text is kept, the dialog
stays open with its settings, and the next click in the sketch places another text with the words
selected, ready to be typed over. **Esc** ends the run and keeps the texts already applied.

To lay a text out in a box, press and drag with the **Text** tool instead of clicking. The first line
goes at the top of the box, the lines break between words to fit its width, and **Left**, **Center** and
**Right** under **Alignment** set them inside it. A word wider than the box stays whole and sticks out.
**Width** in **Edit Text** changes the box, or gives one to a text that has none; it takes expressions,
and `0` takes the box away. The text takes as many lines as it needs, so the box has no height of its own.
A text on a path has no box. In scripts it is the `width` of `sketch.text` and `sketch.edit_text`.

To work on the letters' shapes themselves, right-click the text and choose **Explode Text**
(`sketch.break_link` with the text's `link`). Its outlines stay where they are as ordinary
lines, arcs and curves that can be picked, trimmed, dimensioned and extruded one by one; the
text itself is gone, so it can no longer be edited as text or follow parameters. Undo brings it back.

A text can follow a curve of its sketch (its **Path**). That curve becomes construction: the
letters stand on it and their descenders cross it, so as a normal curve it would cut them into
pieces, and picking the text would pick those pieces. Taking the text off the curve leaves it
construction; **Normal/Construction** turns it back.

Drag a text outline to move all its letters together. Let go to finish in one undo step,
or press **Esc** during the drag to restore the original text. The text stays editable.
For an exact displacement, select an outline and choose **Move/Copy** from its context menu.
Enter **Distance X**, **Distance Y** and an optional **Angle** about the text's baseline;
lengths accept document units or explicit units such as `1 in`. Enable **Create Copy** to
leave the original in place and create a separately editable text. **Cancel** leaves the
design unchanged. Projected geometry remains protected from ordinary dragging.


**Project** (P) and **Intersect** bring model edges into the sketch as linked geometry that
follows later changes. Sketching on a face projects its edges automatically.
A projected edge stays the edge that was picked, wherever a later change moves it; when that
edge no longer exists, the sketch fails and names the projection it lost (see below).
For Project, select visible source curves or points from another sketch, model edges,
faces, vertices or bodies, or axes and planes, then press P. The entire supported selection
is projected in one undo step. A rejected projection keeps the selection for correction;
an empty or mixed selection starts the ordinary picking tool. External sketch selections
retain their source sketch, even when the active sketch uses the same point or curve names.

A projection kept by the name of a face or edge that no longer has that name (a change before
the sketch removed it or made it again) fails the sketch, and the features built on it fail too.
The sketch's message names each such projection by its source, its curves and the features
that made what it projected: `Outline: projected face of Block (curves l5, l6, l7, l8; made by
Extrude1) is lost; delete the projection or project it again`. Look at those features for the
change that removed it. When several are lost it gives their number and lists the first three. In its editor
the sketch shows its last geometry, the lost projections in the lost colour; deleting a lost
projection's curves there removes it. **Redefine Sketch Plane** still moves the sketch to
another plane, where it fails for the same projections, and so it does when the sketch's own
plane was lost as well: it then names the projections it lost. Shown in the browser or at the
timeline marker, the sketch draws its last geometry too; its profiles and edges can't be picked
or used by a new feature until it builds again.

Picking a face projects every loop of its boundary, holes included; picking an edge projects
that edge only. Projected curves and points are drawn in the projected colour (lost ones in
the lost colour), and dashed when switched to construction with **Normal/Construction**: then
they bound no profile but stay linked and keep following their source.

**Project To Surface** creates linked 3D curves on flat or curved faces. Open a separate
sketch to hold the result and choose **Sketch → Reference → Project To Surface**.
For a quick projection, click curves of another visible sketch, then click one target face.
Right-click before picking the face if a curve covers it.
Hold **Shift** while clicking to pick several faces first; the next click without it projects onto
all of them.

For a larger selection, use **Sources** in the sketch options. Choose **Whole sketch** and
click a curve of that sketch to use all its non-construction curves and 3D curves. **Profile** takes
just the selected region's outline and holes. **Edge** takes one model edge and
**Face boundary** takes all the rims of a face. You can combine source types.
Switch to **Target faces**, click each face the curves should land on, then click **Apply**.
Faces picked with **Shift** are in the same list.
Click a pick again to remove it. Undo removes the batch in one step.

**Direction** follows the normal of **This sketch** or of each **Source sketch**.
Model edges and face boundaries always use the receiving sketch's normal. Each face
trims its own piece. The tool lists sources that miss every face. If all miss, it keeps
the sketch unchanged.

A curve stops at the edge of the face. Turn on **Continue past the face's edge** to let it
follow the face's surface beyond the edge until the curve ends. The option works with whole sketch
curves. It is off for model edges, face boundaries and profiles cut by crossing curves. In a command it is `"past_edge": true`.

To start a boss on a cylinder, project a closed profile along **Source sketch** onto
one cylindrical face. Finish the receiving sketch, select it in the Browser, and start
**Extrude**. The original profile and **From Object** face are filled in for you.
Use **One Side** and **Distance** with no taper. Choose **New Body** for a separate
boss or **Join** to add it to the cylinder. Both ends follow the cylinder.
The same shortcut works on a plane. It needs one complete profile in the root component.
A clipped arc alone cannot define a solid.

A spatial curve can also be the path for **Pipe**, even on a sphere. For a tool that
needs a flat profile, open a sketch on the plane you want, choose **Project** with
**Projection Link** on and select the projected wire. Finish that sketch and use its profile.

For example, to project a finished sketch named `Path` across two adjoining plates,
run the following command while editing the receiving sketch.

```json
{
  "command": "sketch.project_to_surface",
  "params": {
    "sources": [{"sketch": "Path"}],
    "faces": [
      {"body": "Left", "face": [4, 3, 5]},
      {"body": "Right", "face": [16, 3, 5]}
    ]
  }
}
```

To select just the first profile use `{"sketch":"Path","profile":0}`. Model picks give a
body name and a point on the edge or face in millimetres, for example
`{"body":"Plate","edge":[5,0,10]}`. A command takes up to 100 faces, and up to
1000 curves times faces. The original `curves` and single `face` inputs still work.

**Constraining to the model.** Projected geometry is fixed where its source puts it, so
constrain and dimension the sketch's own geometry to it. The constraint tools and Dimension
take a model edge or vertex directly, and another sketch's curve too: the click projects it
into the sketch first (the status line says so) and uses the projection. An origin or
construction plane seen edge-on, a line in the view, can be picked by Coincident, Collinear,
Parallel, Perpendicular, Tangent, Symmetry and Dimension: it stands for the line where it cuts
the sketch, and what you hold to it follows the plane. Projected points
carry their projection or lost colours, Break Link sits with the projection's actions, and
projections are listed under their sketch in the browser; the history lists them too with "Show sketch contents" in its ⋯ menu.
A consistent constraint only between projections is kept and reported as redundant, as on
other fixed geometry. Commands can request `if_redundant: "refuse"` to refuse it instead.
A conflicting constraint is always refused. A dimension on projected geometry alone can
only be driven, and Fix says projected geometry is fixed already. When a source changes shape
(a fillet or chamfer added before the sketch), the projection is made again and its curves and
points keep their ids wherever the new geometry continues the old (a shortened edge on the same
line, a hole of the same size), so the constraints and dimensions on them stay; those on
geometry that is gone, such as a corner cut away, are removed and the sketch's warning names
them.

**Projecting from another part.** Geometry picked on another component is read from the exact
placement it was picked on: an edge of the second copy of a part (`A:2`) follows `A:2` when
it is moved or turned, and moving `A:1` changes nothing. The projection is worked out in the
placement of the sketch's own component it was made in (the active one when the sketch's
component is active), so moving the sketch's component moves it the other way, moving both
together leaves it as it is, and a sketch made in a second copy of its component (`B:2`)
keeps that view when the design is saved and opened again. Scripts give the placement as an
occurrence path: `sketch.project {refs: [{edge: [x,y,z], body: "Plate", path: [occurrence
ids]}]}` (the browser's instance names, such as `Plate (A:2)`, work too). With `strict_occurrence_references: true`, a sketch cannot project another copy of its own
component or a part inside that copy. A sketch of a part placed more than once then needs
an explicit `path`. The input defaults to false on `sketch.project`, `sketch.intersect` and
`sketch.include_3d`: ambiguous sketches and other placements of the receiving component
keep main's ordinary links. Own-sketch and later-timeline references remain refused.
Picking in the app sends the strict input and the displayed copy's path; command
callers can choose it explicitly. Whatever the sketch is constrained to and the features
built on it are rebuilt with it.

A curve or point of another component's sketch is the exception when that component is placed
once: the projection keeps the place it had relative to the sketch's component when it was
made, so joint motion carries the two parts together. A sketch of a component placed more than
once is read from the placement its `path` names, as body geometry is.

Body geometry from a part placed only once keeps following uncaptured moves while its
projection is refreshed, as before. Projections from repeated placements follow captured
positions: a move kept pending (`occurrence.move` with `capture: false`) is not followed until
it is captured. Each projection is listed
under its sketch in the browser and history, with the placement it reads and its state (lost,
frozen, pending). Its eye hides it without changing the sketch (it still bounds profiles), and
its menu offers:

- **Update References** (`sketch.update_references {sketch?, capture?, files?, reproject?}`) reads every
  projection where its source is now, solves and stores the sketch and rebuilds what follows,
  reporting each projection changed, unchanged, frozen or lost and any feature that failed.
  `capture: true` first captures the pending moves of the placements it reads; `files: true`
  first runs **Update Links** for each linked design, and reports a design whose file cannot
  be read as unavailable while its bodies stay usable.
- **Freeze Link** (`sketch.freeze_link`) keeps the projection as it is until **Resume Link**
  (`sketch.resume_link`).
- **Remove Projection** (`sketch.remove_link`) deletes the projection's curves and points and
  the constraints on them; **Break Link** keeps them as ordinary geometry instead. Deleting
  some of a projected face's curves breaks the remaining link by default. With
  `preserve_projection_link: true`, Delete keeps identifiable remaining edges linked.
  Both `sketch.delete` and `selection.delete` take this input, including dry runs.
  Deleting in the app sends true. The projection remembers the
  source edges they came from by name, so exactly those stay deleted when it is updated, the
  part moves or the face is resized. Where the deleted curves can't be told apart that way (part
  of a source edge, one of edges told apart only by number such as half a hole, or a projection
  not made of a face's edges: a silhouette, a section, a mesh body's face), the curves left are
  broken off where they are, as Break Link does, and keep their construction setting; the
  command's `broken_links` says which and why. If a deleted member's source edge no longer exists,
  the projection is reported lost and keeps its last geometry until it is repaired or removed.

A projection whose source is gone keeps the last geometry it was stored with (Update
References stores it) and says it is lost; it is never moved onto another copy of the part
or a nearby edge. **Repair Link…** in a lost projection's menu (while its sketch is edited)
starts a pick: the edge, face or vertex clicked next becomes its source
(`sketch.repair_link {link, ref}`), keeping its curve ids and the constraints on them when the
new geometry has the same shape. `sketch.references` lists every projection with its source,
placements and status; `stale` means the model already shows the projection where its source
is now and only the stored sketch is behind (editing the sketch or Update References stores it).
Each entry also says `stale` (what it stores differs from what its source gives now, a frozen
projection too, which `status` reports as `frozen`), `lost`, `missing_edges` (the source edges,
by persistent name, its curves were projected from that are gone) and `stale_curves` (the curves
whose edge is gone or whose geometry differs from the source now). `sketch.update_references
{reproject: true}` also reads the frozen projections once: their stale and orphaned curves
are brought up to date, the healthy ones keep their ids and the constraints on them, and the
projections stay frozen.

A sketch on a construction plane built from the model (through a sketch line, through three
points, midway between two faces…) projects, intersects, includes and holds text like a sketch
on any other plane, and its links follow when a parameter moves that plane.

Run from a script or the control channel, every command that adds sketch geometry returns the
ids of what it added (`created: {points, curves, constraints, dimensions}`). Ids are stable and
never reused within a sketch, even after a delete, so a script can dimension or constrain the new
geometry right away.

Extend finds intersections with exact ellipses, rational conics and spline spans. It keeps the
original line or circular support and extends only beyond the selected endpoint; conflicting
constraints or an ambiguous overlap leave the sketch unchanged.
A line end that is only held on a curve (coincident to it) lets go of it, so the line itself is lengthened. An end that is fixed, or coincident with a point that no curve uses, also lets the line run on: the point stays where it was. If the end cannot be moved there (a dimension holds the line's length, say), it stays on the curve and a second line is added from it.
An end that is the same point as another curve, or coincident with another curve's end,
moves to the boundary when that point can move with it. When the point has to stay, the
line takes a new end and the old point stays. When a dimension or another constraint on
that line stops it from lengthening, Extend names that constraint and leaves the sketch
unchanged.
A conic grows along the conic itself, out to the first curve in its way: its end and apex
move onto the longer piece of the same conic, and it keeps its id. When something else holds
that end or the apex, or the longer piece would curve past half an ellipse, a new conic of the
same curve is added from the end instead.
To extend two lines or arcs until they meet, hold Shift and click the first curve, then Shift-click the second: both grow to where they cross and are joined there, in one undo step.

Closed convex chains of tangent lines and circular arcs support inward offsets that consume
a rounded corner. When the offset passes the corner radius, the neighbouring straight
supports meet at a sharp corner. The surviving lines and endpoint IDs stay stable; the
retired arcs return under their original IDs if a later edit restores their radius.
Whole-boundary profile selections follow this transition through save and reopen, so an
extruded lip can remain associative. Existing eligible closed analytic offsets upgrade
without changing their saved geometry or IDs.

This transition requires a closed convex boundary with tangent junctions and a certified
nonempty region. An extinguished arc referenced individually by a constraint or another
offset cannot retire. Creating another offset from an already sharp retired boundary also
requires breaking its association first. Mixed free-form chains keep their existing
behavior. Break Offset Association freezes the current boundary, including
private arc centres and construction flags, for independent editing.

Other chains of lines and arcs, such as an L with a small fillet in its inside corner or an
open chain, get a sharp corner too where the offset uses up a fillet. There the arc is left
out for good: the corner follows a new distance, but a distance that would leave the arc
room again is refused, and the offset has to be deleted and made again.

**Ends** closes an offset of an open chain, with straight lines (**Line**) or half circles
(**Arc**) at both ends. A one-sided offset is joined to the curves you picked, a symmetric or
two-sided one to its other side. The new curves are ordinary sketch geometry and follow the
distance. **Open** leaves the ends as they are. With **Free endpoints**, a half circle keeps
the two ends it joins straight across from each other; a line lets them slide.

An offset's distance dimension can be made driven, as any other dimension
(`sketch.toggle_driven`). The offset curves then stay one offset of their sources, at one
distance for the whole offset, and other constraints set that distance: a dimension to
another line, or a tangency. The dimension shows the distance they set. This works for
offsets of lines, arcs and circles. A rounded convex outline whose corners can retire, and an
offset of a spline, ellipse or conic, keep a driving distance.

The two ends of an open offset stay straight across from the ends of its sources. With
**Free ends** on they slide along the offset instead. An offset gets Free ends by itself where
its end and its source's end are held to each other in a way they can't both keep: with a
leaning wall and its offset both ending on one level line, each would push the other on with
every edit.

A dimension placed on one of an offset's own curves drives the offset's sources: the side of
an offset rectangle dimensioned to a new length resizes the source rectangle to keep the
offset's distance, as if the source side were dimensioned to that length plus twice the
offset distance. This works where the offset's curves can be held one offset of their
sources while the sketch solves — lines, arcs, and chains of them. An offset of a lone
circle, a rounded convex outline or a spline keeps its curves derived from the source, so a
dimension on those measures only: it is refused as driving or placed as a reference.

Offsets of smooth ellipses, conics and splines follow their source after dimension changes,
dragging and reopening a design. Their stored cubic spline has a whole-span normal-distance
error bound of 0.002 mm. Singular tangents, curvature cusps, possible self-intersections and
excessive subdivisions are refused. Offset these curves individually: mixed chain junctions
currently require separate geometry. `sketch.offset.break` releases an offset for independent
editing, and undo restores its association. Older independently sampled offsets remain independent.
The fit points of such an offset stay hidden, except the two ends of an open one: lines and
arcs snap to them and stay coincident with them as the offset follows its source, so the gap
between a spline and its offset can be closed into a profile.
Smooth open and newly created smooth closed offsets can be offset again, including bounded
refinement after a source edit. New closed outputs use a periodic cubic fit with continuous
tangent and curvature at the seam. Break Offset Association preserves that interpolation,
and its closing point remains joined when dragged. Deleting an output also removes its
unused private fit points; deleting a source with a retained dependent is refused.

For explicit closed fit splines, `sketch.spline.fit_point` accepts `periodic: true` and at
least three distinct cyclic samples. It closes the loop automatically. Existing calls and
older saved closed splines retain natural interpolation; older associative closed offsets
also retain their saved natural fit. A legacy seam without a unique normal still refuses
another offset. Periodic intent is stored on each curve and survives save, reopen and Break.
While drawing a fit spline, click its starting point after three distinct samples to close
it smoothly. Right-click finishes an ordinary natural fit. Offset accepts both ellipse
handles and dense fitted curves; the second click sets the side and distance from the curve.

**Control Point Spline** draws a cubic unless you give it another degree. While the tool runs,
the sketch palette's **Feature Options** has a **Degree** row: type a whole number from 1 to 9, or
use its arrows. The preview follows it, also for a spline already being drawn, and the degree stays
for the next spline until you change it. A spline with fewer than degree + 1 control points takes
the highest degree its points allow. Clicking the first control point again closes the spline
into a loop once it has degree + 1 points; a closed spline takes degree 3 to 9, so at degree 1 or 2
it does not close. In a 3D sketch, a spline that leaves the plane is a 3D control point spline,
which is always a cubic. In a script, `sketch.spline.control_point` takes the same `degree`
(default 3).

**Fit Spline Within Tolerance** turns a contour of many points into one smooth spline: give
the points (2 to 10000, plain coordinates, in order along the contour) and a tolerance
(default 0.01 mm), and it fits the spline through as few of the points as keep every point
within it, reporting the deviation it reached (`sketch.spline.fit_tolerance` from scripts and
agents). Use it for a contour that comes from a computation — a traced outline, a scanned
section or a generated shape — which is past the 500 points a fit point spline takes. When
even 500 spline points cannot reach the tolerance it refuses, naming the deviation reached:
the points may be too rough for a smooth spline, or the tolerance too tight.

**Equation Curve** draws a curve from formulas instead of clicks: x(t) and y(t) over a range of
t, or y = f(x) over a range of x, using the design's parameters. [Equation curves](equation-curves.md)
walks through it step by step, with pictures and examples (a line, a parabola, a wave, a circle,
a spiral, a gear tooth's involute). Right-click the curve and choose **Edit Equation Curve** to
change the formulas (`sketch.equation_curve` and `sketch.equation_curve.edit` from scripts and agents).

While drawing in a planar sketch, **Construction** (X) changes the line type without
ending the tool or losing picked points and inline values. The preview and hover feedback
keep construction dashes and centerline dash-dot patterns visible. With curves selected,
Construction changes those curves as before.

The pointer snaps to existing sketch points, to a line's midpoint, and to **where two
curves cross** (two lines, a line and a circle or arc, or two circles or arcs). The snap
hint shows **X**. The new point stays on both curves when either one moves. Hold **Shift**
to prefer a line midpoint instead; hold Ctrl/Cmd or Alt/Option (the default suppress chord)
to stop snapping for that gesture. Scripts pass `"x:<curve>+<curve>:x,y"` as a point
argument, the same way `"mid:<line>"` and `"on:<curve>:x,y"` work.

**Line** also snaps parallel or perpendicular to other lines. A line started at the end of a
slanted line snaps straight on from it. A dashed guide and the constraint's icon show the snap, and
the click adds the constraint: Parallel, Perpendicular or, straight on, Collinear.

A **Line** can start and end anywhere on another line, and its end stays on that line. Where it
meets the line at a right angle, the snap hint shows **⊥** beside the point-on-curve sign, and the
click adds a Perpendicular constraint. A horizontal or vertical line gets that constraint instead.

To trace between existing points, start **Line** and clear **Infer constraints** in the Sketch
Palette under **Feature Options**. The endpoints still snap to the points you pick. Guides still
show where the line will land, but the line stays free to change direction when the points move.
Dimensions you type still apply. Inference is on by default. Line remembers your choice.

With Preferences › Sketch › **Line up with other sketch points while drawing** turned on (it's
off by default), the pointer also **lines up** while drawing with the sketch's points on screen:
line ends, centres, standalone points and the origin, and the shape's own earlier points. It also
lines up with the midpoint of a line you just hovered, whose dotted guide is showing. It
lines up on both axes at once, level with one point and plumb with another, so a rectangle drawn
beside another can take its height from one and its width from a point below. A line kept
horizontal or vertical from its start can still end under or beside another point. A dotted guide
runs from each point it lines up with, and the snap hint shows **H**, **V** or **H+V**.
With **Infer constraints** off in Line, the guides only position the point. Otherwise, the click
adds a Horizontal or Vertical constraint for each alignment the sketch does not already specify.
Undo removes these constraints with the shape. With **Line up with other sketch points while
drawing** off, drawing lines up only with the previous point, one axis at a time.

### Move and copy about world axes

Open **Move/Copy Sketch Entities** (M) and select the curves or points to move. Enable
the **3D manipulator** to use world X, Y and Z. Drag an arrow to move along its axis or
a ring to rotate about it. The dialog accepts distances and angles for each axis.
Enable **Create Copy** to move a copy and retain the source geometry.

Enable **Move anchor** to change where the arrows and rings sit without moving the
selected geometry or changing its preview. Place the anchor on a line with a click,
drag it along an axis, or enter its coordinates. With sketch **Snap** on, it can snap
to line ends, midpoints and grid spacing along a line. Turn **Move anchor** off to move
or rotate the geometry about the new anchor.

Moving supported planar geometry out of its sketch plane turns it into 3D curves.
Complete circles and arc segments keep their exact geometry. Planar constraints and
filled profiles no longer apply to geometry that leaves the plane. A spatial copy
keeps those constraints and profiles on the original. **Cancel** discards the preview.

Scripts call `sketch.move` with `spatial.translate` and `spatial.center` in world
millimetres and `spatial.rotation` in degrees about X, then Y, then Z. Use the
`spatial` form on its own, without the sketch-relative `translate`, `z`, `angle`
or `center` fields.

```json
{"command":"sketch.move","params":{"entities":["l1"],"copy":true,"spatial":{"translate":[0,0,10],"rotation":[0,45,0],"center":[0,0,0]}}}
```

### Drawing in 3D

Enable **3D Sketch** in the Sketch Palette to draw lines, arcs, splines and points off the plane.
An [equation curve](equation-curves.md) takes a third rule, **z(t)**, there too.

A 3D sketch has two kinds of spline. **3D Spline** passes through every point you click.
**3D Control Point Spline** starts on the first point you click and ends on the last; the points
between are control points that pull the curve towards them without lying on it. A dashed
polygon joins the control points. Drag a control point to reshape the curve, as you drag a fit
point: the curve stays smooth along its whole length. The Control Point Spline tool on the Sketch
tab draws the same curve when a click leaves the sketch plane. Pipe, Sweep and Loft follow either
kind of spline as a path or a rail.

**3D Sketch**, in the menu of the Model tab's Sketch panel, starts such a sketch in one step: it
asks for no plane, turns 3D Sketch on and starts 3D Line, and the view stays as it is. In that
sketch **Line**, on the Sketch tab, in a menu or on its key, starts 3D Line again. The sketch
rests on the XY origin plane of the active component. With a 3D tool, a click in empty space lands
on the XY, YZ or ZX plane that faces the view, through the last point placed: turn the view to a
side to draw on that side. The label beside the cursor names the plane. (A sketch on a plane you
picked, with 3D Sketch turned on afterwards, keeps that plane for such clicks.) To land elsewhere,
press Tab in 3D Line for another plane (see below), snap to a vertex, edge or face of the model or
to a point already drawn in 3D, or finish the line, click one of its points and drag the X, Y or Z
arrow.

**3D Line** draws in a plane. A click that snaps to nothing lands on that plane, at any angle,
as a line does in a flat sketch. In a sketch started with 3D Sketch it is the plane facing the
view, as above, until you press Tab; on a plane you picked it starts parallel to that plane. It
passes through the last point you clicked, or through the sketch origin before the first. Press Tab to
step it through XY, YZ and ZX: draw the segments that lie in one plane, press Tab where the path
turns into the next, and carry on. They are the active component's planes, so in a component you
turned they turn with it. The status bar and a label beside the cursor name the plane.
Once you have pressed Tab the plane stays as it is after each point and while you orbit, pan or
zoom, until you press Tab again or start the tool again. In a flat sketch, and in every other tool, Tab does what it did before.
Near the X, Y or Z line through the last point the next point snaps onto that line, and the segment
is held along the axis. Bring the pointer to where the line meets a face and the point lands on the
face; move on past it and the line goes through.

**Fillet** rounds the corner where two 3D lines share an end point, for the bends of a tube or
pipe path: pick the two lines and give the radius. Both lines are shortened and a 3D arc in
their plane joins them, tangent to both. The radius is a dimension with its own parameter, so
you can change it later. A constraint that held the sharp corner (a fixed point, a dimension to
it, a third curve joined there) holds a 3D point that stays at the corner on both lines. Fillet
takes no other 3D curve, and Chamfer takes none. Scripts call `sketch.fillet` with the two lines
as `a` and `b`.

**3D Blend Curve**, in the same menu, joins an end of one 3D curve to an end of another with a
smooth curve that is tangent to both. Click near an end of the first curve, then near an end of
the second; the curve the second click would make shows before you click. The ends can belong
to a 3D line, arc or spline, or to a model edge that **Include 3D Geometry** brought into the
sketch. The result is a 3D control point spline of four control points, joined to both ends, so
its ends go with the curves' ends, but its inner control points stay where they were made: after
you move a joined end or change the direction of one of the curves, delete the blend and make it
again, or make it from a script with `continuity`. Scripts call `sketch.blend_curve3d` with the
two ends as `a` and `b`, each a curve's id and `.start` or `.end`, such as `w1.end`. With
`continuity` set to `g1`, `g2`, `g3` or `g4` the blend follows its curves: when one of them moves
or turns it is made again from them, as long as its ends stay on theirs, and its inner control
points are theirs to set. A constraint on one of them, or on the blend as a curve (a tangency,
say), takes the blend over for good: it keeps its shape from then on. Above `g1` it is one curve
of degree 5, 7 or 9 that also matches each curve's curvature where it meets it (an arc's 1/R
towards its centre), then the curvature's rate and the twist out of its plane (torsion), then one
more derivative: for rails and boundary curves of smooth surfaces.

Enable **Select 3D sketch curve points** in **Preferences > Sketch** to show and select drawn
3D curve points as construction references after finishing the sketch. This option is off by default.
For example, choose **Offset Plane**, select its base plane, then select a spline point in
the **Through point** field. The plane follows that point when the curve is edited. Interior
points work as well as endpoints, and references use their full 3D positions. Hole placement
continues to use planar sketch points; drawn 3D curve points are not Hole targets.
While placing these points, you can snap to points on other visible sketches. For a bridge
line, start Line and click an endpoint on each source sketch; each endpoint uses its source
plane, even when that plane differs from the active sketch. These snaps capture positions;
they do not create associative links to the source points.
New 3D geometry follows its sketch's component placement, including the selected occurrence
and pending position changes. Click a drawn fit point to show its move triad; its arrows move
along world X, Y and Z. With a drawn 3D curve picked, **Move/Copy Sketch Entities** shows its
triad at the centre of the curve's bounding box (the middle of a line). Scripts also supply world coordinates to `sketch.line3d`,
`sketch.arc3d`, `sketch.spline3d`, `sketch.spline3d.control_point`, `sketch.point3d` and
`sketch.move3d`. Activate the desired occurrence before
editing an explicit sketch belonging to a component with multiple placements.

Older drawn or detached 3D wires keep their saved world positions. Included and surface-linked
wires with an explicit component marker keep that meaning after the link is broken. Old files
whose links became lost after an incorrectly scoped cross-component refresh may require a
fresh link once the source is available; their stored point values are preserved on opening.

## Constraints and dimensions

**Horizontal/Vertical** accepts a click on a line or clicks on two distinct sketch points,
including the origin, endpoints and circle centres. For two points, it chooses horizontal
or vertical alignment from their current positions. With a point already picked, a click on a
line's midpoint takes that midpoint, the way the line's ends are taken. Hold **Shift** near a
line's midpoint to highlight and select it as either point. The midpoint follows both endpoints
as the line moves, resizes or rotates. Two line midpoints can also be aligned. Hovering and the
first pick are only previews; Esc cancels them without changing the sketch. Accepting the second
pick reuses or creates a sketch point with an ordinary Midpoint constraint, then adds the H/V
constraint in one undo step. Both constraints can be selected and deleted independently; deleting
either keeps the point. After a fillet or chamfer, its Midpoint constraint refers to the original
full side, retained as construction geometry, just like a manually constrained midpoint.

Before starting a tool, select two to 200 points to align them together. To select a line's
midpoint, hover over its middle until **MID** appears, then click. Shift-click to add more
midpoints or ordinary points. Choose **Horizontal Constraint** or **Vertical Constraint** from
the right-click menu. Every selected point shares the same height or the same x coordinate.
For N independent points, each direction removes N−1 degrees of freedom in one undo step.
Applying both directions places all the points together while keeping them distinct.
Midpoints stay attached to their edges. A conflicting or refused redundant relation cancels
the whole operation.

**Horizontal** and **Vertical**, in the Constrain drop-down, take the same picks but always go the
way they say, whichever way the line or the points run now; a line running the other way is turned
keeping its length. While either is on, a thin dashed guide runs along its direction through the
cursor. Scripts call them as `sketch.constraint.horizontal` and `sketch.constraint.vertical`, with
`line` or `points` and no `mode`.

Scripts use the same command, with a midpoint reference in the `points` array:

```json
{"command":"sketch.constraint.horizontal_vertical","params":{"points":[{"midpoint":"l1"},"c1.center"],"mode":"vertical"}}
```

`points` accepts 2 to 200 distinct references. Each point after the first is aligned with the first.
`mode` can be `horizontal` or `vertical`; omitting it chooses from the first two points' current
positions and uses that direction for the whole list.

The solver is SolidCraft's own (damped Gauss–Newton with degree-of-freedom analysis). Constraints:
coincident, horizontal/vertical, parallel, perpendicular, tangent, equal, concentric, collinear,
midpoint, symmetry, fix, curvature (G2) and polygon. **Sketch Dimension** (D) adds linear,
aligned, horizontal, vertical, point-to-line, line-to-circle, point-to-circle, circle-to-circle,
radius, diameter, arc length and angle dimensions. For an arc's length, click the arc and then one of its end points.
An ellipse is drawn with its major and minor axes as construction lines through its centre
(Preferences › Sketch › Draw ellipses with their axes; turned off, the ellipse is drawn alone,
and D on an ellipse gives its minor radius wherever the value is pulled, as before).
As with a Center Rectangle's diagonals, trim, extend and break stop at them, and they stay when the
ellipse is deleted.
Click the ellipse and pull the value across its major axis for the major half-axis, or out past an
end of the major axis for the minor half-axis, also on an ellipse whose axis lines were deleted;
once one half-axis has a dimension, the next click on the ellipse gives the other;
click an axis line for the whole axis. Each is a parameter
(`d1`, `d2`, …), so it can hold an expression.

**Concentric** accepts two circles or arcs, or a circle or arc and a sketch point (including the
origin). Preselect the pair and choose Concentric, or start the tool and pick both, in either order.

Press D, click what you want to measure and type the value: as soon as the click settles the
dimension (one line, circle or arc, or the second point or line of a distance or angle), its
value box takes the keyboard with the measured value selected, so typing replaces it. Numbers,
units (`1 in`), expressions (`2*width`) and parameter names all work; letters go into the box,
not to tool shortcuts. `width = 40` (or `#width = 40`) defines the user parameter `width` and dimensions with it,
in one step. While you type, the dimension text follows the cursor, and Enter places
it there (or in its default place if you haven't moved the cursor) as one undo step. Esc
cancels the dimension.

For a turned part, press **D**, click the profile line and the sketch axis, then type
`1:10` and press **Enter**. The ratio gives the change in **diameter** over the distance
along the axis. Over 100 mm the radius changes by 5 mm. Change the run to 120 mm and
the radius changes by 6 mm. Double-click the ratio and type `-1:10` to reverse the taper.
A positive ratio turns counterclockwise from the axis. With two ordinary lines,
pick the reference line first.

The first length dimension of a sketch with nothing sized yet scales the drawing it measures
to its value, so the shape stays as drawn; separate shapes that nothing joins keep their
size. To have the first dimension size only what it measures, turn off **The first dimension
scales the drawing** in Preferences › Sketch.

You can still place the text first. Before you type, a click on empty sketch space puts the
text there and keeps the value box focused; a click on another point or line makes the
dimension a distance or angle instead; Tab leaves the picks waiting for a click to place the
text.

To keep new values in the middle, turn on **Values in the middle** under **More** in the Sketch
Palette. The value then goes halfway between the ends of its dimension line, or halfway round an
angle or arc, and the cursor sets only how far out it goes. A radius or diameter still goes where
the cursor is. The option starts off and is kept for the next time. It moves no dimension you
already have, and you can still drag a value along its line afterwards.

To change a dimension you already have, double-click it, or, with Sketch Dimension on and
nothing picked yet, click it once: its value box opens with the value selected, Enter applies,
and the tool stays on for the next dimension. The dimension's text always takes the click; its
lines take it only away from sketch points and curves, which still start a new dimension.

To move a dimension's text, drag it. To move several together, select them and drag one of them:
they all move by the same amount, in one undo step. Geometry selected with them stays where it is.

To type values in a small window instead, set **Preferences › Sketch › Dimension values** to
**In a window**. The Dimension tool then places the text first: click what you want to
measure, then where the text goes, and the window opens there (double-clicking a dimension
opens it too). Its field takes the same numbers, units, expressions and parameter names as the
box, and the sketch shows the value as you type. Its field opens with the value selected, so the
first key you type replaces it; click in the field to put the caret where you want it. The arrows
beside the field, Up and Down, and the mouse wheel over the field step a number by **Window
steps** (1 mm and 1° unless you change them; Shift steps ten times as far, Alt a tenth), keeping
the unit it is written in. The check (or Enter) applies the value as one undo step and the tool
stays on for the next dimension; the cross (or Esc) drops this dimension only, and Esc with no
window open puts the tool down.

To have shapes dimensioned as you draw them, turn on **Dimension new shapes** in Preferences ›
Sketch (it is off by default). Each line, rectangle, circle, arc, slot, polygon or ellipse you draw
then gets all its dimensions at the sizes you drew: a line its length and angle, a rectangle its
width and height, a circle its diameter, an ellipse its major and minor radius, and so on. Values you type in the drawing boxes win, and a size
the sketch already sets (the angle of a line that snapped horizontal) is left out. The shape and
its dimensions are one undo step. In scripts, `sketch.draw.dimensioned` takes `"as_drawn": true`.

Tick **Also place them from the origin (fully constrained)** as well, and each new shape is also
dimensioned from the sketch origin until nothing of it is left free: a horizontal and a vertical
distance to its centre or first point, and one more where the shape could still turn (a polygon,
a rectangle drawn at an angle). A shape already attached to the origin or to geometry that is
placed gets none, and a point on an axis is put on that axis rather than given a 0 distance.
In scripts: `"locate": true`.

Between two points, or on a line, that don't line up with an axis, where you place the
dimension picks what it measures: across from them, the distance between them; above or below
them, the horizontal distance; beside them, the vertical distance.

A line and a circle or arc (click the line, then the circle's edge, or the other way round)
measure from the line to the circle's edge, square to the line: the gap between them, 0 when
the circle touches the line. When the line cuts through the circle, the dimension measures how
far the edge reaches past the line instead. An arc is measured to the circle it lies on. For
the distance to the centre, click the centre point instead of the edge. In scripts:
`{"command": "sketch.dimension", "params": {"entities": ["l1", "c1"], "value": 5}}`.

A point and a circle or arc measure from the point to the circle's edge, along the radius
through the point: 0 puts the point on the circle, and a point inside the circle measures how
far within the edge it lies. Click the side of the circle that faces away from the point to
measure to that far edge instead. Where you place the dimension picks the direction, as for two
points: above or below them, the horizontal distance; beside them, the vertical distance. A
horizontal distance goes to the circle's leftmost or rightmost point, whichever side of the
centre you clicked, and a vertical one to its lowest or highest. The same holds for a round
edge of a body, such as a hole's rim, clicked straight in the view. In scripts, `far` lists the
circles measured to their far edge:
`{"command": "sketch.dimension", "params": {"entities": ["origin", "c1"], "far": ["c1"], "type": "horizontal"}}`.

Two circles or arcs measure between their edges, along the line
through their centres: the gap between them (0 when they touch), how far they overlap when they
cross, or, when one lies inside the other, the narrowest gap between them (the thinnest part of
the wall). For the distance between the centres, click the two centre points instead.

A dimension the sketch can't take, because the geometry is already fixed by other constraints
and dimensions, is added as a driven (reference) dimension instead: it is shown in
parentheses, measures the sketch, and has no value to edit.

For **Coincident**, pick two points, a point and a curve (in either order), or two
distinct straight lines. Two lines join their closest pair of endpoints; the first
picked line stays in place when the existing constraints allow it. Pick endpoints
explicitly when you want to connect a different pair.

Horizontal/Vertical also applies immediately to one selected line or two or more distinct
selected points. Shift-click to add the remaining points before choosing the constraint.

For Parallel, Perpendicular, Equal, Tangent, Concentric and Collinear, select exactly two
sketch curves (Shift-click to add the second) and choose the constraint to apply it immediately.
You can also start the constraint first and then pick its curves. An incomplete or incompatible
selection leaves the tool ready for ordinary picking.

In a 2D sketch, pick a line and a circular arc in either order and choose **Equal** to
match the line to the length along the arc. For example, a fixed semicircle of radius
5 mm makes a free line about 15.708 mm long. Fix the line instead and the arc adjusts.
Picking two arcs, two circles, or a circle and an arc still matches their radii.
If you copy just the line and paste it back into the same sketch, the copy stays
equal to the original arc. If you delete the arc or replace it with a full circle
before pasting, the line pastes without that constraint.

Coincident accepts an exact selection of two points or a point and a curve. Midpoint
accepts one point and one line, in either selection order, or two lines: the second line
moves (keeping its length) until its midpoint sits on the first line's midpoint,
and stays centred there as either line changes. Symmetry takes two entities that
mirror each other (two points, two lines, or two circles or arcs) and the line or point they
mirror about, in any order: what each pick is decides its role. Two points or two circles and
a line mirror about the line. Two lines or two circles and a point mirror about the point. With three lines,
the one construction line or centerline among them is the symmetry line. With three lines
without one, or three points, the last pick is the symmetry line or centre.
Successful constraints clear the selection; rejected constraints preserve it.

Under-constrained geometry is blue and fully constrained geometry turns dark, and the status
shows the remaining degrees of freedom. A constraint or dimension that would over-constrain the
sketch is refused rather than applied. Drag a point to move it; the solver keeps every
constraint while you drag.

A loose construction line counts too, although the shape itself may be fully placed. Turn on
**More › Ignore loose construction** in the Sketch Palette to count only what can still
move the drawing. The palette, the status bar and the Sketch Report then leave out what is free in
construction geometry alone; a construction line that carries part of the drawing still counts.
The option is off until you turn it on, and it is kept for the next sketch.

If sketch lines are hard to see on your screen, Preferences › Sketch › **Sketch line thickness**
draws them up to three times as thick, in the open sketch and in finished ones. The colours come
from the theme (Preferences › Appearance).

A sketch's constraints can still come to conflict through a change elsewhere: a parameter, or an
earlier sketch that projected geometry follows. While they do, the curves and points a failing
constraint holds, and that constraint's glyph or dimension, are drawn in the conflict colour (red;
the theme key `sketch_conflict`, which follows a theme's `error` colour unless the theme sets it),
so the constraint to change or remove is easy to find. Constraints that are only redundant (implied
by others, still holding) keep their usual look. Preferences › Sketch › **Conflicting geometry in
the conflict colour** (on by default) turns this off: then only the glyphs and dimensions of the
failing constraints are red, as in earlier versions.

With **Constraints** visible and no tool or dialog open, the Sketch Palette offers
**Select redundant constraints** when the solver finds individual geometric constraints
implied by others. For example, two horizontal lines are already parallel. Select the
redundant constraints to highlight their symbols, then press **Delete** to remove them
or **Esc** to clear the selection. One undo restores the deleted constraints.
The selection leaves out dimensions, constraints held by groups or owned by patterns,
and shared midpoint symbols whose deletion could remove other constraints.

## Profiles

Closed loops become profiles automatically, including regions split by crossing lines and
islands inside outlines. Extrude, revolve, sweep and loft pick profiles.

A feature remembers a picked profile by the curves around it, not by where it was clicked:
`"profiles": [{"curves": ["l1", "l2", "a1", "l3"]}]` (or `[{"curves": ["c1"]}]` for a circle)
picks the region whose outer loop is made of exactly those curves, or the pieces of them that
other curves cut off. It is found again on every recompute, so the feature keeps the same region
when a parameter moves the geometry. Islands inside the region are its holes. When a sketch pattern
gets more or fewer copies, the region has the new number of them along its outline and in its holes:
a gear picked with 10 teeth is still the gear with 13 or 3. With fewer copies the feature gives a
warning that names the curves that are gone, because a curve you deleted looks the same. When no region, or
more than one (both halves of a circle cut by a line), is bounded by exactly those curves, the
feature reports an error rather than taking another region. Profiles picked by index or by point
(`[{"point": [x, y]}]`) are stored the same way when the feature is made.

## Measurement units

Change the current design through **Document Settings > Units** in the browser.
The units preference applies to new designs. Existing sketch annotations, live drawing
lengths and Measure follow the current design units without resizing geometry.
Inches display at least three decimal places and retain a meaningful fourth digit;
a higher display precision can be selected in Preferences. Bare length values typed
in the dimension tool use the current design units. Explicit units such as `25.4 mm`
remain valid in an inch design. Angular dimensions keep their angular units. Deliberately typed four-place inch literals
retain trailing zeros. Component/canvas distance controls and inspection, parts-library
and flat-pattern measurements follow design units too; parameter expressions and metric
standard names retain their explicit authored units.

Measure shows the currently selected distance (centre, minimum or maximum) and separate X, Y and Z
distances on the canvas. The component dimensions follow the world axes and remain visible
until the Measure dialog closes. To hide these extra lines and labels, turn off
**Preferences > Graphics > Show X/Y/Z distances**. The choice is saved between runs.
Drag the distance or an X, Y or Z label to move it away from the part; a moved label keeps a
line to what it measures. Double-click a label to put it back. Measuring other items starts the
labels in their own places again.

### Mirroring while you draw

Select a straight line or a sketch axis, then turn on **Mirror while drawing** under **More** in
the Sketch Palette. Every curve and point you draw next also appears on the other side of that
line, tied to the original by symmetry as Mirror ties it, and one undo takes both away. Lines
drawn one after another join up on the other side too. A curve that is its own mirror image, such
as a circle on the line, is not doubled. Text, projected edges and 3D lines and points are not
mirrored. Turn the option off to draw on one side only. It ends when you finish the sketch, delete the
line or go to another design, and is off in every sketch until you turn it on.

### Reviewing mirror, pattern, and offset results

Mirror, rectangular/circular Pattern, and Offset show the active selection step in their
shared tool window. Click an input to change it; click a selected object again or Ctrl/Cmd-click
it to remove it. Each input has its own Clear button. Source inputs show a count, and single
references identify the chosen mirror line, direction, or centre. Box selection also works
while the window is open. Sketch modify tools take geometry from the sketch being edited.

A click inside a closed profile adds the curves of its outline to the entities. A shape drawn
inside that profile is a profile of its own: click inside it to add it too. So a click between
two nested rectangles picks the outer rectangle alone. To have the click also pick the shapes
inside the profile, as earlier versions did, turn on **Preferences > Sketch > A click inside a
profile also picks the shapes inside it**.

If your preselection includes exactly one straight construction line of the active sketch,
opening Mirror uses it as **Mirror line**, keeping your selected entities. Other construction
lines in the sketch do not count unless selected. With none or multiple selected construction
lines, choose the reference manually. You can clear or replace the line. To always choose it
manually, turn off **Preferences > Sketch > Use the preselected construction line for Mirror**.

Proposed sketch geometry appears **green** before confirmation. Change the inputs or values to
update the preview, then press **OK**. **Cancel** discards the preview. A circular pattern centre
can be an existing point or a position clicked in empty sketch space.

Sketch patterns keep each instance related to the seed geometry: moving the seed updates the
copies, and a copy cannot deform independently. Circle and ellipse radii follow the seed too.
Choose a circle's centre point to keep a circular pattern centred on that circle. A centre
placed in empty space becomes a sketch point that can be dimensioned or made coincident.
Double-click the pattern badge (at the circular centre or beside the rectangular seed), or
right-click a seed or copy and choose **Edit Sketch Pattern**, to change quantity, spacing,
direction, total angle or the entities it copies. Confirmed edits preserve surviving instance
ids, except that changing the entities rebuilds every copy, so dimensions and relations on the
old copies are lost; Cancel discards the preview. Pattern settings survive save/reopen and undo/redo. Deleting a seed, copy or
pattern relation breaks that association and leaves the remaining geometry independent.
Patterns saved by older versions remain independent copies; recreate them to add associations.

Offset distances are editable driving dimensions: double-click a dimension or change its model
parameter to resize the offset without moving its source curves. The selected side, distance,
and association survive save/reopen and undo/redo. Symmetric offsets share one driving distance;
Two Sides has an independent distance for each side. Disconnected selected curves or chains are
all offset. Breaking an association retains its current geometry and removes that association's
driver. Older offsets retain their saved fixed distances.

## 3D Brush

Use **3D Brush** in the Model or Sketch toolbar, or press **W**, to sketch ideas and annotations
in 3D. When no sketch is open, SolidCraft creates the next available sketch named `Brush1`,
`Brush2`, and so on. To continue a sketch, right-click its Browser row or one of its strokes
and choose **3D Brush**. The view stays where it is.

Drag in the viewport to draw. The stroke follows the pointer on a plane facing the camera.
Hover over a body or an earlier stroke to highlight it and set the plane through that point.
The last depth stays set as the cursor moves into empty space. The grid has no effect on depth.
Before the first hover, the plane passes through the view target. Orbit to draw on a plane at
a different angle. The strokes have a model-space diameter and can pass in front of or behind
other geometry in orthographic and perspective views.

Choose white, black, red, yellow, green, or blue. Open **Custom color** to use the color wheel
or paste a hex color. Use **Sample color and width** to pick both from a stroke or pick a body's
color. The brush keeps its color and width when you leave and start 3D Brush again. The
width slider adjusts its range to the current zoom.

With **3D Brush** active, click the **Erase Stroke** icon next to the colors or press
**Shift+W**. Click or drag over strokes to erase them. One gesture is one undo step. Press
**W** or choose a color to return to drawing. Removing the last stroke deletes the sketch if
it contains nothing else. Both shortcuts can be changed in **File › Keyboard Shortcuts**.

Press **Esc** to leave 3D Brush and keep the sketch open. Press **Esc** again to finish the sketch
when **Double Esc finishes the sketch** is enabled.

Click a stroke to select it, **Shift**-click to add strokes, or drag a selection box.
A selected sketch in the Browser selects all its strokes as a group. Selected strokes turn dark
blue. Drag a selected stroke to move the whole group in the plane of the view. To rotate the group
around its center, enable Preferences › Navigation › Mouse › **Rotate 3D Brush strokes with
Option/Alt-drag**, then hold **Option** (**Alt**) while dragging a stroke.

Right-click the selection and choose **Edit Stroke** to preview a new color or width. A width
change gives every selected stroke the same diameter. Use **Scale** to resize the group
uniformly about its center, including the stroke diameters. Use Copy and Paste on one or more
selected strokes to place a copy near the cursor, with the same widths, colors, and spacing.
Use **Paste in Place** to keep their original position. Paste into an open sketch or let
SolidCraft create a new 3D Brush sketch.

Strokes and their styling are saved with the design. Undo and Redo work for stroke changes.
