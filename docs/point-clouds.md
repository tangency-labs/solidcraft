# Point clouds

A point cloud is scanned points kept in the design as a reference to model from (#5151): a
lidar or SLAM map, a photogrammetry result, a part from a handheld scanner. It is drawn as dots
in the viewport, depth-tested with the bodies, and never becomes a body; nothing in the timeline
depends on it.

## Files

| Extension | What is read |
|-----------|--------------|
| `.ply` | ASCII, binary little-endian and binary big-endian PLY: the `vertex` element's `x`, `y`, `z` (any numeric type) and its `red`, `green`, `blue` when present (bytes, 16-bit or 0…1 floats). Every other scalar vertex property (intensity, a class, a time…) is kept, by its name in the file, to colour and filter the cloud by; it is whole-numbered when its type is an integer. The `edge` element (`vertex1`, `vertex2`) and the `face` element (`vertex_indices`, a face as a fan of triangles) become segments and triangles between the points, with their own properties. Other elements are passed over. |
| `.pcd` | The Point Cloud Library's PCD, with its points stored as text (`DATA ascii`), as binary rows (`binary`) or as an LZF-compressed block (`binary_compressed`): the fields `x`, `y`, `z` (any numeric type) and the packed `rgb` or `rgba` field when present (its alpha is passed over). Every other field with one value a point (intensity, a label, a normal's parts…) is kept, by its name in the file, to colour and filter the cloud by; it is whole-numbered when its `TYPE` is `I` or `U`. A field with several values a point (a descriptor) and the padding fields named `_` are passed over. A grid of points (`WIDTH` by `HEIGHT`) is read as its points in order, and the points it marks as missing (`nan`) are left out with a warning. `VIEWPOINT`, where the scanner stood, is not applied: the points keep the file's coordinates. |
| `.e57` | The open file for 3D scans (ASTM E2807), as laser scanners and their software write it. Every scan in the file is read into one cloud, each moved by the position and rotation the file gives it (its `pose`). A point's position is `cartesianX`, `cartesianY`, `cartesianZ`, or `sphericalRange`, `sphericalAzimuth`, `sphericalElevation` turned into them; the values may be floats or scaled whole numbers. `colorRed`, `colorGreen`, `colorBlue` are the colours, over the range the scan's `colorLimits` gives, and `intensity` is kept to colour and filter the cloud by. The points the file marks as having no position (`cartesianInvalidState` or `sphericalInvalidState`) are left out with a warning. The pictures an E57 file can hold, and fields other than these, are passed over. Every page's checksum is checked, and a damaged file is refused. |
| `.xyz`, `.pts`, `.asc` | Text, a point per line: `x y z`, optionally followed by `r g b` (six numbers) or by an intensity and `r g b` (seven or more, as PTS files write it). Spaces, tabs, commas or semicolons separate the numbers; `#` and `//` start comments; a PTS file's first line (its count) is skipped. An `.asc` file that is an ESRI grid of heights (it starts with `ncols`) is refused: it holds rows of heights, not points. |

A PLY file with faces can also be inserted as a mesh body with **Insert Mesh**
(`file.insert_mesh`), which makes it solid geometry rather than a reference.

Point cloud files say nothing about their length unit, except E57 files, which are always in
metres. `units` (`mm`, `cm`, `m`, `in`, `ft`) says what it is; the default is millimetres, as for
every other import, and metres for an E57 file. Lidar and SLAM maps are usually in metres. The unit can be changed afterwards (Browser › Point Clouds › Edit Point Cloud,
or `pointcloud.edit` with `units`): the points are scaled from the unit they came in as.

Many scanners, phone scanning apps and photogrammetry tools write their files with Y up, so such
a scan comes in lying on its back in SolidCraft, which is Z up. `up: y` on insert, or **Up axis**
› Y in the Edit Point Cloud card (`pointcloud.edit` with `up`), turns the points a quarter turn
about X so the file's Y is the design's Z. The turn is in the cloud's own frame: its placement is
kept, and `up: z` puts the points back as the file has them. A cloud centred on insert is centred
after the turn.

## Reloading

A cloud remembers where its file was (`source`, the absolute path it was inserted from), so a
file that changed can be read again: **Reload from file** in the Edit Point Cloud card, or
`pointcloud.reload`. The points, colours, segments, triangles and properties are replaced; the
name, placement, units, up axis, point size and colouring are kept, and so are the filters on properties
the file still has. A filter on a set of named values goes when the file no longer names them.
Colouring by a property the file no longer has goes back to the file's colours. The file is read
under the limit the cloud was inserted with (`max_points`), so the same file reads as the very
same points and a file that grew comes in whole unless it exceeds that limit, when it is thinned
as an insert would thin it. The file is read beside the window, with
progress and Cancel. A cloud opened from a design saved before it remembered its file cannot be
reloaded. A file on another computer (`\\host\share`) is treated as a linked design's is:
**Reload from file** asks before it connects to that server, and `pointcloud.reload` is refused
until the server is allowed in Preferences.

