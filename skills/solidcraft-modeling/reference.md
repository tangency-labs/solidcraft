# SolidCraft command reference for agents

Over MCP, build a part as one `run_script` program (TypeScript; each command below is a function taking the same parameters, `solid.box({...})`): see `code-mode.md` next to this file. The command shapes here are the same in a script, a `batch` and `call_command`.

These are the shapes of the commands a part build needs, so an agent rarely has to call `find_commands`. The worked example at the end runs in CI (`skill_reference_example_builds_as_documented` in `crates/mcp/src/tests.rs`).

- Lengths are in mm.
- Lengths take a unit suffix, in parameters and in feature fields: `"16 in"` is 406.4 mm, and `length:"1 in"` works in `solid.box`. `measure` still reports mm.
- Angles inside expressions take units: `"30 deg"`.
- Any numeric field can be an expression that names parameters: `"w/2 - wall - 6"`.

## Canonical MCP shapes & high-frequency traps

- **Tools vs commands:** `execute {"command":"solid.box","params":{...}}`, `call_command {"id":"solid.box","params":{...}}`, `describe_command {"id":"solid.box"}` (note `id` on `call_command`/`describe_command`, `command` on `execute`). Dotted names (`timeline.inspect`, `timeline.edit`, `solid.box`) are **engine commands**, never MCP tool names — always call them through `execute`, `call_command`, or `batch`. `batch` steps are `{"command":"solid.box","params":{...}}` (`screenshot` and `body_topology` are standalone tools, never batch steps). `measure {}` measures all bodies (`{"body":"Body1"}` for one; there is no `bodies` arg on `measure`).
- **Primitives & booleans (`solid.box` / `solid.cylinder` / `solid.combine`):** `solid.box {"length":40, "width":30, "height":10}` is placed by `corner: [x,y,z]` (minimum corner, default origin) or `center: [x,y,z]` (3D centroid in mm, never booleans like `[true,true,false]`; uses `length`/`width`/`height`, not `size`). `solid.cylinder {"diameter":10, "height":20, "base":[0,0,10], "operation":"join"}` takes **`base` `[x,y,z]`** for the bottom center (NOT `center` or `position`). Boolean ops on existing bodies use `solid.combine` (not `solid.fuse`/`solid.union`/`solid.boolean`).
- **Editing an existing feature (`timeline.edit`):** `set_parameter` is for **user parameters only** — a feature's field (such as `"Cylinder1.diameter"`) is not a parameter. To edit an existing feature in place, call `execute` with `timeline.inspect {"feature": id|name}` to see its stored field names, then `execute` with `timeline.edit {"feature": id|name, "set": {...}}`. Stored field names match `timeline.inspect`, not always the creation command: e.g. Cylinder stores `radius` (half of diameter), Extrude stores `extent: {"distance": ...}`, and Box stores `corner` + `centred`.
- **Lines & constraints:** `sketch.line {"points": [[0,0], [30,0], [0,20]], "closed": true}` draws a line or closed polyline in one call (takes `points`, not `p0`/`p1` or `start`/`end`). `sketch.constraint.fix {"entity": "l1.start"}` takes `entity`/`entities` (not `point`), while `sketch.constraint.horizontal` / `sketch.constraint.vertical` take `line` (or `points`), not `entity`.
- **Appearance & PBR (`appearance.assign`):** pass `bodies`, `color`, `opacity`, and `pbr` as **top-level keys**: `appearance.assign {"bodies":["Body1"], "color":"#2f353d", "opacity":1, "pbr":{"metallic":0.8, "roughness":0.35, "dielectric_ior":1.5}}`. `body` is only a face disambiguator with `faces`, `appearance` is a preset name string (never a nested object), and `pbr` requires all three keys (`metallic`, `roughness`, `dielectric_ior`).
- **Edge picks (`solid.fillet` / `solid.chamfer`):** pass a point in each edge's interior (its **midpoint**, listed by `body_topology`), NEVER a corner vertex where 3 edges meet (e.g. on a 30 mm cube centered at `(0,0,15)`, top edge midpoints are `[0,15,30]`, `[0,-15,30]`, `[15,0,30]`, `[-15,0,30]`, not `[15,15,30]`).

## Sketch planes: where sketch (x, y) lands in the world

| `plane` | sketch x | sketch y | normal (+distance) |
|---|---|---|---|
| `"XY"` | +X | +Y | +Z |
| `"XZ"` | +X | **-Z** | +Y |
| `"YZ"` | +Y | +Z | +X |
| `{origin, x_dir, y_dir}` | x_dir | y_dir | x_dir x y_dir |

- `offset: "expr"` on `sketch.create` moves the plane along its normal and follows parameters.
- **Revolve direction:** a positive `angle` in `solid.revolve` and `surface.revolve` turns the profile out of the sketch plane towards the normal side, whichever way the axis points. It is not the right-hand rule about the axis. `solid.move` and `occurrence.move` do turn by the right-hand rule about their `axis`, and so does `solid.pattern.circular` by default (`reversed: true` or `alignment: left` places its copies the other way).
- **Front wall (-Y) of a part centred on the origin:**
  - Sketch on `{"plane":"XZ","offset":"-d/2"}`.
  - Draw a feature at height z at sketch y = **-z**.
  - A cut with a positive distance goes into the wall.
