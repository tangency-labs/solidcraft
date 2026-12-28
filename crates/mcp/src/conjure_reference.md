# SolidCraft Conjure Mode — Quick Command Reference

Units are millimetres and degrees (`Z` is up). Lengths accept expressions (`"L/2 - 5"`, `"1 in"`). Edge/face picks (`[x, y, z]`) must be plain numbers.

## Sketch Plane Axis Mapping

| `plane` | sketch `x` | sketch `y` | normal (`+distance`) |
|---|---|---|---|
| `"XY"` | `+X` | `+Y` | `+Z` |
| `"XZ"` | `+X` | **`-Z`** | `+Y` |
| `"YZ"` | `+Y` | `+Z` | `+X` |
| `{"origin":[x,y,z],"x_dir":[...],"y_dir":[...]}` | `x_dir` | `y_dir` | `x_dir × y_dir` |

Use `offset` on `sketch.create` to place a sketch parallel to an origin plane (`{"plane":"XY","offset":20}`). Watch the **`-Z`** y-axis on `"XZ"`: height `z` is sketch `y = -z`.

## Core Conjure Tools

| Tool | Purpose |
|---|---|
| `conjure_mode {}` | Switch the active MCP session into Conjure mode in memory (or pass `{"enable":false}` to exit) |
| `find_commands {"query":"..."}` | Search SolidCraft commands and see exact parameter signatures |
| `call_command {"id":"...","params":{...}}` | Run one command with schema validation, auto `delta`, auto-rollback, and auto iso screenshot |
| `batch {"commands":[...]}` | Run a cohesive step sequence (e.g. sketch + extrude) atomically with auto `delta` and screenshot |
| `capture_views {"views":["top","front","right","iso"]}` | Multi-view orthographic + iso PNG capture in one call |
| `cross_section {"plane":"XZ","at":0}` | Non-destructive hatched cut-open render looking perpendicular to the cut plane |
| `compare_picture {"reference":"...","view":"front"}` | Red/blue silhouette overlay against a reference image + mm edge deviations at 9 stations |
| `measure {}` | Exact body count, volume, area, COM, bbox, face/edge counts, `closed` |
| `body_topology {"body":"Body1","faces":"cylinders"}` | Merged cylinders (`radius`, `origin`, `axis`, `extent`, `names`) or filtered faces (`face_normal`) / edges (`edges: {min_length, max_length}`) |
| `checkpoint {"name":"..."}` / `restore_checkpoint {"name":"..."}` | Named instant bookmarks backed by SolidCraft engine checkpoints |
| `undo {}` / `redo {}` | Step backward or forward with auto screenshot + `delta` |
| `open {"path":"..."}` | Open a `.sc` or `.step` file directly |
| `finalize_part {"path":"output.step","canonical_pose":true}` | Validate single closed solid + timeline, optionally pose canonically, export STEP, and verify round-trip in a fresh session |

## High-Frequency Engine Commands

### Base Solids & Primitives
- `solid.box`: `{"length":60,"width":40,"height":10,"center":[0,0,5],"operation":"new","body_name":"Body1"}` (or `"corner":[0,0,0]`, `"operation":"join"|"cut"`)
- `solid.cylinder`: `{"diameter":20,"height":30,"base":[0,0,0],"axis":[0,0,1],"operation":"new"|"join"|"cut"}`
- `solid.cone`: `{"radius":15,"top_radius":8,"height":20,"base":[0,0,0],"operation":"new"|"join"|"cut"}`
- `solid.sphere`: `{"radius":10,"center":[0,0,10],"operation":"new"|"join"|"cut"}`

### Sketch + Extrude / Revolve / Loft / Sweep
- Start sketch: `sketch.create {"plane":"XY","offset":0,"name":"BaseSketch"}`
- Draw closed polygon/polyline: `sketch.line {"points":[[0,0],[40,0],[40,20],[15,20],[15,35],[0,35]],"closed":true}`
- Rectangle: `sketch.rectangle.two_point {"p0":[0,0],"p1":[40,20]}` or `sketch.rectangle.center {"center":[0,0],"corner":[20,10]}`
- Circle: `sketch.circle.center {"center":[10,10],"radius":5}`
- Arc: `sketch.arc.three_point` or `sketch.arc.center_point` (check exact fields via `find_commands {"query":"sketch.arc"}`)
- Slot: `sketch.slot.overall {"p0":[-15,0],"p1":[15,0],"width":8}` or `sketch.slot.center_to_center`
- Finish sketch: `sketch.finish {}`
- Extrude: `solid.extrude {"distance":15,"operation":"new"|"join"|"cut","direction":"positive"|"negative"|"symmetric","through_all":false}`
- Revolve: `solid.revolve` (find exact fields with `find_commands {"query":"revolve"}`)
- Sweep / Loft: `solid.sweep`, `solid.loft`

### Holes, Cuts, Fillets, Chamfers, Shell, Patterns, Booleans
- `solid.hole`: `{"position":[10,10,10],"diameter":6.5,"depth":15}` (omit `depth` for through-all; `type`: `"simple"|"counterbore"|"countersink"`, `cb_diameter`, `cb_depth`, `cs_diameter`, `cs_angle`, `direction`)
- `solid.fillet`: `{"edges":[[x,y,z]],"radius":2,"body":"Body1"}` (one edge midpoint picks the whole tangent chain)
- `solid.chamfer`: `{"edges":[[x,y,z]],"distance":1.5,"body":"Body1"}`
- `solid.shell`: `{"faces":[[x,y,z]],"thickness":2.5}` (or face names like `["F1:+z"]` from `body_topology`)
- `solid.pattern.rectangular`: `{"features":["Hole1"],"dir1":[1,0,0],"count1":3,"spacing1":20}`
- `solid.pattern.circular`: `{"features":["Hole1"],"axis":"Z","count":6,"angle":360}`
- `solid.mirror`: `{"features":["Boss1"],"plane":"YZ"}` (or `"bodies":["Body1"],"combine":true`)
- `solid.combine`: `{"target":"Body1","tools":["Body2"],"operation":"join"|"cut"|"intersect"}`

### Direct Editing on Imported STEP Solids
- `solid.offset_face`: offset planar/cylindrical faces by distance (check signature via `find_commands {"query":"offset_face"}`)
- `solid.press_pull`: push/pull a planar face `[x,y,z]` by `distance` (positive adds, negative cuts)
- `face.delete`: heal-delete a hole, boss, fillet, or pocket face set
- `solid.move`: translate/rotate/matrix-transform bodies

### Exact Inspection Commands
- `inspect.holes {}`: lists every cylindrical bore with center, axis, diameter, depth, through vs blind, counterbore, countersink
- `inspect.thickness {}`: wall thickness distribution and minimum thickness locations
- `inspect.interference {}`: body overlap check
- `inspect.clearance {}`: minimum distance between bodies
- `sketch.solve {}` / `sketch.inspect {}`: verify sketch DOF and closed profiles before extruding