## Colours

**Color By** in the Edit Point Cloud card (or `color_by`) says how the points are coloured:

- `file` (the default): the file's colour of each point, grey when it has none.
- `single`: one colour (`color`) for every point.
- `height`: a ramp by design Z, blue low through cyan, green and yellow to red high. It runs
  between two heights (`color_range`, mm). By default they are worked out from the points: all
  but the lowest and highest 2 %, so a few stray points don't flatten the ramp.
- any property's name (`x`, `y`, `z` or one of the file's): the same ramp over the property's
  values or, for a whole-numbered property, a palette of ten colours (its value modulo ten;
  negative values grey). By default the ramp runs exactly over the values the property takes on
  the points every filter keeps, so filtering re-spreads the colours over what is left.

A ramp's range is a [range track](#range-tracks) in the card; touching it sets the range and
turns **Automatic Range** off, and ticking the box (or a double click beside the range) gives
it back. `color_range: null` does the same from a command.

A whole-numbered property may name its values with a PLY comment, `property: 0 name, 1 other
name, -1 none` (for example `comment role: 0 outer wall, 1 inner wall`). Coloured by it, the
card shows a legend, a swatch and a name per value; clicking a name shows or hides that value.

## Edges and faces

A cloud read from a PLY file with edges or faces draws them between its points: triangles
filled, segments as lines or, when they have `width` and `height` properties, as beads of that
stadium cross-section (a tube when the two are equal), meeting mitred where one runs into the
next. Points no segment or triangle ends on stay dots, of the cloud's point size. A point that
can't be read (not a finite number, or out of range) is left out with a warning, and so are the
segments and triangles that end on it.

A property on the points varies along the segments and across the triangles that meet there;
one on the segments or triangles is constant on each. Colours follow the same rule, and a range
filter cuts an element exactly where its value crosses an end of the range, so a filter on a
time property replays a path as it was drawn. A range track weighs each element by its measure,
each kind over its own total: a dot counts 1, a segment its length, a triangle its area.

## Filters

A filter keeps the points whose property lies in a range (both ends included) or, for a
property with named values, is one of a set of values. Only what every filter keeps is shown; a
cloud has at most 8 filters, and the view applies the first 4. **Filter by** in the card adds
one over a property's whole span (or with all its named values); × removes it. Filters change
what is drawn, never the points the design holds.

## Range tracks

Each range filter, and a ramp's range, is edited on a track, as a range is in an audio editor.
The track draws how much of the cloud lies at each value: a histogram of the property over what
the *other* filters keep, stacked by colour, so it is also the colour legend. A thin strip above
it shows the property's whole span, with the part the track shows framed.

- Drag an end or the band between them to move them; drag elsewhere to draw a new range.
  Shift-click brings the nearer end to the pointer.
- Double-click the band to fit the track to it; double-click beside it for the whole span.
  The wheel or a pinch zooms around the pointer, a sideways scroll pans, and dragging in the
  strip moves the framed part.
- An end snaps to a value where the colour changes when no other change is near at this zoom;
  a whole-numbered property's ends snap to whole numbers. ⌥ moves ten times slower, without
  snapping.
- Once the track is touched, ← and → bring the part touched last to the previous or next colour
  change (one pixel with ⌥, or where there is none).
- **Start**, **End** and **Length** are fields too; Length keeps the start. A value typed with a
  sign is relative: `+30` moves it by 30.
- **▶ Play** (or Space) moves the part touched last across the track in 20 seconds: an upper
  end grows the range, the band slides it, a lower end wipes it. The track follows it, and an
  automatic colour range follows it too. Touching the range stops it.

## Size

A cloud keeps at most `max_points` points (5,000,000 unless asked, at most 20,000,000); a larger
file is thinned evenly, one point in *n*, and the result says how many were kept. Thinning would
cut a file's edges and faces, so a thinned file leaves them out, with a warning; raise `max_points`
to keep them. A cloud holds at most 20,000,000 segments and as many triangles. Files up to
1 GiB are read; a larger one is read when the limit for STEP and import files is raised
(Preferences › General › Largest file to open, or `--max-file-size`), and a file over the limit is
refused before it is read, saying how to raise it. The points are stored single precision relative
to the cloud's first point (kept double precision), so a scan far from the origin keeps its
detail; they travel inside the design file as a binary part (12 bytes a point, 3 more with
colours).

