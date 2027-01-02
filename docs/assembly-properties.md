# Assembly physical properties

The Browser's component **Properties** action measures the selected assembly placement,
including its nested components. Select the root design to measure every instance in the
assembly. **Inspect → Measure → Properties** opens the same window for the one selected
placement, or else for the active component. The window shows material-aware mass, volume,
surface area, center of mass, first moments, the moment of inertia and the world bounding box.
Pending occurrence moves are included without capturing them. While the window is open, the
view marks the center of mass with its principal axes, each named at its tip as the window
lists it ("Principal axis 1") and drawn in a colour of its own, never the X, Y and Z ones. **Copy matrix**, under the tensor, puts it on the clipboard: three lines of
tab-separated values at full precision, in the units shown, ready to paste into a spreadsheet
or code. The window for the whole design is titled just **Properties**; one opened on a
component, placement or bodies carries its name. Bodies the kernel could not measure, which
every total leaves out, are named under the totals with the measurement's warnings; the bodies
whose inertia is unknown (a mesh body whose mesh does not close, or a body whose exact
integration failed), which leave the moment of inertia unknown, are named under it.

**About**, first under **Moment of inertia**, takes the values about the center of mass, or about an
edge, a round face, an axis or a point picked in the view, as `about` below does. What was picked
is marked in the view and kept while the window is open, not in the design.

While the window is open it follows the selection: selecting another component placement shows
that placement, and selecting bodies shows theirs, so two parts are compared without reopening
it. Selecting nothing, or a face, an edge or a sketch, leaves the window as it is.

With several component placements selected in the Browser the window measures them together:
it is titled by their count, the figures are their totals, and **Placements** lists each one
with its mass and volume. Position and Rotation are left out, being one placement's. A
selection that holds a placement and another inside it is not measured (its bodies would count
twice), and the window stays as it was.

The same measurements are available through commands:

```json
{"command":"component.properties","params":{"component":"Bracket"}}
{"command":"component.properties","params":{"component":"root"}}
{"command":"component.properties","params":{"component":"Subassembly","descendants":false}}
{"command":"occurrence.properties","params":{"occurrence":"Bracket:2"}}
{"command":"component.properties","params":{"component":"root","about":[0,0,0]}}
```

`component.properties` defaults to the active component and measures its first placement.
`occurrence.properties` measures the chosen instance. A nested occurrence can appear beneath
several instances of its parent; supply `path` (the complete list of occurrence ids from the
root) to choose one of those placements. An ambiguous occurrence without a path returns an
error. Both commands accept `descendants: false` to measure only directly owned bodies.

`occurrence.properties` takes `with`, a list of other placements (each a path of occurrence ids
from the root) measured together with the one asked for: `bodies` and `total` then cover them
all, and `placements` has a row for each, the one asked for first, with its `occurrence`,
`path`, `name`, `body_count`, `mass_g`, `volume_mm3` and `area_mm2`. A placement listed twice
counts once; one inside another of them is refused.

```json
{"command":"occurrence.properties","params":{"occurrence":5,"with":[[8],[11]]}}
```

