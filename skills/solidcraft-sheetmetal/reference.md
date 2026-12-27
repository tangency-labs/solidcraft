# SolidCraft sheet metal reference for agents

Command shapes for sheet metal, the segment contract, the bend arithmetic the engine uses, the
rule values a shop supplies, the inference recipes for FR-17 to FR-20, the traps and one worked
example. The example runs in CI (`sheetmetal_skill_example_builds_as_documented` in
`crates/mcp/src/tests.rs`), so the numbers here stay honest.

Lengths are mm, angles are degrees in expressions (`"90 deg"`). Any numeric field that takes an
expression can name the design's parameters; `segments[].from` and `segments[].to` are plain
numbers (fractions 0…1), so an expression there is refused.

## Commands

### `sheet.manage_rules`
```json
{"command":"sheet.manage_rules","params":{"name":"AL2","thickness":"2 mm","k_factor":0.5,
 "bend_radius":"1 mm","relief_width":"2 mm","relief_depth":"1 mm","gap":"0.5 mm","active":true}}
```
Keys: `name` (new or existing), `thickness`, `k_factor`, `bend_radius`, `relief_width`,
`relief_depth`, `corner_relief`, `hem_gap`, `gap` (expressions; `Thickness` inside a rule means
that rule's thickness), `corner_relief_shape` (`notch`|`round`|`rectangular`|`tear`),
`angle_display` (`bend`|`included`), `active`, `delete`.

- `k_factor` is validated to 0…1, `bend_radius` to at least 0.
- The default rule is Steel (mm), 2.5 mm thick, K 0.44, bend radius = thickness, relief width =
  thickness, relief depth = thickness × 0.5.
- A flange refuses `thickness`, `k_factor` and `bend_radius`: they belong to the rule. An edge
  flange is the exception for the K-factor: its own `k_factor` or `bend_allowance` (below).
- `sheet.rules` lists the rules and the active one.

### `sheet.flange`
Base: `sketch`, `profiles?`, `rule?`, `flip?`, `name?`, `body_name?`.
Without `profiles`, nested loops alternate material and holes, as for Extrude: a loop inside
an outline is a hole, and a loop inside that hole is material again. Explicit `profiles: "all"`
includes every profile and fills those holes; explicit profile picks select only those regions.
Contour: `sketch`, `curves` (an open chain of lines and tangent arcs), `distance`, `rule?`, `flip?`, `reverse?`.
Edge: `edges`, `height`, `angle?` (default 90°), `radius?` (default: the rule's), `height_from?`
(`outer`|`inner`|`tangent`), `position?` (`inside`|`outside`|`middle`|`material_outside`|
`tangent`), `offset?` (a length: the bend moves that far out past its position, in where negative),
`start_setback?`, `end_setback?` (lengths: the flange and its bend stop that far short of each end
of the edge), `start_extension?`, `end_extension?` (lengths: the flange's flat runs that far past
its bend's ends), `flip?`, `body?`, `corner_relief_shape?`, `corner_relief?`, `then?`, `name?`,
`body_name?`.

An `edges` entry is `[x,y,z]` on a top or bottom edge, `{x,y,z}`, or
`{point:[x,y,z], angle?, height?, segments?}` for an edge with its own values. `then` lists up to
16 further bends `{angle?, height, flip?}`, each on the far edge of the one before.
When you supply `name`, the first bend takes that name and the command returns its feature ID and
name. When you omit `name`, the command returns the last bend's feature ID and name.

```json
{"command":"sheet.flange","params":{"type":"edge","edges":[{"point":[100,0,2],"segments":[
 {"from":0,"to":0.5,"angle":"90 deg","height":"20 mm"},
 {"from":0.5,"to":0.75,"angle":"90 deg","height":"15 mm"},
 {"from":0.75,"to":1,"angle":"45 deg","height":"15 mm","flip":false}]}],
 "height":"20 mm","angle":"90 deg","position":"inside"}}
```

### `sheet.path_flange`, `sheet.hem`, `sheet.fold`
- `sheet.path_flange`: `edge` or `sketch`+`curves` (a chain of lines across the edge, each line one
  flange and each corner one bend), `radius?`, `body?`.
- `sheet.hem`: `edges` (1…1000 points), `length` (to the outer face), `gap?`, `flip?`, `body?`.
- `sheet.fold`: `line` (sketch + curve) or `points` (`[[x,y,z],[x,y,z]]`), `angle?`, `radius?`,
  `position?` (`centerline`|`start`|`end`|`mould`), `fixed?`, `flip?`, `body?`.

### `sheet.unfold`, `sheet.refold`, `sheet.convert`, `sheet.perforate`
- `sheet.unfold {"body":"..."}` unfolds every bend; `sheet.refold` folds it back.
- `sheet.convert`: `body`, `face` (a point on the large flat face or its name), `rule?`, `bends?`.
  Walls round an opening that meet at its corners (a collar modelled as a solid) convert, and so
  does `sheet.recognize`, with each corner cut on its diagonal: the walls' ends give up a triangle
  each, and a note says how much. Two walls standing apart by the sheet's thickness at a corner
  that is square (each its own box, as long as its edge) are cut the same way; one ending further
  short is refused.
- `sheet.perforate`: `diameter`, `pitch`, `margin?`, `pattern?` (`staggered`|`square`), `body?`,
  `sketch?`+`profiles?`, `cut?`; holes go in the flat pattern, the DXF and the volume, and with
  `cut: "model"` (margin at least 0.01) into the B-rep too, each hole on a flat panel clear of every
  bend (a bend made later keeps the holes it runs through out of the B-rep).

### `sheet.hardware`
- `sheet.hardware {"kind":"nut","thread":"M3","position":[x,y,z]}` (or `sketch`+`points?`, `single?`): the
  mounting hole of a self-clinching nut, flush nut (`flush_nut`), stud or standoff, cut through the sheet
  and recorded on the hole (`hardware`: kind, thread, `length`, `part` such as `nut.m3`). `length` is
  required for a stud or standoff and refused for a nut; `diameter?` is the table's size to 0.08 mm over.
- The hole is a plain through hole: folded, in the flat pattern and in the DXF. It has no thread of its
  own. Sizes: `docs/hardware-catalogue.md` (nuts M2-M8, flush nuts M2.5-M6, studs M3-M8, standoffs M3-M5).
- A sheet thinner than the hardware needs is refused. A centre nearer an edge, a cut-out or a bend than
  the table's minimum is a `warning` in the reply (the hole is still cut); a bend is measured to where the
  bend starts. A later change of gauge warns instead of failing the timeline.
- `show_part: true` makes a separate purchased part at each surviving mounting hole. It is off when
  absent. A hole inside a bend gets none, and neither does a length the part isn't made in, or one that
  doesn't reach past the sheet: the hole is still cut, and the feature's `warning` says why. The part stands on the picked face; `other_side: true` puts it on the other side. A nut's head,
  a stud's pin and a standoff's barrel stand out of that face; a flush nut's open end is at it.
  `flip` still reverses the sketch hole's drilling direction independently.
  Standoffs are blind. The stud's pressed-in head and the standoff's pressed-in hex head occupy the
  sheet's own material and are omitted. The parts list still counts from the holes once, and sheet
  STEP exports omit these bodies and report how many were omitted. Flat patterns and DXF omit them too.
- Redefine with `timeline.redefine {"command":"sheet.hardware"}`, never `solid.hole`.
- `sheet.flat_pattern` lists each hardware hole under `hardware`: `kind`, `thread`, `length` (null for a
  nut), `part`, `position` (the hole's centre in the flat) and `hole_diameter`. The key is left out when
  the sheet has none, and a hole a later cut took away is not listed.
- `sheet.export_dxf` is the sheet and its mounting holes only: the hardware is not in the file. With
  `hardware_notes: true` it also puts a note beside each hardware hole, `M3 nut` or `M4 stud 10 mm`, on
  layer `HARDWARE` (as high as `note_height`), with `layers: roles`; `layers: single` leaves the notes out.
- In the app: the Press-in Hardware button of the Sheet Metal tab opens a window with the kind, the thread
  (only the sizes the table has for the kind), a stud's or standoff's length and the place picked on a
  face or at sketch points. **Show the part** adds the purchased bodies; **Opposite side** appears
  when it is ticked. It shows the table's numbers, the preview's refusal and its warnings. Edit
  Feature on the hole opens the same window.

### `sheet.flat_pattern`, `sheet.export_dxf`, `sheet.export_bend_table`
- `sheet.flat_pattern {"body":"..."}` answers `flat_size_mm` (`[x,y,thickness]`), `outline`,
  `cutouts`, `cutout_shapes`, `pockets`, `bends` (`bend`, `angle_deg`, `included_angle_deg`,
  `radius`, `direction`, `allowance`, `length`, `start`, `end` in flat coordinates),
  `bend_zones`, `perforations`, `hardware`, `bores` (holes drilled along a panel into its rim) and the unfolded
  body.
- `sheet.export_dxf`: `body?`, `path?`, `curves?` (`exact`|`arcs`), `text?` (`cut`|`etch`),
  `bend_notes?`, `hardware_notes?`, `note_height?`, `bend_lines?`, `markings?`, `layers?` (`roles`|`single`), `per_body?`.
  Layers: `OUTLINE`, `CUT`, `TEXT`/`ETCH`, `BEND_UP`/`BEND_DOWN`, `BEND_NOTES`,
  `POCKET_<BOTTOM|TOP|INTERNAL>_Z<from>_TO_<to>_MM`, `PERFORATION`, `HARDWARE` (only with `hardware_notes`).
- `sheet.export_bend_table`: `body?`, `format?` (`csv`|`json`), `path?`. Each row gives the bend's
  angle, direction, radius, allowance, length and its flat centre line, so an agent can check
  where a bend landed.

### On a drawing
A note (`drawing.note.add`) or a title block cell on a sheet that documents a sheet metal part
reads its sheet metal fields live, so a drawing never carries a typed-in thickness. A field is a
part of the note's content: `content:[{"field":{"source":"component","key":"thickness"}}]`, and
likewise `sheet_rule` (the rule's name), `k_factor`, `bend_radius` (the radius all its bends
share), `flat_length` and `flat_width` (the flat's longer and shorter side). Lengths are in the
drawing's units with two decimals (`2.00 mm`). A field reads empty when the part has no sheet
metal body, its sheet bodies disagree, its bends have different radii, or its flat no longer
describes the body. In a note, `drawing.note.inspect` shows that field with `state:"empty"` in the
note's `fields`; `drawing.check` reports `empty_field` for title block cells only.

### Inspection
- `inspect.measure`: `bodies?`, `names_only?`, or `items` (faces and edges) for lengths, areas,
  volumes, diameters, distances, centre distances and angles between two faces or edges.
- `inspect.interference {"bodies":[...]}`: pairs that overlap, with volume, area and bbox.
- `inspect.clearance {"bodies":[...],"against":[...],"clearance":...}`: gaps and overlaps on exact
  faces.
- `inspect.parameter_sweep {"parameter":"H","from":15,"to":30,"steps":10}`: rebuilds in a copy of
  the design and reports what fails or warns at each value; the design is not changed.

## The segment contract

`segments` splits one picked edge's bend into stretches. Each is
`{from, to, angle?, height?, flip?, relief?}`; no other key. `from` and `to` are unit-less fractions of the
stretch the sheet still has there after cut-outs, `0` one end and `1` the other. A value left out
falls back to the edge's own value, then the feature's.

- **Partition only:** the first `from` is 0, the last `to` is 1, each `from` equals the `to` of the
  one before, and each `from` < `to`. The segments tile the edge; leaving material out is a
  set-back (FR-14), not a segment.
- **Junction tolerance:** "equals" means within `SEGMENT_JOIN_EPS` = 1e-9 (`crates/doc/src/sheet.rs`),
  the same number the build merges matching stretches across and the same number it snaps a first
  `from` or a last `to` inside to the edge's ends. One number on both sides, so every list the
  command accepts tiles the edge with no gap and no overlap: stretches that match in angle, height
  and side build the bend a whole-edge flange builds, and stretches that differ build one bend
  each. A wider gap is refused.
- **Every segment bends:** each stretch becomes a bend with its own angle, height, setback and
  side, so a bend that changes angle, height or side along one edge is one feature. Consecutive
  stretches that match in angle, height and side merge into one bend. There is no flat stretch
  between segments.
- **Junctions are snapped shut:** a junction within `SEGMENT_JOIN_EPS` is snapped to the stretch
  before it whatever the two stretches' angle, height or side are, so no interior gap survives into
  trimming or the flat pattern; only the 1e-12 attribute comparison decides whether they are one
  bend. A list 5e-10 apart with different heights builds the same part as the exact partition.
- **One straight line, whole:** a split edge's fractions run along a straight line of the outline
  and the whole stretch must lie on it. A cut-out that shortened the line is fine (the stretch left
  is still one line); a notch or a step between two collinear pieces is not, and is refused.
- **Direction:** fractions run from the end of the edge where the sheet's outline enters it, along
  the outline's own direction (counter-clockwise in the flat pattern's coordinates). An
  asymmetric partition therefore depends on it: check `sheet.export_bend_table`'s flat centre
  lines, or keep the partition symmetric, and swap the fractions if the bends land mirrored.
- **Junctions:** no corner is closed where two segments meet, and by default no bend relief is cut
  there: the two bends butt along the junction line. A segment may ask for one at the junction
  after it with `relief`: `{"shape":"straight"|"rectangular"|"obround"|"tear"|"notch",
  "width"?:length,"depth"?:length}` (rule's `relief_width`/`relief_depth` where left out; `round`
  is refused as a closed hole that does not part the junction, use `obround` at depth = width/2).
  Only the segment whose `to` is the junction takes one (never the last of an edge, never a
  junction the merge closes). The notch is `width` across the junction, centred, from `depth`
  before the deeper bend line out to the nearer far edge, cut from the parent panel (the base, or
  the flange the stretches hang off) and both stretches, so the two are parted and joined only
  through the parent panel `depth` back; `straight` and `rectangular` are the same rectangle,
  `obround` ends its inner end in a half round, `tear` is the zero-width cut made `depth` deeper,
  cut whatever the two stretches' sides are, `notch` is none. Half the width must fit the narrower stretch. It shows
  on `OUTLINE`, never on `CUT`, and shortens both bends in the bend table by half the width. A
  relief that cannot be cut refuses the feature naming `edges[i].segments[j].relief`; nothing is
  clamped. Only the outermost segments take part in corner closing
  and end relief. Where the two stretches bend to opposite sides the blank is cut along their
  junction, from the inner bend line out to the nearer stretch's far edge, in the flat pattern and
  the DXF: a blank joined there cannot fold, one stretch up and the next down. Same-side stretches
  stay joined unless the segment before the junction asks for a `tear`, which cuts the junction's
  slit there too. Stretches at
  different angles can have different setbacks, depending on the rule's position (`inside` sets
  the bend line back, `outside` does not), so their bend lines can be offset; the cut starts at the
  inner of the two and so covers the strip between them, over which the folded part separates, and
  its outer end is the nearer far edge, past which only the longer stretch's material remains.
  Where a cut-out took that
  far edge away, the cut is clipped to the material that is left: it runs from the bend line to the
  nearest boundary the junction line meets (a notch's edge, for one), so the blank is parted as far
  as its remaining material allows; a line and a circular arc are met exactly, so a round notch ends
  the cut on the arc itself, which the DXF splits there. Only the stretch of the line from the bend
  line out to the junction's own tip belongs to that junction: past the tip the line runs on through
  material the bend never reaches (another arm of a C-shaped blank, for one), and that material keeps
  no cut. A junction with no material left outward of
  the bend line has nothing to part and is left alone. The slit is zero-width, so the DXF carries
  two coincident outline lines there: a cutter may follow both, so check the toolpath before
  cutting and tell the shop. Same-side stretches stay
  one piece. A junction the command accepts within `SEGMENT_JOIN_EPS` is snapped shut, and a
  stretch narrower than that tolerance is no bend of its own: the run before it takes that stretch
  (its angle and height do not build), so the bends still tile the edge with nothing left uncovered,
  every span the build makes runs forwards, and none reaches the flat pattern reversed. The same
  holds for stretches at the very start, with no run before them yet: they are absorbed by the run
  that follows them, and that run still starts at the edge's start (0), so the first bend covers the
  edge from 0 and the last ends at 1 however many stretches were absorbed. A junction that overlaps,
  not just one that gaps, is snapped the same way: a stretch that starts below the covered end starts
  where the edge is already covered, so the runs are sorted, contiguous and never overlap and the
  part is the partition's.
- **Refused:** `segments` on a base or contour flange; a split edge whose stretch leaves one
  straight line of the outline (a cut-out that shortened the line is fine, a notch or a step across
  it is not); `then` with `segments` (the Flange dialog refuses it and names the edge, rather than
  dropping the chain); more than 64 segments (`MAX_SEGMENTS = 64`). Each bend costs two flat pieces
  and the flat budget is 4096 (`MAX_FLAT_PIECES`), so a design holds at most 2047 bends.

The refusals are the contract; quote them when a call fails:

| Wrong | Message |
|---|---|
| `segments` on a base or contour flange | `segments is only for edge flanges (a base or contour flange has no edge to divide)` |
| `segments` beside `edges` | `` `segments` belongs inside an `edges` item: edges [{point, segments}] `` |
| not a list | `edges[i].segments must list segments {from, to, angle?, height?, flip?, relief?}` |
| count | `edges[i].segments must list 1…64 segments` |
| unknown key | `edges[i].segments[j]: unknown key k (a segment takes from, to, angle, height, flip and relief)` |
| fraction missing or out of 0…1 | `edges[i].segments[j].from must be a fraction from 0 to 1` |
| `to` not above `from` | `edges[i].segments[j].to must be more than its from` |
| first `from` not 0 | `edges[i].segments[0].from must be 0: the segments cover the whole edge` |
| last `to` not 1 | `edges[i].segments[n].to must be 1: the segments cover the whole edge` |
| gap or overlap | `edges[i].segments[j].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)` |
| `flip` not a bool | `edges[i].segments[j].flip must be true or false` |
| angle outside 0…180° | `edges[i].segments[j]: the flange angle must be between 0 and 180°` |
| height below the bend's minimum | `edges[i].segments[j]: the flange height must be at least X mm for this bend` |
| `then` with `segments` | `not supported yet: then on a segmented edge (bend each segment's far edge in its own feature)` |
| the Flange dialog's `then` with a split edge | `edge N is split into segments: a split edge takes no `then`; bend each segment's far edge in its own feature` |
| a split curved edge | `not supported yet: segments on a curved edge (pick a straight edge of the sheet)` |
| `relief` without a shape | `edges[i].segments[j].relief needs a shape (straight, rectangular, obround, tear or notch)` |
| unknown relief shape | `edges[i].segments[j].relief.shape must be straight, rectangular, obround, tear or notch` |
| `round` relief | `edges[i].segments[j].relief.shape: a round relief is a closed hole and does not part the junction; use obround with a depth of half its width` |
| relief width below 0.01 mm | `edges[i].segments[j].relief.width X mm is below 0.01 mm` |
| relief on the last segment | `edges[i].segments[j].relief: the last segment of an edge has no junction after it (put the relief on the segment that ends at the junction)` |
| relief at a junction the merge closes | `edges[i].segments[j].relief: segments a and b are one bend (same angle, height and side), so there is no junction after segment a` |
| negative depth | `edges[i].segments[j].relief.depth must be at least 0` |
| depth past the material inboard of the junction | `edges[i].segments[j].relief: a depth of D mm is deeper than the material inboard of the junction (R mm)` |
| obround too shallow | `edges[i].segments[j].relief: an obround relief needs a depth of at least half its width (W mm)` |
| width wider than the narrower stretch | `edges[i].segments[j].relief is W mm wide, wider than segment n (L mm); make the segment wider or the relief narrower` |
| the notch splits the blank | `edges[i].segments[j].relief would cut the sheet apart; reduce its depth` |
| a tear that parts the blank | `edges[i].segments[j].relief: a depth of D mm runs the tear from one edge of the blank to another, together with the junction cuts already there; it would part the blank` |

## Bend arithmetic

With bend angle θ (radians), inner radius R, thickness T and K-factor k:

- bend allowance: `θ · (R + k · T)` (`allowance` in the doc layer).
- setback from the edge for `position` `inside` (default): `(R + T) · tan(θ/2)`. `outside`: 0;
  `middle`: half of inside; `material_outside`: `R · tan(θ/2)`; `tangent`: `R + T` at 90° and
  above, `(R + T) · sin θ` below.
  An `offset` d takes d off whichever setback the position gives (the base grows by d).
- leg (the flat panel past the bend): the height less what sits before it, which is
  `(R + T) · tan(θ/2)` for `height_from` `outer`, `R · tan(θ/2)` for `inner`, and `R + T` for
  `tangent` past 90°.
- flat size: the base less its setback, plus the allowance, plus the leg. The folded volume is the
  flat area times the thickness.

For the AL2 rule above (T 2, k 0.5, R 1) at 90°: allowance π = 3.141592653589793, setback 3, so a
20 mm flange has a 17 mm leg. At 45°: allowance π/2, setback 3·tan(22.5°) =
1.2426406871192852, and a 15 mm flange has a 13.757359312880714 mm leg.

The worked numbers here and the volume check (flat area times thickness) assume the rule's K-factor
is 0.5, as the example rule's is: with another K the allowance, the flat area and the volume it
implies all change.

## Rule values and the unfold method

Ask the shop for the rule: thickness, K-factor (or a 90° deduction or allowance), bend radius,
relief width and depth, the gap between flanges that meet at a corner, and the corner relief. Never
invent a K-factor: it depends on the material, the tooling and the grain direction.

Every bend unfolds from the rule's K-factor. A rule can give that K-factor directly
(`unfold_method` `k_factor`, the default) or take a shop's chart value instead: `unfold_method`
`deduction` or `allowance`, with `unfold_value` the 90° bend deduction or allowance for the rule's
thickness and radius. The rule derives K = (2·BA90/π − R)/T, with BA90 = 2·(R + T) − BD90 for a
deduction, and refuses a value whose K is outside 0…1, naming the range. The arithmetic above
stays the same: read the derived K from `sheet.rules` (`values.k_factor`). One chart value fits
one thickness and radius, so make one rule per chart line. A library pick (`material` with
`gauge`) changes the thickness, so it takes such a rule back to `k_factor`, said in `notes`,
unless the same call gives `unfold_method` or `unfold_value`.

A bend made at another angle or with another tool than the rest of the part can unfold by its own
K-factor: give the edge flange `k_factor` (0…1), or `bend_allowance`, the flat length of the bend
at its own angle θ, which gives it K = (BA/θ − R)/T (θ in radians). A measured allowance may give a
K outside 0…1, and that is taken: `{"type":"edge","edges":[[50,0,2]],"height":20,"angle":30,
"bend_allowance":"2.5 mm"}` on a 2 mm sheet with a 2 mm radius unfolds by K 1.387. Not both, and
not on a base or contour flange. The folded part is the same; the flat, the bend table's
`allowance` and its row's `k_factor` follow the bend's own, and the table's top `k_factor` stays the
rule's. A converted part whose bends were laid out by a bend deduction at several angles needs
this: a deduction at each angle is another K (BA = 2·(R + T)·tan(θ/2) − BD).

## Corners and relief

- Bends that meet at a corner of the base are closed toward each other (mitred), whether one
  feature or separate features made them, with the rule's `gap` between them, and the corner
  relief the rule (or the feature's `corner_relief_shape`/`corner_relief`) gives; between two
  features, the relief of the later one that sets either parameter (a later feature that sets
  neither keeps the earlier one's).
- Two bends of one split edge never close toward each other at a junction.
- `start_setback`/`end_setback` keep a flange off a corner: it stops that far short of the corner,
  and the flange already there keeps its end.
- A bend that ends beside more of the base gets the rule's bend relief there; a bend narrower than
  the relief width gets none, with a warning.
- A flange on a hole's edge (an internal flange, or tongue) is laid out in the hole, narrower than
  the edge by the rule's `relief_width` at each corner of the hole: its bend reliefs lie there,
  inside the hole, so the hole keeps its sides as drawn, and under the bend they notch the plate
  to `relief_depth` past where the bend starts. A hem on a hole's edge is narrowed alike. An edge
  no longer than two relief widths is refused (`… gives up the bend relief's width, X mm, at each
  corner of the hole: this edge, Y mm long, leaves it no width`). With a `relief_width` of 0 the
  tongue keeps the edge's whole width, and the blank is cut with no width along its sides, from
  the bend line to its far end: two sides and the tip make a U-shaped cut, listed under `slits`
  in `sheet.flat_pattern` and drawn on `OUTLINE` in the DXF. Its flat must lie clear in the
  hole, or the build is refused, saying why:
  - `a flange on a hole's edge runs X mm past the hole's edge when laid flat: …` (shorten it by
    more than X, or make the hole longer);
  - `a flange on a hole's edge ends on the hole's edge when laid flat, …`;
  - `a hem on a hole's edge lies along the hole's sides when laid flat, …`: with no relief width
    nothing parts it from the hole's sides;
  - `two flanges at a corner of a hole run into each other when laid flat: …`;
  - `two flanges on opposite edges of a hole run X mm into each other when laid flat: …`.

## Flat pattern and exports

Before handing a part to a shop, check:

1. `sheet.flat_pattern`: the flat size fits the stock; the outline and cut-outs are what you
   planned; each bend's length, angle and direction match the plan.
2. `sheet.export_bend_table {"format":"json"}`: one row per bend, with its flat centre line; the
   allowances follow from the rule. A junction relief that removes material (`straight`,
   `rectangular`, `obround`) shortens both bends of that junction by half its width; `tear` cuts
   nothing in the flat plane and `notch` is no relief, so neither shortens a bend, and angle,
   radius and allowance do not change.
3. `inspect.interference` and `inspect.clearance` against the mating bodies: zero overlap, the
   rule's gap or more.
4. `sheet.export_dxf`: layers and bend notes; `bend_lines: false` when the cutter would cut them.

## Inference recipes (FR-17 to FR-20)

### Segment inference (FR-17)
1. Take the intent: what the part must do at that edge (stiffener positions, clearances, mating
   faces, where the load is).
2. Decide how many bends the edge carries and where their boundaries fall, in mm along the usable
   stretch. Convert to fractions from the direction rule above.
3. State the assumption, the confidence (high when the intent gives dimensions, medium when it
   gives a count or a spacing rule, low when inferred) and one alternative partition with its
   reason.
4. Check each stretch's length and each height against the bend's minimum, then build one flange
   feature and verify the bend table's lengths and angles.

### Angle inference (FR-18)
1. Propose one angle with a confidence: high when the mating geometry fixes it (measure the faces
   or the gap), medium for a standard shop angle (90°, 45°, 135°), low when inferred.
2. Give at least one alternative and why it is worse (a taller leg, a clash, a non-standard tool).
3. Refuse when the geometry contradicts the words: say what you measured (for example the mating
   face is at 45° from the base, so a 90° bend cannot sit flush) and ask, rather than bending.
4. Verify with `inspect.clearance`/`inspect.interference` and the bend table.

### Natural language (FR-19)
| Phrase | Parameters |
|---|---|
| "90 degree flange 20 mm high on the long edge" | `{"type":"edge","edges":[[100,0,2]],"angle":"90 deg","height":"20 mm"}` on the long edge's midpoint |
| "fold the back up 20 mm at 90° except the last 50 mm, which stays at 45°" | `segments` tiling the edge: the last stretch at `"45 deg"`, height as stated or asked |
| "two stiffeners side by side on that edge, 15 mm high" | two segments with `height":"15 mm"` and the split where the intent puts it |
| "make it from 1.5 mm aluminium with K 0.44" | `sheet.manage_rules` with `thickness` and `k_factor`, then the flange |
| "hem the top edge 8 mm" | `sheet.hem {"edges":[[...]],"length":"8 mm"}` |
| "unfold it and give me the flat" | `sheet.unfold`, then `sheet.flat_pattern` |

Read the numbers back to the user when the phrase is ambiguous (a height with no datum, a direction,
which edge is "the long edge" on a near-square part) before building.

### Multi-flange optimisation (FR-20)
1. State the objective: zero `inspect.interference` volume between the sheet and the mating bodies,
   `inspect.clearance` at least the rule's `gap`, the flat within the stock, every radius at or
   above the rule's.
2. Variables: segment fractions, angles, heights and sides. At most 8 candidate sets; use
   `inspect.parameter_sweep` for one parameter over a range, and `undo` to roll back a build.
3. Score every candidate and keep the numbers; stop when the objective is met or the 8th candidate
   is scored.
4. Report the winner, its margin over the runner-up and every iteration's objective values. Never
   claim an improvement without the numbers.

## Traps

- **Fractions need the direction:** an asymmetric partition can land mirrored. Check the bend
  table's centre lines against the plan, or keep the partition symmetric.
- **Segments are not set-backs:** they tile the edge; a gap is refused.
- **Deleting a stretch in the Flange dialog keeps the edge whole:** the gap the removed stretch
  leaves is bridged from the stretches beside it, never from the removed row (its fields may be
  mid-edit and empty): the stretch before it reaches to where the stretch after it starts, or to
  the edge's end when none follows. A boundary the user did not touch does not move, and removing
  the only stretch left makes the whole edge. The dialog never submits a list with a gap.
- **Per-edge versus per-segment:** `angle` and `height` at the edge entry are that edge's values; a
  segment's own values override them; the feature's values are the last fallback.
- **A named stretch keeps its name with its material:** redefining a split edge after a stretch is
  deleted or merged keeps the surviving stretch's own model parameter name (the name on the value it
  still has; failing that, the name whose span it still covers), and the deleted stretch's name goes
  away. Expressions that read the survivor's name still read its height; a deleted stretch's name
  never lands on a stretch whose value came from elsewhere. A segment input is keyed by its edge's
  pick point, the physical edge, not by the edge's place in the list: reordering the `edges` list
  keeps every name on its own edge's stretch. A pick point that moves by a hair still names the same
  edge: two picks within the document's pick tolerance (`appearance::pick_tolerance`, 1e-6 mm where
  no body applies) are the same edge, so redefining with a nudged pick keeps the edge's and its
  stretches' names; a pick that moved further still takes the nearest edge point on the same feature
  within a sane bound, and a genuinely different edge keeps its own name.
- **`flip` is per segment:** it replaces the feature's `flip` outright for that stretch: `false` is
  the default direction and `true` the other one, whatever the feature's `flip` is. It is not a turn
  relative to the feature.
- **`then` is refused with `segments`:** bend each segment's far edge in its own feature. The
  Flange dialog says the same, naming the edge: `edge N is split into segments: a split edge takes
  no `then`; bend each segment's far edge in its own feature`.
- **Edge picks** are plain numbers on a top or bottom face at the sheet's thickness; a pick on the
  bottom face flips `top`. The pick snaps to the nearest edge.
- **`segments` on a base or contour flange** is refused: there is no edge to divide.
- **The flat budget:** 4096 flat pieces, two per bend, so at most 2047 bends.
- **A bend narrower than the relief width** gets no relief and a warning.
- **The flat pattern is refused** once a feature that is not sheet metal changed the body after
  its sheet metal features: remove or suppress it, or model that shape with sheet metal features.
- **`Thickness` inside a rule** is that rule's thickness, not the design's.

## Worked example: a request turned into one flange feature

Request: "Make it from 2 mm steel, K 0.5, bend radius 1 mm. Base 200 × 100 mm. Fold the back edge
up 20 mm at 90°, except the last 50 mm, which steps down to 45° at 15 mm."

Mapping: the back edge is the 200 mm edge from (0,0) to (200,0); its midpoint is `[100,0,2]`; the
first 150 mm is one bend at 90°/20 mm, the last 50 mm another at 45°/15 mm, so two segments, with
the boundary at 0.75 of the stretch.

```json
{"commands":[
 {"command":"sheet.manage_rules","params":{"name":"AL2","thickness":"2 mm","k_factor":0.5,
  "bend_radius":"1 mm","active":true}},
 {"command":"sketch.create","params":{"plane":"XY","name":"Base"}},
 {"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[200,100]}},
 {"command":"sketch.finish","params":{}},
 {"command":"sheet.flange","params":{"sketch":"Base"}},
 {"command":"sheet.flange","params":{"type":"edge","edges":[{"point":[100,0,2],"segments":[
  {"from":0,"to":0.75,"angle":"90 deg","height":"20 mm"},
  {"from":0.75,"to":1,"angle":"45 deg","height":"15 mm"}]}],
  "height":"20 mm","angle":"90 deg","position":"inside"}}
]}
```

Expected, by hand:

- Flat area 23275.514645666284 mm²; folded volume 46551.02929133257 mm³.
- Flat size 200 × 117.1415926535898 × 2 mm; the 45° part's flat edge reaches 114.08551495255631 mm,
  and the base's flat edge steps by 1.7573593128807148 mm at the junction.
- `sheet.export_bend_table {"format":"json"}`: two bends, 150 mm at 90° and 50 mm at 45°, allowances
  π and π/2, both up; their flat centre lines show which end of the edge the fractions started
  from.
- `inspect.measure` must report 46551.03 mm³ within 0.01 %; anything else means the bend did not
  build as planned.

The 3-segment variant in the command section (90°/20 mm, 90°/15 mm, 45°/15 mm at 0.5 and 0.75)
gives three bends of 100, 50 and 50 mm and a volume of 46051.02929133257 mm³: the 15 mm stretch's
leg is 12 mm, not the 17 mm a 20 mm stretch has, so the area is 250 mm² smaller.