- **Top face:** sketch on `{"plane":"XY","offset":"h"}`.
- **Hole direction:** `solid.hole {sketch}` drills into the part from the face nearest the sketch. A hole sketch at z=0, or below the part, drills up into the bottom face. Put the sketch on the face the hole starts from.
- **Hole start in the air:** Give `solid.hole` an explicit `direction` and `depth` with an off-body `position`. The start moves to the first face along that direction, and the hole and counterbore depths are measured from that face. The reply reports the distance moved. Set `from_position: true` to measure depths from the given position. This requires an off-face point and cannot be combined with `to`.

## Ids

- **Numbering:** every creator returns `created: {points, curves, constraints, dimensions}`. Ids are stable and numbered per sketch.
- **Curves:** `l1`, `c1`, `a1`.
- **Points:** `p1`, `l1.start`, `l1.end`, `c1.center`, `a1.center`, and the sketch origin `"origin"`.
- **A coordinate that names a parameter adds a point:** a point given to a creator as an expression (`["W/2","35"]`) can become a numbered point of its own, even where plain numbers add none (the `through` of `sketch.arc.three_point`, a point of `sketch.circle.three_point`). Later `p` numbers can then shift: read the ids from `created.points` instead of counting.
- **Rectangles:** `sketch.rectangle.*` also returns `sides {bottom,right,top,left}` and `corners {bottom_left,...}`.
  - `sketch.rectangle.two_point`, `sketch.rectangle.center`, `sketch.rectangle.three_point` and `sketch.rectangle.rounded` accept `equal: true` (default false). This creates a square with an Equal constraint between adjacent straight sides. Two-point and rounded squares use the larger cursor extent; center squares use twice the larger center-to-corner offset. Three-point squares keep the first edge and choose the perpendicular side from the third point. For example, `{p0:[0,0],p1:[20,10],equal:true}` draws a 20 × 20 two-point square. Rounded squares apply the radius after squaring. Referenced points and expression coordinates remain constrained.
  - Two-point and center rectangles accept `rotatable: true` independently of `equal`, keeping one Horizontal constraint on the bottom side. Set both to keep the sides equal, then delete that Horizontal constraint to let the square turn.
  - `rectangle.center` adds 2 construction diagonals, so each corner joins 3 lines. Where more than two lines meet, a construction line is not a side, so `sketch.fillet {"point":"p3","radius":2}` rounds the corner between its two sides. With `center` and `corner` given as coordinates its centre point is `p5` (the fifth point it makes).
  - `rectangle.two_point` (`p0`, `p1`) and `rectangle.center` (`center`, `corner`) also take a snap that holds the point: `"mid:<line>"`, `"on:<curve>:x,y"`, `"x:<a>+<b>:x,y"`, `"vertex:x,y,z"`, `{vertex: [x,y,z]}` or `{on_edge: [x,y,z]}`. The snap's point is made before the rectangle's own, so do not count ids then: read the corners from `corners` and all new points from `created.points`. A `center` snapped onto a curve, a midpoint or a crossing is the first point in `created.points`.
