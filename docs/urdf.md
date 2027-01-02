# URDF export

A design with components and joints exports as a robot description in URDF (Unified Robot
Description Format), the format ROS, Gazebo, Isaac Sim, PyBullet and MuJoCo read. Each part
becomes a link with its mesh, mass and inertia. Each joint becomes a URDF joint, or a short
chain of them, that moves the parts the way SolidCraft does.

- **Desktop:** **File → Export URDF…** goes straight to the save picker and writes the URDF older
  versions wrote. **Export URDF with Options** (`file.export_urdf_options`, from command search) asks for the
  options below first. Its dialog remembers **Couple motion links** and **Write meshes where the
  prefix points** for the next export; both are off by default.
- **Commands:** `file.export {"path": "robot.urdf"}` (or `"format": "urdf"`)
- **MCP:** the `export` tool with a `.urdf` path or `format: "urdf"`
- **CLI:** `solidcraft-cli run script.json --out robot.urdf`

URDF always exports the whole assembly, so `bodies` is refused.

## Files

The export writes binary STLs in metres, next to `robot.urdf`. `mesh_prefix` goes before each
name in the URDF; with `place_meshes` the files are also written where it points (see
[Parameters](#parameters)):

- `robot-<component>.stl` holds all of the component's bodies, as drawn. The root component's
  bodies go in `robot-base.stl`. When every body collides as drawn (`mesh`), this file is also
  the collision mesh.
- `robot-<component>-collision.stl` holds the bodies that collide as their mesh, written
  separately whenever the component's collision is not the same as its drawing: some bodies
  are open surfaces, or other bodies have another collision shape (a box, cylinder, sphere or
  none).
- With `images: true`, `robot-<component>-<decal>.dae` and `robot-<component>-<decal>.png` (or
  `.jpg`) appear for each shown picture of the component: a COLLADA mesh with texture
  coordinates, and the decal's image beside it. See [Decals](#decals).

Every path is checked before anything is written, including against the folders an agent may
use (`allow_paths`). On Linux, a sandboxed save picker can give SolidCraft access to just the
`.urdf` file. If the export needs to put meshes beside that file, it refuses before writing
anything. Save in Documents or give SolidCraft access to the export folder. The meshes are
written first and the `.urdf` last. If a write fails part way, the error names the files already
written and the one that failed.

## Parameters

| Parameter | Default | Meaning |
|---|---|---|
| `mesh_prefix` | none | Put before each mesh file name, and with `place_meshes` where the meshes are written (see below). Leave it empty for loaders that resolve against the URDF's folder (Isaac Sim, PyBullet, MuJoCo, yourdfpy). RViz and other ROS tools need `package://<pkg>/meshes/` or an absolute folder. |
| `effort` | 1000 | Effort limit for joint values with none saved, in N (sliding) or N m (turning). |
| `velocity` | 10 | Velocity limit for joint values with none saved, in m/s or rad/s. |
| `images` | false | Also write each picture shown on the model as a textured visual; see [Decals](#decals). |
| `mimic` | false | Write `<mimic>` for motion links. `false` leaves each joint free, as older versions did. The desktop dialog's **Couple motion links** (`urdf_mimic`). |
| `place_meshes` | false | Write the meshes where `mesh_prefix` points, making the folder. `false` writes them next to the URDF whatever the prefix says, as older versions did; copy them where the prefix points yourself. The desktop dialog's **Write meshes where the prefix points** (`urdf_place_meshes`). |
| `expand_linked` | false | Expand linked sub-assemblies: read each linked child `.sc` document and put its links, joints, motion limits, motion links, joint dynamics and mass overrides in the tree; see [Linked sub-assemblies](#linked-sub-assemblies). `false` keeps a linked component as one block, as older versions did. |
| `pose` | current | `current` or `reference` (every joint at its zero, moved into its limits, motion links applied). Accepted for all three robot formats; a URDF always puts its joint origins at zero, so it makes no difference here (it matters for [MJCF](mjcf.md) and [SDF](sdf.md)). |
| `quality` | standard | How closely the link meshes follow curved faces, as for an STL export: a chord tolerance of 2e-4 (`standard`), 5e-5 (`fine`) or 1e-5 (`finest`) of each body's size. |
| `chord` | none | Instead of `quality`: one chord tolerance for every body, in mm, from 0.001 to 1000. A coarser chord gives fewer triangles: a Ø3 × 14 mm screw with a Ø5.5 mm head gets about 1 000 triangles at `chord: 0.05`, instead of about 15 000 at `standard`. MuJoCo refuses an STL of more than 200 000 triangles. |

URDF requires `effort` and `velocity` on every moving joint. A joint's own values come first, then
these parameters, then the defaults, with a warning naming the joints that used them. A value that
is not a positive number is refused.

With `place_meshes: true` the meshes go where the URDF says they are, and a missing folder is
created:

| `mesh_prefix` | Written to |
|---|---|
| `meshes/` | `meshes/` next to the URDF |
| `../meshes/` | `meshes/` beside the URDF's folder |
| `v1_` | Next to the URDF, with names starting `v1_` |
| `package://robot/meshes/` | `robot/meshes/` when the URDF is in `robot/` or `robot/urdf/`, otherwise `meshes/` next to the URDF |
| `file:///opt/robot/meshes/` | That folder (`%20` and the like are decoded; `file:///C:/robot/meshes/` is `C:/robot/meshes/` on Windows) |
| `https://…` | Next to the URDF, with a warning: copy them there yourself |

## Joint dynamics

`joint.dynamics {joint, index?, effort?, velocity?, damping?, friction?, armature?, drive_stiffness?,
drive_damping?, drive_target?}` saves what a simulator reads for one joint value, in the design, in
SI units: effort in N or N m, velocity in m/s or rad/s, damping in N s/m or N m s/rad, friction in N
or N m, armature (a motor's rotor inertia seen at the joint) in kg or kg m², and a position drive's
stiffness (N/m or N m/rad), damping and target (m or rad), its output limited by the effort. URDF
has no armature or drive: MJCF writes the armature, OpenUSD physics both. Edit Joint shows effort,
velocity, damping and friction under **Dynamics**. Set the armature and the drive with
`joint.dynamics`; Edit Joint keeps those values. `joint.list` reports all of them.
The joint solver does not use them. `damping` and `friction` are written as `<dynamics>` only where
set. In a chain, each step uses the values of the joint value it follows.

## Links

- **`base_link`** holds the root component's bodies and stays fixed in the world. Every
  grounded occurrence hangs on it by a `fixed` joint at its current place.
- **One link per placement of a component.** A component placed once gives its name to the
  link (`Gripper`). One placed several times gives the occurrence names (`Finger:1` becomes
  `Finger_1`).
- **Names** use only `A-Z a-z 0-9 _` (mesh files also keep `-`). Links, joints and files share
  one set of names, because Gazebo refuses a link and a joint with the same name. A name
  already taken gets `_2`, `_3` and so on. Joint names are taken first, so a joint keeps the
  name you gave it. Mesh file names are compared without case, since Windows and macOS ignore
  it.
- **Mass and inertia** use the measured volume, centroid and material density of each solid.
  For a solid with exact surfaces, the kernel integrates inertia about the centre of mass.
  Mesh bodies and bodies whose kernel supplies no inertia integral use their welded mesh.
  Bodies in the same link combine with the parallel-axis theorem (kg, mm and kg m²).
  The `quality` and `chord` settings only change the exported meshes.
- **Mass override:** `component.physical_override {component, mass?, com?, inertia?}` replaces the
  values of a component's own bodies, for a bought motor modelled as a solid block. With only `mass`,
  the centre of mass stays and the inertia is scaled. Nested components are links of their own and keep
  theirs. The root design can't take one: move those bodies into a component. Properties and the bill
  of materials keep showing the mass worked out from the bodies. An opposite-hand part of Mirror gets
  the same mass, with the centre of mass and the inertia mirrored. A linked design that keeps its
  components brings their overrides, and Update Links follows them until
  `component.physical_override` sets the component in the assembly. One linked as a single component
  has no place for the override of a component inside it.
- **A body's own mass:** `body.mass {body, mass}` (kg) makes one body weigh that instead of its volume
  times its material's density, here and in properties, the bill of materials, the joint tools and the
  MJCF, SDF and OpenUSD exports: its centre of mass stays its shape's and its inertia scales with it,
  and it keeps its material and look. `mass: null` takes it off; `include: false` leaves a body out of
  the mass altogether (a drawn cable). A linked design's bodies come with the masses given there, and
  Update Links follows them until `body.mass` sets the body in the assembly.
- **Open surfaces** are drawn but add no mass or collision, with a warning naming them.
- **A link with no mass** (only surfaces, no bodies, or a chain's in-between link) gets a token
  mass of 1e-6 kg and inertia of 1e-12 kg m², because Gazebo drops massless links and breaks
  the chain there.
- **Colour:** the first body's colour, as the visual's material.

## Decals

A decal is an image on a face of a part, such as a label, a logo or an ArUco marker. With
`images: true` (off by default, so an export made the usual way writes what it always has), each
shown image, placed with **Insert → Decal** or **Insert → Canvas**, becomes one more `<visual>` of
every link its component gives, at the same origin as the link's own mesh. Its mesh is a COLLADA file (`.dae`) that names the image as its material's
texture, so Gazebo (Classic and Sim), RViz and other COLLADA readers draw the image where
SolidCraft shows it.

- The image covers the decal's rectangle as SolidCraft shows it, mirrored when the decal is.
  A decal anchored to sketch points (`canvas.frame_sketch`) is written where its sketch puts it.
- The quad is written on both sides, 0.2 mm off the face each way, so the face never hides it
  (also for a 24-bit depth buffer seen from 10 m) and one side faces out whichever way the face
  points.
- The material is opaque: COLLADA readers disagree on what a `<transparency>` of 1 means, and one
  that takes it for a clear surface hid the whole image. A clear pixel of a PNG shows the colour
  it holds. A decal made partly transparent in SolidCraft (`opacity` below 1) is written opaque,
  with a warning.
- The image file is written as it is: a PNG stays a PNG, a JPEG becomes `.jpg`. An SVG decal is
  already a PNG in the design.
- Every shown image is written, canvas or decal: hide an image you traced from (`canvas.edit
  {visible: false}`, or Show/Hide on it) to keep it out. An image whose data is damaged, or
  whose component is placed nowhere, is left out with a warning.

## Frames

A named joint origin marked as a frame (`joint.origin {..., export_frame: true}`, `joint.origin_frame`, or
**Export as a robot frame** in the Joint Origin dialog) becomes an empty link named after it, on a
`fixed` joint to its part's link: a tool tip, a camera or a mount point. It has no mass, because a
`fixed` joint needs none. An origin that no longer resolves is skipped with a warning. On a component
placed several times, the frame appears on the first placement.

## Joints

| SolidCraft joint | URDF |
|---|---|
| Rigid | `fixed` |
| Revolute | `revolute` about z with limits, or `continuous` without |
| Slider | `prismatic` along z |
| Cylindrical | `revolute` z, then `prismatic` z |
| Pin-slot | `prismatic` x, then `revolute` z |
| Planar | `prismatic` x, `prismatic` y, then `revolute` z |
| Ball | `revolute` z, `revolute` y, then `revolute` z |
| Parallel | `prismatic` x, y and z, then `revolute` z |
| Perpendicular, angle, point on plane, point on line, line on plane | `fixed` where it is, with a warning: their turns follow a fixed tilt or offset, which a URDF chain can't hold |

- **Chains:** a joint with several values becomes one URDF joint per value. Between them sit
  links named `<joint>_link1`, `<joint>_link2`. The steps before the last are named
  `<joint>_dof1`, `<joint>_dof2`, and the last one keeps the joint's name.
- **Values:** each URDF joint value equals the SolidCraft value it comes from: the same angle
  (in radians) or distance (in metres). This holds whichever side of the joint is nearer the
  base. When the tree reaches a joint from its B side, the chain runs backwards with its axes
  reversed, so the values still match.
- **Limits** are written as `lower <= upper` in radians or metres. A sliding step without a
  limit gets ±1000 m, since URDF requires one, with a warning.
- **Motion links** (gears, racks, screws and plain links) are written, with `mimic: true`, as `<mimic>` on the driven
  joint, converted to metres and radians. A chain of links is composed down to its first driver,
  since many tools accept only a mimic of a joint that is not one itself. A warning names a driven
  joint left free: a cam (not linear), a cycle, or a driver that is not in the URDF. A driver whose
  range can exceed the driven joint's limit also gets a warning.

The URDF is written at the design's current joint values, with every part where it is shown,
including moves not captured yet. The exception is a part the joints place: it exports where its
joints put it, since they put it back as soon as one moves, and a warning says so. Moving a joint in a simulator puts
the parts the joint solver places where SolidCraft's **Drive Joints** would.

## The tree

URDF is a tree hanging from `base_link`. The export builds it the way the joint solver walks
the assembly.

1. From `base_link` and the grounded occurrences, it follows the joints outwards.
2. A group of parts joined to each other but to nothing grounded is fixed where it is by the
   A side of its first joint, which is the hold the solver itself gives such a group. A warning
   says the part is not grounded.
3. A part no joint reaches is fixed where it is. A nested one hangs on its parent part, so it
   moves with it, as in SolidCraft. A top-level one hangs on `base_link`, with a warning.
4. A joint that would close a loop is left out, with a warning, since a tree cannot hold it.
5. A joint whose snap points no longer resolve (for example, the face it was on is gone) is
   left out, with a warning naming it.

When a component is placed several times, what is nested in it appears in each placement. In
the URDF the first placement is the one its joints move; the others are copies fixed in their
parent at their current pose, with a warning when the copied part has a joint. (In SolidCraft
the copies move together, which a URDF could only express with `<mimic>`.) The export stops copying past
64 levels or 100 000 placements, with a warning.

## Collision shapes

`body.collision {body | component, shape}` saves what a body looks like to a simulator, or use
**Collision Shape** in its menu:

| Shape | Written as |
|---|---|
| `auto` | The body's full mesh, as `mesh` (the default) |
| `mesh` | The body's full mesh. A component whose bodies are all this shares its visual STL |
| `box` | A `<box>`: the body's bounding box |
| `cylinder` | A `<cylinder>` in the bounding box, along whichever side gives the smallest one, as wide as the larger of the other two sides |
| `sphere` | A `<sphere>` at the bounding box's centre, as wide as its largest side |
| `none` | No `<collision>`: a screw, a cosmetic part |

The bounding box is the kernel's exact one, in the part's frame. An open surface collides only with a
shape that gives it a volume. It still adds no mass.

A linked design's solid bodies come with the shapes set there, and Update Links follows them until
`body.collision` sets the body in the assembly. Its mesh bodies come without theirs.

## Linked sub-assemblies

A component linked to another document (`component.insert_design`) is one block by default. With
`expand_linked: true` the export reads the child document through the same linked-document loader
and folder scope as the rest of the app, and puts the child's links and joints in the tree. The
child is joined to the placement link by a fixed joint, and every child element is named
`<occurrence_path>/<name>`. An occurrence's name carries its number, so the path of a component
`Arm` placed once is `Arm:1`, and its joint `Shoulder` is `Arm:1/Shoulder`, written
`Arm_1_Shoulder`; one level deeper it is `Arm:1/Tool:1/J0`, written `Arm_1_Tool_1_J0`. The
placement's own link keeps the component's name (`Arm`). Names are sanitized for the format (every
character but letters, digits and `_` becomes `_`) and kept unique, so two names that sanitize
alike get a numbered suffix (`_2`). The child's motion limits, motion links
(`<mimic>`), `joint.dynamics` and `component.physical_override` mass, centre of mass and inertia
come with it. The parent component's own override is ignored, with a warning, when it is expanded.

A child that is missing, outside the folder scope, links back to a document already in the chain,
nests deeper than 8 levels, or comes after the first 64 linked designs (or the first 4096
placements of them) stays one welded block, with a warning and its reason in the report. A child
whose design holds a single part has no sub-assembly to expand and stays one block too.

A link that keeps its design's components (a linked subassembly, `structure: true` on
`component.insert_design`) already has them in the design, with the joints of its flexible
occurrences: the export takes them as the design holds them and does not read the child again,
with a warning when `expand_linked` is on. A flexible occurrence's joints are written between its
own copies of the occurrences inside it, in its pose, as moving joints. The robot has links for
a subassembly's first placement only: a further placement of it, and a flexible unit inside a
subassembly that is placed more than once, is held as a fixed copy of the first, and the joints
on such a copy are skipped, each with the reason "it is on a flexible copy of a further
placement". A rigid occurrence is written with its parts fixed on its own link, as the design
moves it as one.

The reply carries a `report`:

| Field | Meaning |
|---|---|
| `expanded` | Each joint written: `name`, `joint`, `occurrence_path`, `kind` |
| `skipped` | Each joint not written, with its `reason` (loop closure, suppressed, ...) |
| `welded` | Each component fixed to its parent, with the `reason` |

Without `expand_linked` the file is byte for byte what older versions wrote. The reply carries
`report` only when `expand_linked` or `pose` is given (with `false` or `current` too); a plain
export replies as it always did. A relation with no joint in a robot file is written fixed and is
listed as skipped, not as expanded.

## Warnings about implausible values

The export still writes the file, and warns about:

- an inertia that is not physically possible, usually from a mass override;
- a moving part with no mass;
- a collision mesh of more than 50 000 triangles.

## Not covered

- Images wrapped around curved faces: a decal is a flat image on a plane.
- Automatic convex decomposition of a concave part.
- URDF import. (SDF and MJCF have exports of their own: [SDF](sdf.md), [MJCF](mjcf.md).)
- Joint motion inside the copies of a component placed several times.
