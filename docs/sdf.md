# SDF model export

A design exports as a Gazebo model: a folder holding `model.config`, `model.sdf` (SDFormat) and
the files they name. Put the folder in a folder on `GZ_SIM_RESOURCE_PATH` (or a ROS package's
`models` folder) and Gazebo Sim lists it, or include it in a world with
`<include><uri>model://<name></uri></include>`. Images on the model (**Insert → Canvas** or
**Insert → Decal**, PNG, JPEG or SVG) are written as textured visuals, so an ArUco marker, a label or a logo shows in the simulation where SolidCraft
shows it.

- **Desktop:** **File → Export SDF Model…** asks three things. **Gravity on the links** is on
  unless unticked, as SDFormat has it; unticked, Gazebo leaves each link where its joints hold it.
  **Mesh paths** says how `model.sdf` names its meshes and images ([File names](#file-names)).
  **Simple collision shapes**, off unless ticked, makes bodies collide as boxes, cylinders and
  spheres ([Simple collision shapes](#simple-collision-shapes)). Then it asks for the model's name
  and where to put it: the dialog offers the name with no ending, and that name is the folder
  made. The model has its links and joints ([Kinematics](#kinematics)).
- **Commands:** `file.export_sdf {"path": "models/Panel"}`, or `file.export {"path":
  "models/Panel.sdf"}` (or `"format": "sdf"`)
- **MCP:** the `export` tool with a `.sdf` path or `format: "sdf"`
- **CLI:** `solidcraft-cli run script.json --out models/Panel.sdf`

## The folder

`path` names the model's folder; a `.sdf` ending is dropped, so `models/Panel.sdf` writes the
folder `models/Panel`, as `models/Panel` does. The folder and its subfolders are made if they
are missing. A file of the model already in them is replaced; any other file is left alone. A
regular file where the folder, `meshes` or `textures` goes is refused.

```
Panel/
  model.config        the model's name, version and SDF file
  model.sdf           one static model, one link
  model_file_uris.sdf only with mesh_uris: both, the same model naming its files with file://
  meshes/
    Body1.stl         each body, binary STL in metres
    Aruco13.obj       each decal's quad, an OBJ mesh with texture coordinates
  textures/           only when the model shows an image
    Aruco13.png       each decal's image, as it is in the design (an SVG is already a PNG)
```

File names are the body and decal names with every character but `A-Z a-z 0-9 _ -` replaced by
`_`, kept apart without regard to case. Every path is checked, including against the folders an
agent may use (`allow_paths`), and the whole model is made before anything is written. The
meshes and images go first, then `model.config`, `model_file_uris.sdf` when there is one, and
`model.sdf` last; if a write fails part way,
the error names the files already written and the one that failed.

A model exported before the `meshes/` and `textures/` folders kept its files beside
`model.sdf`; exporting it again into the same folder leaves those old files there. Delete them,
or export into a new folder.

## `model.sdf`

- **SDFormat 1.9**, which Gazebo Fortress and later read; newer versions convert it as they
  load it.
- **One model, one link** (`link`), in the design's frame: Z up, metres. Bodies are where the
  design places them. An exploded view, or a component moved but not captured, is shown only:
  it is not exported, with a warning.
- **Each body** is a `<visual>` with its STL and its colour as the material's ambient and
  diffuse (opacity below 1 as the visual's `<transparency>`), and a `<collision>` with the same
  STL when the body is a closed solid. An open surface is drawn with no collision, with a
  warning.
- **`static`** (default true): scenery Gazebo never moves, as a landmark or a panel is.
  `static: false` gives the link the closed bodies' mass, centre of mass and inertia, from
  each body's exact shape (less a perforated sheet's holes) and its material density, not from
  the meshes; with no closed body, a token mass of 1 mg and a warning.
- **`gravity`** (default true): `false` writes `<gravity>false</gravity>` on every link, so
  Gazebo does not pull the model's parts down; a part then stays where its joints, or a joint
  controller, hold it. **File → Export SDF Model…** leaves gravity on unless you untick it.
- **File names**: see [File names](#file-names).
- **`name`** (default: the folder's name) is the model's name in both files.
- **`bodies`** (default: every body) and **`quality`** (`standard`, `fine`, `finest`: how
  closely the meshes follow curved faces) are as for the other mesh exports.

## File names

`mesh_uris` (**Mesh paths** in the dialog) says how `model.sdf` names the meshes and images in
its folder:

| `mesh_uris` | Dialog choice | `model.sdf` names `meshes/Body1.stl` as | For |
|---|---|---|---|
| `relative` (default) | Relative to model.sdf | `meshes/Body1.stl` | Gazebo Sim, which resolves it against the file's folder |
| `model` | model:// (Gazebo) | `model://Panel/meshes/Body1.stl` | tools that resolve only model paths: Gazebo finds the model through `GZ_SIM_RESOURCE_PATH` |
| `file` | file:// (RViz) | `file:///home/me/models/Panel/meshes/Body1.stl` | RViz, which reads a `file://` URI and not `model://` (see below) |
| `both` | model:// and file:// | `model://…` in `model.sdf`, `file://…` in `model_file_uris.sdf` | one folder for both: Gazebo reads `model.sdf`, RViz `model_file_uris.sdf` |

- A `file://` URI holds the model folder's full path, so a model moved to another folder or
  another computer needs exporting again. A Windows path is written `file:///C:/Users/…`, a
  network share `file://server/share/…`. A character other than a letter, a digit or `-._~/:` is
  written `%XX` (a space is `%20`, and a `\` in a folder's name on Linux or macOS `%5C`). On
  Linux and macOS a `..` after a link goes up from where the link points, as making the folders
  does, so the URI names the folder the files are written in.
- RViz's Robot Model display reads its robot description as URDF. It reads an SDF model only
  with the ROS 2 package `sdformat_urdf` installed, which adds an SDF parser to it. Without that
  package, give RViz a [URDF export](urdf.md) of the design instead.
- With `both`, `model.config` still names `model.sdf`: `model_file_uris.sdf` is the same model
  with its files named the other way. A later export into the same folder with another choice
  leaves an earlier `model_file_uris.sdf` there, as it leaves every file it does not write
  ([The folder](#the-folder)): delete it, or export into a new folder.
- `file` and `both` are refused for a folder with no full path, as a browser's storage has.
- `model_uris`, the older parameter, is `mesh_uris: "model"` when true and `"relative"` when
  false. Give `mesh_uris` alone; the export refuses the two when they disagree.

## Simple collision shapes

A simulator computes a contact with a box, a cylinder or a sphere much faster than with a mesh.
With `simple_collisions: true` (**Simple collision shapes** in the dialog, off by default), each
closed body whose **Collision Shape** is **Automatic** collides as the one of those shapes that
fits it best, in place of its mesh:

- Of the boxes and cylinders round the body's mesh, along its principal axes of inertia or along
  its component's axes, and the smallest sphere round it, the shape with the least volume wins.
  Every corner of the mesh is inside it.
- SDFormat has no triangular prism, so a wedge or a triangular part gets the box round it.
- A body given a shape by hand (**Collision Shape** → **Full mesh**, **Box**, **Cylinder**,
  **Sphere** or **No collision**, `body.collision`) keeps that shape.
- An open surface has no inside to fit: it is drawn with no collision, as before.
- It needs the model's [kinematics](#kinematics); the one-link model refuses it.

## Decals

Each shown image, canvas or decal, becomes one more `<visual>` of the link:

```xml
<visual name="Aruco13_visual">
  <geometry><mesh><uri>meshes/Aruco13.obj</uri></mesh></geometry>
  <material>
    <ambient>1 1 1 1</ambient>
    <diffuse>1 1 1 1</diffuse>
    <specular>0 0 0 1</specular>
    <emissive>0 0 0 1</emissive>
    <pbr>
      <metal>
        <albedo_map>textures/Aruco13.png</albedo_map>
        <metalness>0</metalness>
        <roughness>1</roughness>
      </metal>
    </pbr>
  </material>
  <cast_shadows>false</cast_shadows>
</visual>
```

- The quad is the decal's rectangle as SolidCraft shows it, mirrored when the decal is, and
  where its sketch puts it when it is anchored (`canvas.frame_sketch`). Its texture
  coordinates put the image's bottom-left corner on the rectangle's bottom-left, so a marker
  keeps its turn and handedness, and with them its id.
- It is written on both sides, 0.2 mm off the face each way, so the face never hides it and one
  side faces out whichever way the face points.
- The quad is an OBJ mesh: a plain format Gazebo reads, with texture coordinates, which an STL
  has none of. It names no material: the albedo map is the image, as Gazebo Sim's PBR material
  takes it, so a reader without PBR materials shows the quad white. Gazebo Sim cuts out the
  image's clear pixels.
- Every shown image is written, whether it was placed with **Insert → Canvas** or **Insert →
  Decal**: hide an image you traced from (`canvas.edit {visible: false}`, or Show/Hide on it)
  to keep it out. One whose image is damaged, or neither PNG nor JPEG, is left out with a
  warning. An image made partly transparent in SolidCraft (`opacity` below 1) is written
  opaque, with a warning.

## Kinematics

**File → Export SDF Model…** writes the model with its kinematics. The `file.export_sdf` and
`file.export` commands write one link unless given `kinematics: true`, or `expand_linked: true`
(which implies it). With it, the export writes every link and joint: a link per placement of a
component, with its inertial, visual and collision, and `fixed`, `revolute` and `prismatic`
joints with limits, effort, velocity and dynamics. `expand_linked` also reads linked
child documents as for the URDF ([Linked sub-assemblies](urdf.md#linked-sub-assemblies)), naming
elements by the occurrence path, sanitized (`Arm:1/Shoulder` is `Arm_1_Shoulder`). `pose` is
`current` (default) or `reference` (all joints at zero, moved into their limits); limits are
written relative to the pose. `static` then defaults to false. The reply carries `links`, `joints`
and a `report`. `bodies` cannot be combined with it.

How each SolidCraft joint is written: chains of the joints every Gazebo physics engine runs and
a joint position controller can drive, with a limit per axis where the design gives one.

| SolidCraft joint | In `model.sdf` |
|---|---|
| Rigid | `fixed` |
| Revolute | `revolute`, with its limits; without limits, with no `<limit>`, so it turns freely (Gazebo Sim's DART physics builds a `continuous` joint as a fixed one) |
| Slider | `prismatic` (without limits: ±1000 m, with a warning) |
| Cylindrical | `revolute` then `prismatic` |
| Pin slot | `prismatic` then `revolute` |
| Planar | `prismatic`, `prismatic`, `revolute` |
| Ball | three `revolute` (Z, Y, Z) |
| Parallel | three `prismatic` and a `revolute` |
| Perpendicular, Angle, Point on plane, Point on line, Line on plane | `fixed` where it is, with a warning |

A joint of several steps has a link without a body between each step and the next, with a token
mass. Gears, racks and other motion links are not written (SDFormat 1.9 has no mimic), with a
warning. A joint that would close a loop is left out with a warning, as the model is a tree.

**Copies of a sub-assembly.** In SolidCraft the copies of a sub-assembly share the joints inside
it, and move together. In the model, each copy has its own copies of those joints, with the same
type and limits, named after the copy (`Switch_2_Turn` for joint `Turn` in `Switch:2`), so the
simulation moves each copy on its own. A linked subassembly placed more than once keeps each
placement as the design moves it: a flexible placement's parts hang on that placement's own joints,
with their names, values and limits, whether the first placement is flexible or rigid; a rigid
placement moves as one in the design, so its parts are fixed where they stand.

**Meshes and decals.** The links of a component share its one STL, and a mesh or an image whose
content another one has (an STL compared without its header) is written once, so a part placed
13 times is one file in `meshes/`. Each shown decal is a visual of every link of its component:
its OBJ quad in `meshes/`, its image in `textures/`, as in the one-link model.
A model that is not static is held to the world by a fixed joint on its root link (`world_to_<link>`)
when the design grounds at least one occurrence; a design with nothing grounded (a mobile robot, a
drone) has no such joint and stays free. A link or joint SDFormat reserves a name for (`world`,
`__model__`) is written `world_link` or `world_joint`, `model_link`, with a warning; links and
joints are siblings in SDF, so no name is given twice between them.

## Not covered

- Joints and moving parts in `file.export_sdf` unless `kinematics` or `expand_linked` is set: the
  model is one link.
- A decal on a curved face: a decal lies on a plane.
- Body textures other than decals (render setups' images and optics).