## Deviation from a body

`pointcloud.deviation` measures how far a scan lies from a CAD body. Give either a point cloud
(`cloud`, by id or name) or a mesh body (`mesh`, by its placed body name). Both inputs keep their
current placements. Measuring leaves the design and its undo history unchanged.

For example, to check a partial STL or OBJ scan called Scan against a part called Housing, use

```json
{"command": "pointcloud.deviation", "params": {"mesh": "Scan", "body": "Housing", "tolerance": 0.1, "per_point": true}}
```

The command samples the mesh body's stored vertices in index order. A vertex shared by several
triangles counts once. Indices in `worst` and `failures` refer to the placed mesh, whose vertex
order can differ from the file's. The result gives `mesh` and `mesh_vertices` in place of
`cloud` and `cloud_points`. The cloud's `point_precision_mm` field is absent for a mesh.

- **Exact geometry.** Each distance is the kernel's closest-point solve on the body's faces as they
  are trimmed, with their edges and vertices. A point past a face's edge is measured to that edge,
  not to the face's unbounded surface. The display mesh plays no part, so a finer or coarser view
  gives the same result. The reference `body` must have exact faces.
- **Sign.** For a body that encloses a volume, measured on all its faces, each distance has a sign:
  positive outside the material, negative inside it, zero on the boundary within the body's own
  tolerance. The kernel's exact point classification decides the side. A face set (`faces`) or an
  open body has no inside, so its distances are unsigned and `signed: true` is refused.
- **Sampling.** At most `max_samples` points are measured (100,000 unless asked). A larger scan is
  sampled at every *n*-th point, from the first point, with *n* the smallest whole number that keeps
  the count within the limit. The result gives `sample_step`, `sampled`, `measured`
  and `failed`, and `sampled` = `measured` + `failed`. A point the kernel cannot measure is listed in
  `failures` and left out of the statistics; it never counts as 0.
- **Statistics.** `mean_abs_mm`, `rms_mm`, `max_abs_mm`, `mean_signed_mm` (signed only) and
  `within_tolerance` count each measured point once; they are not weighted by area.
  `within_tolerance_fraction` is `within_tolerance` / `measured`. With no measured point, each is
  `null`, not 0. `worst` lists the farthest points with their closest point on the body, and
  `per_point: true` adds every distance in sampling order.
- **Filters and visibility** are ignored by default. For a cloud, set `shown_only: true`
  to apply visibility and up to four point filters before sampling. This uses the placed
  points, regardless of camera position or occlusion. A hidden cloud, or one in a hidden Point
  Clouds folder, gives no measurements. The filters are read as the 3D view reads them: limits
  as 32-bit floats, ends included, and of a property's named values only those less than 32
  above the smallest.
  The command refuses mesh inputs, filters on other elements and more than four filters
  with this option. `left_out` counts excluded points before sampling. `left_out_by` lists
  the active filter properties or `visibility`. With `per_point: true`, `sample_indices`
  maps the distances back to the original cloud.

What the numbers do and do not say:

- **Numerical accuracy.** The kernel solves each distance on the exact geometry;
  `body_tolerance_mm` is the body's own tolerance. The cloud stores its coordinates as 32-bit floats,
  and `point_precision_mm` says how far a stored point may lie from the value in its file.
- **Sampling error.** `max_abs_mm` is the largest distance among the measured points, not a
  certified maximum. A point missing from the scan or skipped by sampling may lie farther.
- **Coverage.** The distances go from the points to the body only. A part of the body with no
  points near it does not show up, so a missing feature or a gap in the scan can go unseen.
- **Scanner uncertainty.** The scanner's own noise and errors are in the points, and the command
  cannot tell them apart from a real difference in shape. The result is a sampled geometric
  comparison, not a check of conformity to a specification.

## Tracing a scan in a sketch