- **Slots:** `sketch.slot.center_to_center` creates 2 lines, 2 arcs and 4 points, plus `a1.center` and `a2.center`, a construction centre line between the arc centres (the reply's `centre_line`) and its middle point (`middle`). `sketch.slot.overall` also adds the two outer end points and spans its construction centre line between them through both arc centres. The ids count on from what the sketch already has: in an empty sketch `l1, a1, l2, a2`, the centre line `l3`, `p1`-`p4`, the middle point `p5`, and for `sketch.slot.overall` the outer ends `p6` and `p7`; after a `rectangle.two_point` `l5, a1, l6, a2`, the centre line `l7`, `p5`-`p8`, the middle point `p9`, and for `sketch.slot.overall` the outer ends `p10` and `p11`.
  - **Which end is which:** the first arc in the returned `curves` is the round end at `p1` and the second the one at `p0` (`a1` and `a2` in a sketch with no arcs yet). Dimension each arc centre with the numbers of its own end: swapped, the dimensions move the slot or are refused. In `slot.center_to_center` the centres are at `p1` and `p0`; in `slot.overall` each is `width/2` inside its end.
  - The `length` role of `slot.overall` is the overall length. The arc centres are at ±(length/2 - width/2).
  - After `length` and `width`, 3 dof remain. To remove them, dimension `origin` to `a1.center` horizontally and vertically, and `origin` to `a2.center` vertically. For a slot along Y the solver refuses that last dimension as over-constraining; dimension `a2.center` horizontally instead.
  - `sketch.slot.center_point` creates no centre point. Dimension an arc centre instead.
- **Circles:** `sketch.circle.center` creates `c1` and `c1.center`, and no `p` point.
- **Dimensions** share the `k` counter with constraints.
- **Constraints can add curves:** a constraint about an axis, such as `sketch.constraint.symmetry` with `line:"y"`, adds a construction line and so takes the next `l` id. Read `created` before you count further.
- **Symmetry of two lines:** pass `mode:"lines"` to mirror the lines while letting their endpoints slide. Pass `mode:"endpoints"` or omit `mode` to mirror the endpoints in pairs.
- **Over-constraining** is refused with `that conflicts with the sketch: neither entity can move to satisfy it`. For example, symmetry already makes two circles equal.

## Dimensions

```json
{"command":"sketch.dimension","params":{"entities":["origin","c1.center"],"type":"horizontal","value":"w/2 - wall - 6"}}
{"command":"sketch.dimension","params":{"entities":["c1"],"type":"diameter","value":"6"}}
{"command":"sketch.dimension","params":{"entities":["l1"],"value":"w"}}
{"command":"sketch.dimension","params":{"entities":["l1","c1"],"value":"2"}}
{"command":"sketch.dimension","params":{"entities":["c1","c2"],"value":"3"}}
```

A line, a point or another circle with a circle or arc measures to its edge (0 is tangent, or the point on the circle); two circles measure between their edges (the overlap when they cross, the thinnest wall when one is inside the other). Give the centre point (`c1.center`) for the distance to the centre.

Distances are unsigned. Draw the geometry on the correct side first, and the dimension keeps it there.

`sketch.draw.dimensioned` creates a shape and its dimensions in one undo step. The dimension roles depend on the creator:

| Creator | Roles |
|---|---|
| `line` (exactly 2 points) | `length`, `angle` |
| `rectangle.*` | `width`, `height` |
| `circle.*` | `radius` or `diameter` |
| `arc.center_point` | `radius`, `sweep` |
| `slot.center_to_center`, `slot.overall` | `length`, `width` |
| `polygon.*` | `radius` |

```json
{"command":"sketch.draw.dimensioned","params":{"command":"sketch.rectangle.center","params":{"center":[0,0],"corner":[35,25]},"dimensions":{"width":"w","height":"d"}}}
```

## Features

| Command | Minimal params | Traps |
|---|---|---|
| `solid.extrude` | `distance` | `profiles` defaults to **every region**, with a region inside another as a hole in it: two concentric circles give a ring. Pick regions with `[{"point":[x,y]}]` or `[index]`. Other options: `operation` (new/join/cut/intersect/auto), `direction` (positive/negative/symmetric), `through_all: true`, `start_offset`, `to`/`from` (To/From Object: a point `[x,y,z]`, or `{"plane":"Name"}` / `{"construct_point":"Name"}`, which the extrude follows when a parameter moves it; a slanted plane cuts the end along it, a plane the extrusion runs along is refused); with two sides, `to2` takes the same forms for the second side, but a slanted plane is refused there. A cut that misses reports success. |
| `solid.box` | `length`, `width`, `height` | `center:[x,y,z]` or `corner`. The quickest way to block out a part. `body_name` names the body it makes. With `operation:"cut"`, `targets:["Top"]` cuts only the bodies listed, so the cutter can pass through other bodies. |
| `solid.cylinder` | `radius` or `diameter`, `height` | `base` is the centre of the bottom (default origin), `axis` defaults to `Z`. Expressions work in `base`, and unitless ones in `axis`, which the cylinder follows: use `sin`/`cos` of an angle parameter (`["0", "-sin(t)", "-cos(t)"]`), or divide a parameter added as a plain number by its unit, since such a parameter is a length (`["n / 1 mm", 0, 1]`, not `["n", 0, 1]`). To tie a cylinder standing on a flat face to the part, give `base` as numbers on that face and add `references: [{edge:[x,y,z], distance}]` (up to two straight edges of the face, as for `solid.hole`): the base centre then sits at those distances from the edges and follows them. `solid.cone` (`top_radius` besides) takes the same `base`, `axis` and `references`. Always pass `operation`. `body_name` and `targets` work as for `solid.box`. |
| `sketch.slot.overall` / `sketch.slot.center_to_center` | `p0`, `p1` (overall ends / arc centres), `width` | Ids and dof are in the "Ids" section above. |
| `solid.fillet` between faces | `between_faces:[a,b]`, `radius` | Give points inside two faces on one solid or their names from `model.faces`. Adjacent faces round and save only the shared edges. Two planes separated by a single straight bevel from a Chamfer feature replace it with a constant, exact round. Other gaps are refused. Omit `edges`, `edge_radii` and `tangent_chain`. Without `between_faces`, each face selects its entire boundary. |
| `solid.fillet` / `solid.chamfer` | `edges:[[x,y,z]]`, `radius` / `distance` | The pick snaps to the **nearest** edge and must lie along an edge's interior (its **midpoint**, from `body_topology`) — a corner vertex where 3 edges meet is refused. A pick farther than 5% of the body's size from every edge is refused. The reply's `picks` lists the edge each pick took and its distance from the pick, and `warning` names a pick that is off its edge: read them, or check that the face count changed. A pick where two bodies have an edge, shown or hidden (parts touching, the halves of a split), is refused naming both: give `body`. One pick takes the whole tangent chain: a rounded rim needs 1 point, not 8. |
| `timeline.edit` | `feature: id\|name`, `set: {...}` | Modifies an existing feature's stored fields in place and rebuilds. Run `timeline.inspect {"feature": ...}` first to see exact stored keys (Cylinder uses `radius`, Extrude uses `extent: {"distance": ...}`, Box uses `corner`/`centred`). Do not use `set_parameter` on a feature's field or `solid.extrude {"operation":"edit"}`. |
| `appearance.assign` | `bodies:[names]`, `color`, `opacity?`, `pbr?`, `emissive?` | Top-level keys only (`appearance` is a preset string name, never an object; `body` is only for `faces`). `pbr` requires `color` or `appearance`, `opacity: 1`, and all three keys `{"metallic":0.8,"roughness":0.35,"dielectric_ior":1.5}`. `emissive` is a lit surface's glow, `{"color":"#ff2800","strength":2}`: saved and written to GLB, not drawn yet. |
| `solid.finger_joint` | `bodies:[2–32 names]` (or select bodies), `count` (default 3), `clearance` (default 0 mm), `inverted` (default false), `edge_offset` (default 0 mm) | Makes editable complementary fingers between intersecting plates in the active component, including plates crossing at non-right angles. The first selected plate is joined to each later plate in selection order; non-intersecting pairs are skipped. By default the first plate receives slots and each later plate supplies tabs; `inverted` changes whether the pattern starts with a slot or a tab without changing those roles. A failed pair is left unchanged from before that pair and reported as a feature warning; remaining pairs continue. Edit the timeline feature to change its ordered plates and parameters. Each connected overlap region must currently be provably uniform along the joint line and gets its own pattern based on that region's span, so regions of different lengths can have different segment widths. Cuts pass through each plate perpendicular to its face; each cut expands by half the clearance on each side along and across the joint. `count` creates `2 × count + 1` segments, and `edge_offset` lengthens the end segments. |
| `solid.shell` | `faces:[[x,y,z]]`, `thickness` | A point on each face to remove, or its name from `body_topology`. Fillet first, except an edge of a removed face or a fillet between curved faces (see Order in `SKILL.md`). Bodies with lofted or swept faces can often be shelled now: a loft through three circles shells 2 mm with its top open. Some still fail, often a loft between a polygon and a circle (`SMLib's check refuses the result`, #20539, #21312): check the result, and if the shell is refused, hollow the loft with a smaller loft and `operation: cut`. |
| `solid.hole` | `position:[x,y,z]` on a face (numbers or length expressions such as `["40", "width/2", "t"]`, which the hole then follows) + `diameter`, or `sketch` (+ `points`) | `clearance:"M3"`. `depth` defaults to through all and, like `cb_depth`, is measured from the snapped entry face, not from `position`; `measure_from:"position"` measures both from `position` along the axis instead (`position` may then lie above the face or inside the body, with `direction` given; among several bodies the entry is the nearest face the axis meets from the position; not with `references`; with `to` the hole ends at the To Object and `cb_depth` is still measured from `position`). `to` ends the hole at a point `[x,y,z]` on a face, or at a plane or construction point it follows when a parameter moves it: `{"plane":"Name"}` (where the hole's axis meets the plane) or `{"construct_point":"Name"}` (level with the point, along the axis). `type` is one of simple/drilled/counterbore/countersink. A `countersink` needs `cs_diameter` and `cs_angle`; a `counterbore` needs `cb_diameter` and `cb_depth`, or `head:"ISO 4762"` (socket head) / `"ISO 7380-1"` (button head) with `clearance`: the recess is then the head's diameter plus `head_gap` (default 0.5 mm) each side, and the head's height plus `head_gap` deep. `head:"ISO 10642"` (countersunk head) with `clearance` makes a 90° countersink the head's diameter plus `head_gap` each side wide instead. `clearance` may be a text parameter (`"screw"`), which the hole follows; `head` needs the size written out (`"M3"`), not a parameter. `allowance` (a length expression, may be negative) is added to the diameter the hole has without it, and to a recess `head` sized; give every hole `allowance: "print_allowance"` and one parameter sets a printer's allowance while each hole stays an M3 clearance or tapped hole (not with `modeled`). `position` is a fixed point; to tie it to the part, add `references: [{edge:[x,y,z], distance}]` (up to two straight edges of the face): the centre then sits at those distances from the edges and follows them. |
| `solid.pattern.rectangular` | `features`, `bodies` or `faces` (see below), `dir1`, `count1`, `spacing1` (+ `dir2`, `count2`, `spacing2`); `distance1`/`distance2`: `count_extent` (count + `extent1`, first copy to last), `spacing_extent` (spacing + `extent1`, `copy_at_end1`) or `count_list` (count + `spacing_list1`, or `spacing_list2` for direction 2; gaps used in turn and repeated) | Spacing and extent take expressions and follow parameters. `skip` omits placements; `skip_members` omits individual openings or bodies (see below). |
| `solid.pattern.circular` | `features`, `bodies` or `faces` (see below), `axis` (`"Z"`, `{origin, dir}` whose origin may be length expressions the pattern follows, or `{face: [x,y,z]}` / `{edge: [x,y,z]}` on a cylinder wall or circular edge, which the pattern follows), `count` | `angle` defaults to 360 deg. A full pattern keeps the COM on the axis, so check its radius with a top-view screenshot. Supports `skip` and `skip_members` (see below). |
| `solid.pattern.path` | `features` or `bodies`, `path_sketch`, `path: [curve IDs in order]`, `count`, `spacing` or `distance` | `spacing` is the gap along the path; `distance` spans the first to last placement. `orientation` is `identical` (default) or `path`; `flip` reverses travel; `start` or `start_fraction` sets the starting point. Supports `skip` and `skip_members` (see below). |
| `solid.mirror` | `features:[names or ids]` or `bodies:[names]`, `plane` (`XY`/`XZ`/`YZ`, a construction plane, or `{origin, normal}` whose origin may use length expressions) | Follows parameters. `features` can list another mirror or pattern, up to 8 deep, but not a pattern of `faces` or a mirror of `bodies`. One made from `features` gives only the copies it made, so list the feature it repeats too: `features:["Peg","PegRow"]`. A pattern of `bodies` brings its originals along, so list it alone. A pattern of `components` can be patterned again (up to 16 deep), not mirrored; each further pattern repeats every placement so far, so list only the last one. `bodies` can mirror the body it made. A sketch is not copied: alone it is refused, beside other features it is skipped, so list the features built from it. The mirror is a new body with the first free default name: `Body1`, `Body2` from `features`, and `Side (2)`, `Side (3)` from `bodies:["Side"]`. Read the name from `created_bodies`. With `combine:true`, a mirror that overlaps the original joins it and makes no new body. `features` copies only the features listed, so a later cut is left out unless you list it too. `bodies` copies the finished body. To name the mirror, use `body.rename {"body":"Side (2)","name":"Side_L"}`. The new name stays when parameters change. |
| `solid.loft` / `surface.loft` | `sections:[{"sketch":"A"}, …]` (2–50, in order; a `surface.loft` section takes the sketch's closed profile unless it names its `curves`, as a sketch of open curves must: `{"sketch":"A","curves":["a1"]}`) | The loft pairs the sections' corners by itself. `connectors` pins more pairs: each connector is one point on every section, `{curve, at}`, `at` the fraction of that sketch curve's own parameter in the direction it was drawn. `"connectors":[[{"curve":"s1","at":0.5},{"curve":"c","at":0.875}]]` turns a square-to-circle loft by 45°. `leave:[{"angle":20}, null]` turns the direction the loft leaves its first section in (degrees, within 85 either way, positive outwards) and `strength` (above 0, below 3, default 1) sets how far it holds it; the second entry is the last section's. `leave` is refused with rails, a point section or a centerline, and on `surface.loft` unless both ends are `g0`. Connectors are refused on sections with holes, with a point section or a centerline, and on a section picked from a body's edges (not yet). |
| `solid.loft.handles` / `surface.loft.handles` | `feature` (an existing loft of that kind) or `params` (the loft command's own parameters) | Read only: makes nothing. Returns each section's `outline`, every connector dot the loft shows (`stored: null` for a pair it finds by itself) with its `{at, curve, fraction}` on each section, and the end arrows (`ends`). A dot's `curve` and `fraction` are what a connector point stores; at a joint between two curves, `before` gives the same point on the curve before it. Each outline has its `lengths` (mm along it at each point) and `closed`; each connector its dots' `places` along their outlines; each end the `direction` its strength arrow stands in and the `side` a positive angle turns it towards. |

- **Skip copies (all three solid patterns, Features and Bodies):** instance 1 is the original and always stays; instance 2 is the first copy. `skip: [2, 4]` omits those whole placements, including openings added to their source later. `skip_members: [[2, "Hole pair", 0]]` omits only the first opening of **Hole pair** at instance 2. Give its feature name or numeric ID; the member index is zero-based. For bodies, use source 0 and the current index in `bodies`. Each selection is saved with the source sketch point, profile or body identity, so source reorder does not move it to a different opening. Reuse saved selectors unchanged when editing. New invalid instances, sources or members are refused atomically. Existing saved exclusions outside a reduced quantity warn and become active again when their source and placement return.
- **Names:** name every feature (`"name":"Standoff"`) and keep names unique across sketches and features. With a sketch and an extrude both called `Plate`, `timeline.roll_to {"feature":"Plate"}` is refused with ``ambiguous feature `Plate`: the features 1, 2 have that name. Use its numeric id``. Give the numeric id (`{"feature":2}`) or rename one of them.
- **Counts as parameters:** `parameters.add {"name":"n","expression":"6","unit":""}` creates a unitless parameter, and `"count":"n"` uses it in a pattern.
- **Patterning faces:** `solid.pattern.circular {"faces":[[x,y,z]],"axis":"Z","count":6}` (and rectangular) repeats what the faces of one solid body close in (a pocket, hole or boss), cutting or joining each copy, when it is not a feature of its own. Pick a point on each face, or face names; `body` names the body. Faces that do not close take the rest of the pocket or boss, and the reply warns. Copies keep the picked shape: they are not re-trimmed to a surface that differs from the original's. `join`, `skip` and To Object do not apply, and a pattern of faces cannot be patterned or mirrored again.
- **Names of pattern and mirror copies:** `solid.pattern.rectangular` and `solid.pattern.circular` take `bodies` as well as `features`, and name copies like `solid.mirror` does. `solid.pattern.circular {"bodies":["Groove end"],"axis":"Z","count":3}` keeps the original and makes the copies `Groove end (2)` and `Groove end (3)`. A name already taken is skipped: with `Groove end (2)` present, the copies are `Groove end (3)` and `Groove end (4)`. With `features`, the pattern makes a new `BodyN`, as in the `solid.mirror` row. Read the names from `created_bodies`. Mirroring a copy adds a suffix: `Groove end (2)` mirrored is `Groove end (2) (2)`. The pattern commands list no body-name parameter, so use `body.rename` for stable names. `body.rename {"bodies":["A","B","C"],"name":"Peg"}` renames several bodies in one step, numbered the same way: `Peg`, `Peg (2)`, `Peg (3)`, skipping a name already taken. There is no way yet to refer to every copy at once, for example in `solid.combine` (#8194).
- **Holes on a parametric bolt circle:**
  1. Cut one hole with `solid.cylinder {"diameter":6.6,"height":"T + 2","base":["bcd/2",0,-1],"operation":"cut","name":"BoltHole"}`.
  2. Repeat it with `solid.pattern.circular {"features":["BoltHole"],"axis":"Z","count":"n"}`.

  Both the radius and the count follow their parameters.
- **Parameter changes:** for one change, call `call_command parameters.change {"name":"L","expression":"120 mm"}`. For several, use one `batch` of `parameters.change` steps instead of one call each.
- **Primitive booleans:** a `solid.box` or `solid.cylinder` cut that touches curved faces of the target can fail with `the exact fallback ... takes planar faces only`. Use a sketch profile and an extrude cut instead, for example a slot sketch rather than a box plus 2 cylinders.

## Forms: freeform shapes

A Form is a control cage you sculpt into a smooth shape (a mouse, a bottle, a car body). Finish fits CAD surfaces to it and saves an editable Form feature. One Form is edited at a time, and the commands below act on it.

- **Start:** `form.prototype.create {"primitive":"box","dimensions":[60,36,24],"segments":[3,2,1]}` (`box`, `cylinder`, `quadball`, `sphere`, `pipe`, `face`, `torus`, `tube`). To sculpt a face of a solid in place, use `form.surface {"body":"Body1","face":0,"segments":[4,3]}`: Finish replaces that face in the solid. `form.prototype.detach_surface {}` then makes that grid an independent Form: its rim is free, the topology tools work, and Finish makes a new body.
- **Read:** `form.prototype.inspect {}` returns `points` (index to `[x,y,z]` mm) and `faces` (lists of point indices: quads on a plain cage; a deleted face is an empty list, and a refined face lists more than four points). Topology edits renumber points: inspect again and find points by their coordinates.
- **Shape:** `form.prototype.set_vertices {"vertices":[0,1],"positions":[[x,y,z],[x,y,z]]}` moves control points; one call can move them all. The surface follows smoothly, inside the cage. With symmetry on, move one side only: the partners follow.
- **Topology:** `form.prototype.topology {"tool":"extrude_faces","faces":[4],"displacement":[0,0,10]}`. Other tools: `extrude_edges` (free boundary `edges`), `delete_faces`, `fill_hole`, `bridge` (`vertices`: one point on each of two openings; `segments`: rows of faces across the gap; `blend` 0 to 1: how far the rings between the rows follow the faces' direction at both openings, 0 is straight; `offset`: turns the pairing by whole points; point counts may differ when both are even or both odd), `crease` (`edges`, `distance` as sharpness 0 to 10), `thicken` (`distance`: an open sheet becomes a solid) and `subdivide`. `form.prototype.insert_loop {"edge":[2,3],"fraction":0.3}` adds a whole edge loop. `form.prototype.insert_edge {"face":4,"axis":0}` splits one face only and makes the Form a refined Form, which some tools refuse.
- **Symmetry and freeze:** `form.prototype.make_symmetric {"axis":1,"keep":"positive"}` (0 YZ, 1 XZ, 2 XY). `form.prototype.freeze {"vertices":[20,21]}` keeps points where they are through later edits; a move of frozen points alone is refused.
- **Check, then Finish:** `form.prototype.validate {}` reports `stage`, `shape` (`solid` or `surface`) and `fit.sampled_deviation_mm` and changes nothing. `form.prototype.commit {"name":"Mouse"}` finishes; `operation` (`join`, `cut`, `intersect`) with `targets:["Body1"]` combines it with bodies. Leave `tolerance` out: Finish then uses the tolerance staged with `form.prototype.finish_options`, else the one a reopened Form was saved with, else the default, as the Finish button does. Passing one replaces a reopened Form's saved tolerance. A refusal that says `Try a CAD fit tolerance of at least …` names the value to stage or pass. `name` names the feature, not the body: the body takes the next free `BodyN` name, so rename it with `body.rename`. A refused Finish keeps the Form being edited: change it and commit again, or discard it with `form.prototype.close {}`.
- **Later:** `form.edit {"feature":2}` reopens a saved Form. `form.prototype.undo` and `form.prototype.redo` step through the edits made since it opened.

## Worked example: parametric plate with 4 counterbored holes (1 batch)

```json
{"commands":[
 {"command":"parameters.add","params":{"name":"L","expression":"80 mm"}},
 {"command":"parameters.add","params":{"name":"W","expression":"50 mm"}},
 {"command":"parameters.add","params":{"name":"T","expression":"6 mm"}},
 {"command":"parameters.add","params":{"name":"inset","expression":"8 mm"}},
 {"command":"sketch.create","params":{"plane":"XY","name":"PlateSketch"}},
 {"command":"sketch.draw.dimensioned","params":{"command":"sketch.rectangle.center","params":{"center":[0,0],"corner":[40,25]},"dimensions":{"width":"L","height":"W"}}},
 {"command":"sketch.finish","params":{}},
 {"command":"solid.extrude","params":{"distance":"T","name":"Plate"}},
 {"command":"solid.fillet","params":{"edges":[[40,25,3],[-40,25,3],[40,-25,3],[-40,-25,3]],"radius":5,"name":"Corners"}},
 {"command":"sketch.create","params":{"plane":"XY","name":"HolePts","offset":"T"}},
 {"command":"sketch.point","params":{"point":[32,17]}},
 {"command":"sketch.dimension","params":{"entities":["origin","p1"],"type":"horizontal","value":"L/2 - inset"}},
 {"command":"sketch.dimension","params":{"entities":["origin","p1"],"type":"vertical","value":"W/2 - inset"}},
 {"command":"sketch.finish","params":{}},
 {"command":"solid.hole","params":{"sketch":"HolePts","diameter":3.4,"type":"counterbore","cb_diameter":6.5,"cb_depth":3.3,"name":"Hole"}},
 {"command":"solid.pattern.rectangular","params":{"features":["Hole"],"dir1":[-1,0,0],"count1":2,"spacing1":"L - 2*inset","dir2":[0,-1,0],"count2":2,"spacing2":"W - 2*inset","name":"Holes"}}
]}
```

**Expected volume:**
- Plate: `L*W*T - 4*r²(1-π/4)*T`
- Each hole: `π*1.7²*(T-3.3) + π*3.25²*3.3`
- Total: 23335.2 mm³, with 22 faces.

After `set_parameter L=120` the volume is 35335.2 mm³, and the holes stay in the corners.

## Command scripts: the same commands from a shell

Without an MCP session, put the commands in a file and run it with `solidcraft-cli`. The file has a batch's shape, `{"commands":[{"command":ID,"params":{...}}]}`: the worked example above is a whole script.

```
solidcraft-cli eval plate.json                                  # build and measure, write nothing
solidcraft-cli run plate.json --out plate.step --save plate.sc  # build, then write the files
solidcraft-cli run --in plate.sc --param L=120 --out long.step  # the saved design at another value
solidcraft-cli commands --id solid.extrude                      # one command's parameters and schema
```

- **Check:** `eval` prints what `measure` returns. Compare `volume_mm3` and `faces` with your expected values before you write a file.
- **Export:** `--out FILE` exports after the last step, in the format of its extension (`.step`, `.stl`, `.3mf`, `.obj`); repeat it for several files. `--save FILE.sc` keeps the design with its parameters. The script needs no `file.export` step.
- **Failure:** a step that fails stops the run, names itself (`step 9 (solid.fillet): ...`) and writes nothing. Fix that step and run again.
- **Bodies:** a body is `Body1`, `Body2`, ... unless the feature that makes it gives `body_name`. A feature's `name` names the feature, not the body.
- **Other sizes:** change parameters on the saved design (`run --in plate.sc --param ...`). `--param` on the script itself replays every step with the new value, so a point written as coordinates (the fillet's `[40,25,3]`) no longer lies on its edge and the step fails.
- **Colour:** `appearance.assign {"bodies":["Body1"],"color":"#2f6fb4"}`. `pbr` is optional, needs `color` or `appearance`, and takes all three of `{"metallic":0,"roughness":0.5,"dielectric_ior":1.5}` or none.
- **Polylines:** `sketch.line {"points":[[0,0],[30,0],[30,10],[0,20]],"closed":true}` draws the whole outline in one step; `closed` joins the last point to the first.

## Reading `measure`

- **Tolerance:** analytic and measured volumes agree to well within 0.01% (a cylinder, and a segment of R 1000 mm over 20 degrees, agree to rounding on 0.67.1), so treat a gap of 0.01% or less as a match.
- **Face counts:** compare the logical `faces`, not the larger `kernel.faces`.
- **Reply types:** `set_parameter` returns `recomputed` as a number. A batch reply echoes every step.
- **Boolean warning:** a feature `warning` such as `Boolean retry: temporary coincident-face separation up to 2.050000e0 mm per face` means the kernel nudged faces that coincide. A join flush on a face, such as a cylinder joined onto the floor of a shelled box, or a tapered cut that starts on a face, does not log it. When the volume still matches your number the warning is harmless. When it does not, the retry may have left the geometry wrong, with no error. A standoff built as a joined cylinder with a cut pilot hole, patterned together, used to report `tool displacement` (moving a tool by about 2e-4 mm) and no longer does (0.67.1), and its volume agrees with the analytic growth; a boss with its hole as one ring profile (two concentric circles, extrude the ring) builds without a warning at every height tried (3 to 20 mm).

## Reply cost (0.8, plate example)

| Call | Size |
|---|---|
| `list_commands {}` | ~37 KB (defaults to compact id-only list; `compact: false` is ~1 MB — prefer `filter` on a distinctive word such as `"hole"` or `"slot"`). |
| `body_topology` | 25-45 KB |
| `inspect_design {}` | 12 KB, and it grows with the sketches |
| `inspect_design {"measure":false,"sketches":false}` | 4 KB for one part: parameters, timeline errors, bodies. About 65 B more per body (14 KB at 210 bodies) |
| `sketch.inspect` | 5 KB per small sketch |
| `parameters.list {"filter":"feature"}` | 3 KB |
| `measure {}` | about 0.9 KB per body: volume, bbox, COM, face/edge/vertex counts. On a large design, `call_command inspect.measure {"bodies":[...]}` measures only the listed bodies |
| `sketch.solve` | under 100 B: dof, status, profile count |
| `screenshot {"source":"model","width":480,"height":320}` | one small image. Without `source`, a bridged server returns the whole app window and ignores the size. |

## Errors

| Error text | Fix |
|---|---|
| `... is not available right now: no sketch is being edited` | Run `sketch.create` or `sketch.edit {sketch}` first, or name the sketch in the command's `sketch` parameter. |
| `unknown sketch entity 'p1'` | Use the ids from `created`. A circle's centre is `c1.center`. |
| `the corner must join exactly two lines` | The point is not a corner of exactly two lines (where more meet, construction lines are left out first). The message names any projected or construction lines it left out. Use the `{a, b}` form, or for a projected line `sketch.break_link` first. |
| `` `cs_diameter` must be a number or an expression `` | Countersinks need `cs_diameter` and `cs_angle`, even with `clearance`. |
| `unsupported dimension role for this creator` | Check the roles table above. |
| `<Feature> cannot be patterned or mirrored yet` | Pattern the original feature, for example one 2x2 rectangular pattern. |
| `<Sketch> is a sketch, which a mirror or pattern cannot copy` | Pick the features built from the sketch (its extrude), or mirror or pattern the curves inside the sketch with `sketch.mirror` or `sketch.pattern.*`. |
| `an edge is a point [x,y,z], {point} or {body, index}` | An edge pick contained an expression. Use plain numbers. |
| `boolean Cut: the operation failed ... planar faces only` | See "Primitive booleans" above. |

## Reusable tool designs

`solid.amalgam_tag {remove?, add?, new?, seat?, name?}` labels at least one body of
this design, with one role per body. Remove and Add require closed solids; mesh bodies
are refused. The optional seat is an Align frame (`{sketch, point|curve}` or a joint
origin); otherwise the design origin is used. A tag changes no geometry. Several named
tags can describe different tools in one design. Placement always cuts Remove before
joining Add. Tag edits are validated like creation.

`solid.amalgamate {path, configuration?, parameters?, tag?, seeds, remove_from?, add_to?, turns?, flip?, name?}`
embeds the tool's exact Remove and Add bodies at persistent seed frames. Each role
present requires targets; Remove always runs before Add. Saved joint origins take a
name or id as the whole seed and remain linked to that origin. Sketch points, circle
centres (including circular arcs), and inline joint origins between two faces work
anywhere in the design. Direct face centres, ordinary edges, ellipse centres and bare
points are refused.
The tool file is read when creating or redefining the feature, never by an ordinary
rebuild. New roles and Pattern/Mirror of the feature are refused for now.
A Remove body that cuts through a sheet metal target cuts its flat pattern too; a pocket that
does not run through the sheet is refused, as with Extrude. Add keeps its material on the body,
with Join's limits in the flat pattern. Unselected sheets are left alone.

Amalgamate also takes `parameters: {name: expression | number}` on top of its configuration
row, subject to the tool design's parameter rules. Values and embedded geometry are saved
per feature. `timeline.edit {feature, set: {parameters: {...}}}` reads the tool file again;
a missing or invalid file, one changed since the tool was placed, or another design at that path
refuses the edit atomically (place the tool again to use it). An ordinary rebuild stays frozen.