`occurrence.properties` also says where the instance sits, as `placement`: `in_parent` (its own
placement in the component it is placed in) and `world` (every placement above it applied),
pending moves included. Each has `position` (mm), `axis` and `angle_deg` (the turn from the
frame's axes; no turn is 0° about +Z) and `matrix`, three rows of four with the translation in
the last column. `occurrence.move` takes that matrix back as `to_matrix`: with `space: "local"`
the `in_parent` one, with `space: "world"` the `world` one. In the Properties window of a
placement the same numbers are the **Position** and **Rotation** rows, with **Frame** choosing
between **In parent** and **World**.

A placement inside the one measured that counts as a reference in the bill of materials (its
occurrence's `bom_type`, else its component's: a fixture shown for context) adds nothing, nor
does anything inside it: its bodies are not in `bodies`, the totals or `placement_count`. The
placement measured counts whatever its type, so a reference fixture's own Properties still
measure it, as a component's own bill of materials lists what it holds.

Results contain a `bodies` list and a `total` object. Each body's entry identifies the original
body name, owning component and occurrence path. Physical material density is resolved from
that original body, so copies keep their material and mass. Values use millimetres, square
millimetres, cubic millimetres and grams; coordinates use the world frame.

Mass and center of mass account for each body's density. Volume and area are summed over the
placed bodies measured, including overlapping bodies and repeated instances. Measurements use the
kernel's tessellation-based body measurement. An empty component reports zero totals and
null center of mass and bounding box. A body the kernel cannot measure (a degenerate or
zero-volume import) is left out of every figure (volume, mass, area, center of mass, bounding
box and counts) and of `bodies`, and named in `unmeasured_bodies` and in `warnings`, so the
others still add up; a failed perforation correction still returns an error instead of an
uncorrected total. When a closed body's inertia is unknown, `total.inertia_g_mm2`
stays null and `total.partial_inertia_g_mm2` gives the tensor of the other closed bodies about
the same center of mass (that of all the closed bodies), with `total.inertia_omitted_bodies`
naming the rest. These commands leave geometry, pending placements and undo history unchanged.

Sheet-metal perforation fields contribute their physical holes to volume, mass, surface area
and center of mass even though they do not cut the B-rep. Hole centers follow the panels when
folded or unfolded and follow each occurrence's placement. Measure and component/occurrence
Properties use the same correction. Bounding boxes and B-rep topology still describe the
uncut body. A failed perforation calculation returns an error rather than an uncorrected total.
The inertia tensor also removes each analytic hole cylinder, including its offset from the
sheet's center of mass.
Measuring a perforated sheet after scaling or shearing its metadata is not supported and
returns an error. Rigid and mirrored placements preserve the analytic hole dimensions.
A sheet linked from its design (Insert Design, Extract to File) weighs what it weighs there:
the link carries what the holes take off each body (their volume, area, centroid and inertia,
in the linked Import's `link_holes`), the same correction takes it off, and Update Links
follows the design. A Move, Align or body transfer of the linked body carries it along; a
feature that changes the body's shape otherwise drops it, with a warning. An assembly saved before
this keeps weighing the plate without its holes taken off until Update Links.

## Moment of inertia

Each closed body's entry has `inertia_g_mm2`: its inertia tensor about its own center of mass,
in world axes, in g·mm². The `total` object has:

- `first_moment_g_mm`: the first moments of mass, Σ m·c (the total mass times the center of
  mass).
- `inertia_g_mm2`: the inertia tensor about the total center of mass, in world axes. Each body's
  own tensor is moved there with the parallel-axis theorem.
- `principal_moments_g_mm2` (smallest first) and `principal_axes` (unit vectors, one per
  moment). The first two axes point along the world axis each is nearest to; the third is the
  first × the second, so the three make a right-handed frame. Moments within 0.1% of the largest
  count as equal, as a round body's two equal moments do. Their axes are then the world axes
  nearest the plane they share.
- `inertia_about`, only when the command has `about` (see below): the inertia about a point or an
  axis you name.

`about` takes a point or an axis:

- `[x, y, z]` (mm, world), or `{"point": …}` with a vertex (`{"vertex": [x, y, z]}`) or a
  construction point's name. The reply is `{point, inertia_g_mm2}`: the whole tensor about that
  point, in world axes.
- `{"axis": …}` with a straight or circular edge (`{"edge": [x, y, z]}`, a point on it), a
  cylinder, cone or torus face (`{"face": [x, y, z]}`), `X`, `Y`, `Z`, a construction axis's name,
  a sketch line (`{"sketch", "curve"}`) or `{"origin", "dir"}`. The reply is
  `{axis: {origin, direction}, moment_g_mm2, radius_of_gyration_mm}`: one moment, about that
  line, the same whichever way it points, and the distance from the line at which the whole mass
  would have it, √(moment / mass).

A 40 × 20 × 10 mm block of 10.32 g with a corner at the origin, about its bottom edge along X
(m (20² + 10²) / 3):

```json
{"component": "Block", "about": {"axis": {"edge": [20, 0, 0]}}}
```

The reply has it in `total`, beside the other totals (left out here, and the radius is rounded):

```json
{"total": {"inertia_about": {"axis": {"origin": [0, 0, 0], "direction": [1, 0, 0]}, "moment_g_mm2": 1720.0, "radius_of_gyration_mm": 12.91}}}
```

A picked point is in world coordinates, where the design has the part; an exploded view does not
move it. Of a part placed several times, the pick is on the placement it touches. Where two of
them touch, `"body"` beside the pick, with the body's name as the view shows it (`Block
(Block:2)`), says which. When a placement is deleted, another one can get its bodies' names;
`"path"` beside the pick, the placement's occurrence ids from the top of the design (`[5]`, or
`[2, 7]` inside an assembly), stays its own. A saved pick (`{"type", "at", "name"}`) with it follows
the placement as it is moved and as the part changes size. A sketch line or construction geometry
of the part measured is the one of the placement measured; of any other part it is where the
view draws it. A 3D sketch line that an older design keeps in world coordinates stays there for
every placement. A pick that finds no edge, face or vertex, or an edge with no axis, is
refused with the reason and gives no value. While `total.inertia_g_mm2` is null, so are the values
in `total.inertia_about`: `inertia_g_mm2` about a point, `moment_g_mm2` and
`radius_of_gyration_mm` about an axis. The point or the axis is still there.
`total.inertia_omitted_bodies` names the closed bodies whose inertia is unknown. It is left out
when there are none, as for a part that has open bodies only.

The tensor is the matrix that turns an angular velocity into angular momentum. Its diagonal holds
the moments of inertia (Ixx = ∫ (y² + z²) dm …), and the off-diagonal terms are the negated
products of inertia (Ixy = −∫ x y dm …), the convention URDF and most dynamics libraries take. For
kg·m², divide by 10⁹.

The tensor of a body the kernel integrates is worked out on its exact surfaces, in the same pass
as its volume and center of mass, so a round body's moments are as accurate as its volume. A mesh
body (an imported STL, say) has its tensor summed instead over the tetrahedra its welded mesh's
triangles make with one of the mesh's own vertices, scaled to the body's measured mass so it agrees
with the mass and center of mass shown; planar mesh bodies are exact. Either way a body far from
the origin keeps its digits. URDF, MJCF and articulated SDF export use this measurement for
each link. A single-link dynamic SDF uses its exported mesh. Each body is measured once,
however many times the assembly places it. Each placement turns its tensor. A closed body whose inertia is unknown (a
mesh body whose mesh does not close, or a body whose exact integration failed, which a warning
names) has `inertia_g_mm2: null`, and so does the total. Open bodies have no volume, so they have no tensor either, and the total leaves them
out.

## Per occurrence and per rigid group

`assembly.mass_properties` (no parameters) gives what a dynamics solver needs of each moving
part, measured as above, in kg, mm and kg·mm²:

```json
{"command":"assembly.mass_properties","params":{}}
```

- `occurrences`: the design's own bodies (`occurrence: 0`) and then every occurrence, each with
  its `frame` (origin and unit axes in world coordinates), its own bodies (material, density,
  volume and mass), and `mass`: its bodies' total `mass_kg`, `center_of_mass_mm` (world) and
  `center_of_mass_local_mm` (in its frame), and the tensor about that centre in world axes
  (`inertia_world_kg_mm2`) and in its frame's axes (`inertia_local_kg_mm2`). Only the bodies the
  occurrence's component owns count, not those of occurrences nested in it.
- `groups`: occurrences that move as one body, each with the occurrences it holds, the same
  `mass` totals (combined with the parallel-axis theorem) in the frame of its lowest
  occurrence (`frame_occurrence`; 0 is the world), and `fixed` when it holds the design itself
  or a grounded occurrence. An unsuppressed rigid joint (Rigid Group makes them) puts its two
  occurrences in one group, and a nested occurrence that no joint places goes with the
  occurrence it sits in, since the joint solver leaves it where its parent puts it.
- When a closed body's inertia is unknown (a mesh body whose mesh does not close, or an exact
  integration that failed), the tensor of its
  occurrence (and of the group holding it) stays `null`, as it always was. The reply then adds
  `inertia_omitted_bodies` (the bodies' names) on the occurrence or group, and
  `mass.partial_inertia_world_kg_mm2` / `mass.partial_inertia_local_kg_mm2`: the tensor of the
  bodies whose inertia is known, in the same axes and units, about the same point as the full
  tensor (`center_of_mass_mm`, the centre of all the closed bodies, the omitted ones included).
  The full tensor is that one plus the omitted bodies' terms about the same point. It is a
  partial value, never a substitute for `inertia_*`; nothing is added when every body has one.
- `warnings`: open bodies (no mass), closed bodies whose inertia is unknown (`inertia_*: null`),
  scaled placements (no tensor in their own axes) and subassemblies placed more than once (the
  occurrences inside them are listed at the first placement, where joints place them).

A body without a material assignment has the default material's density, as Properties shows.
Pending occurrence moves count. Rust callers get the same numbers, typed, from
`Session::mass_properties()`.