A sketch can be drawn over a scan with the ordinary sketch tools (#14352). Turn on **Snap to
point clouds** in the Sketch Palette, under Snap, while a sketch is open in a design with a point cloud (or `ui.prefs`
`sketch_snap_to_point_clouds`). It is off by default and kept for the next sketch.

While a sketch tool places a point, a shown sample of a cloud near the cursor takes the snap
(**Scan**). The point goes where the sample projects straight onto the sketch plane, along the
plane's normal. It does not go where the cursor's ray meets the plane, which depends on the
view. The view shows the sample itself as a ring and a dashed line from it to the point. A label
says how far the sample lies off the sketch plane: the point is a projection, not a measurement
on the plane.

- **What can snap.** Only samples the view shows: a hidden cloud, a sample a filter hides and a
  sample a section cuts away take no snap. A sample behind a body is hidden by it. A sample takes
  the snap within a few pixels of the cursor, as a point cloud is picked. Of several samples in one
  cloud, those on the front surface count, a back wall behind them does not; of those, the nearest
  to the cursor wins, then the nearest to the eye, then the lower point index. Between two clouds,
  the sample nearer the cursor on screen wins, as when the cursor hovers a cloud. The same view and
  cursor give the same sample every time.
- **What comes first.** The sketch's own points, the model's vertices and the sketch's curve
  crossings and line midpoints win over a sample, so a traced outline still closes on its own
  points. A line end on a sample stays there: the Line tool's horizontal and vertical snap does not
  move it off the sample. A typed length or angle still wins.
- **Only while drawing.** Placing a dimension's text and pasting at the cursor take no sample.
- **No link to the cloud.** The point keeps plain sketch coordinates, as a point typed in would.
  Nothing records which sample it came from. Moving the cloud, changing its units or up axis,
  reloading it or deleting it leaves the sketch as it is. Undo, redo, saving and opening keep the
  point where it was placed. To follow a moved scan, trace it again.

Scripts and agents get the projection without the UI: `view.pick` with `sketch` (a sketch id)
gives each point-cloud hit `sketch_point`, where it projects onto that sketch in sketch
coordinates (mm), and `off_plane`, its signed distance from the plane along the normal (mm),
computed as the snap computes them for its sample. The sample can differ: between two clouds
`view.pick` ranks hits by depth, nearest the eye first, while the snap takes the sample nearer the
cursor on screen.

## Align Scan

In **Align Scan**, pick points for the primary plane, direction and **Origin**. Once the live
preview moves the point cloud, click the points where the preview shows them to add or remove
origin picks. Align Scan uses their positions in the original cloud to calculate the alignment.
Scripted `view.pick` calls use the stored point cloud placement, even while the preview is open.

### By pairs of points

**Align By** › **Pairs of points** places a scan on something that stays: a solid, another scan or
a mesh. Pick a place on the scan, then the same place on the reference, and go on until there are
at least three pairs that are not on one line. **Add Pair** adds more. The scan is shown where it
is while a pair is being picked, and in its new place once every pair has both points. Nothing
moves until OK. A part that moves along with the scan, like the same part in another copy of its
assembly, is no reference.

A point of a solid is its exact corner, edge middle or hole centre. A point of a mesh is named
*mesh corner* or *surface point*, and a point of a cloud is one of its samples: these are as exact
as the scan is there.

The scan is turned and shifted as one rigid piece, so that the sum of the squared distances over
all pairs is as small as it can be. It is never resized or mirrored. Every pair counts the same,
and none is ever left out without being removed.

- **Distance** is how far apart the two points of a pair stay.
- **Without this pair** is the root mean square (RMS) distance of the other pairs when they are
  aligned without it. It needs a fourth pair. A wrong pair pulls the others along, so its own
  distance often doesn't stand out, but without it the others suddenly fit. The window names such a
  pair to check; **Pick Again** picks both its points again.
- **Tolerance** (0.1 mm unless set) only decides when the window warns.

Small distances show that the pairs agree with each other. They don't prove that the pairs are the
right places: three pairs can't show which of them is off, and a scan of a shape that looks the same
from two sides can fit on the wrong one. If something a point was picked on moves or changes while the window is
open, the window asks for that pair again.

The command takes the same pairs, in mm:

```json
{"command": "scan.align", "params": {"cloud": "scan", "preview": true, "pairs": [
  {"scan": [100, 50, 20], "fixed": [0, 0, 0]},
  {"scan": [134.641, 70, 20], "fixed": [40, 0, 0]},
  {"scan": [123.641, 90.785, 20], "fixed": [40, 24, 0]},
  {"scan": [100, 50, 30], "fixed": [0, 0, 10]}]}}
```

It answers with `rms_mm`, `max_mm`, each pair's `distance_mm` and `rms_without_mm`, the numbers of
the pairs to `check` (here 3, which is 1 mm off), and the move.

### By the closest fit

**Align By** › **Closest fit** moves a scan that is already near its place closer to a mesh or
another point cloud. Bring it near first, with Move, a plane, or pairs of points. Then pick what to
**Fit to** and press **Fit**; clicks go through the scan to what lies under it. The window goes on
working meanwhile; **Stop**, closing the window or changing anything calls the search off. The scan
is shown in its new place, and nothing moves until OK.

Each step takes samples of the scan, pairs each one with the nearest place on the reference, and
turns and shifts the scan so that the squared distances of the pairs are least. This repeats until
the scan hardly moves. It is never resized or mirrored.

**Options** hold two settings that seldom need a change:

- **Largest distance** is how far away a pair may be (5% of the scan's size unless set). It should
  be larger than the scan is off now, and smaller than the distance to things that don't belong.
- **Farthest left out** is the share of the samples that each step ignores because they are
  farthest away (10% unless set): noise, dents, or areas that only one of the two shows.

**Use only near** and **Leave out near** keep to places on the scan, or keep a fixture or the
table out. **Radius** says how far round each place counts; the view shows it.

The window says how well the scan fits before and after, over the same samples. A sample with no
reference near it counts as the largest distance, so losing samples never looks like a better fit.
It also says why the search ended:

- **Settled:** another step would hardly move the scan.
- **Still moving:** it reached the most steps allowed. Choose OK and fit again from there.
- **Too few samples near the reference** (less than 10%), or **the scan can slide or turn** along
  it, like one flat side on another: nothing is moved.

Limits to know:

- This is the best fit *near where the scan was*. It doesn't look for a better one elsewhere, so a
  scan that starts far off, or half a turn round, settles in a wrong place with a small distance.
- The best fit over the whole scan can move a plane or point you aligned before.
- Against a mesh, places between its corners count. Against a cloud only its points do, so the
  place found is about as good as part of the distance between them.
- A solid can't be the reference here, because its display mesh would only be close to its exact
  faces. Align to a solid by a plane or by pairs of points.

The command does the same without a window, in mm:

```json
{"command": "scan.align", "params": {"cloud": "scan", "preview": true, "refine": {
  "mesh": "Housing", "max_distance": 3, "leave_out": 0.15,
  "not_near": [[62, 20, 7]], "radius": 15, "samples": 20000, "max_steps": 200}}}
```

It answers with `refine`: `stopped` (`settled`, `step_limit`, `little_overlap` or `undetermined`),
`steps`, `samples`, how many were `used`, and `matched`, `rms_mm` and `median_mm` `before` and
`after`. Without `preview` it moves the scan in one step, and refuses with the reason when no place
was found. The same input always gives the same answer. The scan is sampled at every n-th point, or
evenly over a mesh, 5,000 samples unless set; its own points are never changed.

## Commands

- `pointcloud.insert` — `path`; `name?`, `units?`, `up?` (`z` or `y`), `max_points?`, `center?` (move the middle of
  its base to the origin), `point_size?` (pixels), `color_by?` (`file`, `single`, `height` or a
  property's name), `color?` (`[r, g, b]` 0…1; alone it means `single`, `null` means `file`),
  `color_range?` (`[low, high]`, or `null` for the automatic range; `height_range` is the same),
  `filters?` (`[{"property": …, "range": [low, high]}` or `{"property": …, "values": [whole
  numbers]}]`, or `null` for none).
- `pointcloud.edit` — `cloud` (id or name); `name?`, `visible?`, `point_size?`, `color_by?`,
  `color?`, `color_range?`, `filters?`, `units?`, `up?`, `matrix?` (a rigid placement, as
  `occurrence.move` takes it).
- `pointcloud.reload` — `cloud`; reads its file again (see [Reloading](#reloading)).
- `pointcloud.delete`.
- `pointcloud.deviation` — `cloud` or `mesh`, `body`; `faces?`, `tolerance?` (mm, default 0.1),
  `max_samples?`, `shown_only?`, `signed?`, `worst?`, `per_point?` (see [Deviation from a body](#deviation-from-a-body)).
- `pointcloud.list` — each cloud with its `source`, its segment and triangle counts, its properties (name, whole-numbered or not, span, named
  values), its filters and its ramp's range as drawn (`color_range`).
- `view.pick` — with `clouds: true` (or `cloud_radius`, or `point_px` in the app) picks cloud
  points; `sketch?` adds each hit's `sketch_point` and `off_plane` on that sketch (see
  [Tracing a scan in a sketch](#tracing-a-scan-in-a-sketch)).
- `doc.open` opens a point cloud file as a new design holding it; dropping one on the window
  adds it to the open design.

## Example

```json
{"command": "pointcloud.insert", "params": {"path": "glim-points.ply", "units": "m", "color_by": "height"}}
{"command": "pointcloud.edit", "params": {"cloud": "glim-points", "color_by": "intensity", "filters": [{"property": "z", "range": [0, 2500]}]}}
```
