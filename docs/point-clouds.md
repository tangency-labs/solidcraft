# Point clouds

A point cloud is scanned points kept in the design as a reference to model from (#5151): a
lidar or SLAM map, a photogrammetry result, a part from a handheld scanner. It is drawn as dots
in the viewport, depth-tested with the bodies. A scan mesh keeps its own copy of the measured
surface. The cloud remains available as a reference.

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

A cloud remembers where its file was (`source`), so a file that changed can be read again. The
open design has the whole path; a saved one names the file from the design's own folder, as a
link does, or keeps the whole path for a file on another drive or server. To read it again, use
**Reload from file** in the Edit Point Cloud card, or
`pointcloud.reload`. The points, colours, segments, triangles and properties are replaced; the
name, placement, units, up axis, point size and colouring are kept, and so are the filters on properties
the file still has. A filter on a set of named values goes when the file no longer names them.
Colouring by a property the file no longer has goes back to the file's colours. The file is read
under the limit the cloud was inserted with (`max_points`) and the spacing, if any, so the same file reads as the very
same points and a file that grew is thinned only as an insert would thin it. The file is read beside the window, with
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

While a cloud is shown, each of its points takes 20 bytes of graphics memory (100 MB at the
default limit, 400 MB at the largest), or 36 bytes when the cloud has filters, and each segment or
triangle 100 bytes. A cloud with more to draw than the default limit still goes in, with a warning
that says about how much it takes.

### Thinning to a spacing

Keeping one point in *n* leaves dense places dense and makes sparse ones sparser. `spacing` on
`pointcloud.insert` or `doc.open` thins by distance instead: `spacing: 0.5` goes through the file
in its order and leaves a point out when it is nearer than 0.5 mm to one already kept.

- No two kept points are nearer than the spacing, as the cloud stores them, and every point left out has a kept one within
  it. Points exactly the spacing apart, as on an even grid, all stay: a difference of up to 0.1 % is
  taken as rounding.
- Every kept point is one of the file's, with its own colour and properties.
- The same file and spacing always keep the same points, on every system. The points' order counts:
  the same points in another order are thinned as evenly, but others of them are kept.
- When more than `max_points` are left the file is refused, asking for a larger spacing.
- The cloud remembers its spacing, so a reload thins the file the same way. The spacing is in
  millimetres; changing the cloud's units scales it with the points, though a reload may then keep
  other points far from the first one, where positions round differently.
- A file's edges and faces are left out when points are, with a warning.

The window has no control for it yet.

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

## An open mesh from height samples

For a surface with one height per location, preview the measured patches in a CLI script or
through MCP. For example, project along the design's Z axis onto XY.

```json
{"command":"scan.mesh","params":{"cloud":"Tiles","direction":[0,0,1],"max_edge":1.5,"preview":true}}
```

The command uses the placed points, including hidden ones. To choose a region, pass
`rows` with distinct zero-based indices into the stored cloud, after any thinning at insert.
Select between 3 and 2,000,000 samples. The command reports both rows if their heights
disagree at the same projected location. Use a smaller region or change the direction.

`max_edge` limits each triangle edge in 3D, in millimetres. On a square grid with 1 mm spacing
a diagonal measures about 1.414 mm. A limit of 1.5 mm keeps these triangles, while 1.4 mm
leaves the grid empty. Short edges alone cannot prove that the space between samples was
measured. Inspect the patch areas, boundaries and unused points before applying.
`spacing_mm` describes the shortest incident edges on the retained mesh, or is null for an
empty preview. Counts are complete. Lists show up to 100 patches and 4096 rows per category.
`truncated` flags shorter lists. A boundary always ends with an edge back to its first row.

To add the mesh at the root of the design, run the same request with `preview` set to false
(the default). Optionally set `body_name` and pass the preview's `source.digest` as
`expected_digest` to refuse a changed scan. Undo removes the mesh in one step. The mesh
can be sectioned or exported and keeps its open edges. Reopening requires no scan file.

Call `scan.mesh_source` with the returned `feature` to check the saved settings and the
source row of each vertex. Use `offset` to page through the vertex and unused row lists,
4096 entries at a time. Moving the cloud or reloading changed measurements sets `stale`
without moving or replacing the mesh. Deleting the cloud also sets `missing`. To use new
measurements, preview and create another mesh.

Pasting a scan mesh in the same design keeps its link to the cloud. When Break Link
brings in a mesh's history from another design, the measurements stay there. The saved
rows and settings remain available. The report gives `source.cloud` as 0 and sets both
`missing` and `stale`, even if a local cloud has the same number as the original.

## A plane through scan points

`construct.plane.best_fit` makes the construction plane nearest three or more picked points (least
squares), to sketch on a scanned face. It is a command only for now, without a button.

```json
{"command": "construct.plane.best_fit", "params": {"name": "Top", "points": [
  {"cloud": "Scan", "point": [0, 0, 5]}, {"cloud": "Scan", "point": [40, 0, 5]},
  {"cloud": "Scan", "point": [40, 30, 5]}, {"cloud": "Scan", "point": [0, 30, 5]}]}}
```

- Each scan point is the shown point of the cloud nearest the place given. Up to 1000 points.
- Fixed points can go with them. A plane on vertices, construction points or sketch points takes no
  scan points: it follows the model, and one on a scan follows the scan.
- The reply says how well the plane fits: `points`, how many; `rms`, the root mean square of their
  distances from it; and `largest`, the largest of them (mm).
- Three points give the plane `construct.plane.three_points` makes: it starts at the first, its X
  runs towards the second, it faces by the order of the picks, and nothing is off it. From four
  points on, its origin is the middle of the points. Its X and the side it faces still come from
  the order of the picks, so they turn with the cloud. `reverse` turns either round.
- A scan point is known by its place in the cloud's file. The plane follows the cloud when it is
  moved, aligned or given another unit or up axis, and a reload finds the points again whatever
  their order and whichever others came or went.
- When the cloud no longer has one of the points (another scan, a point thinned out, the cloud
  deleted), the plane stays where it was, with a warning to pick its points again.
- A plane copied with its component, into another design or pasted somewhere else keeps its points
  where they are; the copy does not follow the cloud.

## Commands

- `pointcloud.insert` — `path`; `name?`, `units?`, `up?` (`z` or `y`), `max_points?`, `spacing?` (mm; see
  [Thinning to a spacing](#thinning-to-a-spacing)), `center?` (move the middle of its base to the origin), `point_size?` (pixels), `color_by?` (`file`, `single`, `height` or a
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
