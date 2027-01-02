# Import and export

Everything here starts from the **File** menu at the top left.

<img class="dark-ui" src="../media/files/menu.png" alt="The File menu, numbered 1 to 5">
<img class="light-ui" src="../media/files/menu.light.png" alt="The File menu, numbered 1 to 5">

**1** Open a design (or a STEP, IGES or mesh file as a new one) · **2** Insert a file into the open
design · **3** Save · **4** Export: meshes, STEP, a DXF of the view, URDF, JSON ·
**5** Design properties

| Format | Read | Write |
|---|---|---|
| `.sc` (versioned container or JSON design; `.solidcraft` files from earlier releases still open) | yes | yes |
| `.scprt` part and `.scasm` assembly (the same design file as `.sc`, under another name) | yes | yes |
| `.scdwg` drawing file (a drawing beside the design it draws) | yes | yes |
| `.json` (self-contained plain JSON design) | yes | yes |
| STEP (AP203, AP214, AP242) | solids, assemblies, units, names, colours, layers (as body folders) | AP242 with names, colours, the component tree and body folders (as layers); the curves of sketches when asked for |
| Packed STEP (`.stpZ`, `.step.gz`) | as STEP: the one STEP file inside, packed with ZIP or GZip | |
| STEP XML `.stpx` (AP242 Edition 3) | the assembly: parts, names and positions, with the solids of the STEP files it names in its folder (desktop app and command line) | |
| IGES 5.3 | manifold solids, or trimmed surfaces sewn into solids | manifold solids with names and colours; the curves of sketches when asked for |
| FreeCAD `.FCStd` | sketches and features (Pad, Pocket, Revolution, Groove, Fillet, Chamfer, primitives, Mirrored, patterns, a body's BaseFeature as its solid), else solids and sketches, through cadmpeg | |
| Rhino `.3dm` | solids, through cadmpeg | Rhino 8, through cadmpeg: bodies with flat faces and straight edges exact, others as meshes; names and colours (desktop only) |
| Creo `.prt` part, `.asm` assembly (also versioned, `part.prt.3`) | solids cadmpeg can read, through cadmpeg; an assembly's parts and subassemblies from the files beside it, each where the assembly places it (desktop and CLI; the browser reads parts only) | |
| 3MF, STL, OBJ | mesh bodies | yes |
| glTF 2.0 (`.glb`, `.gltf` with its `.bin` files) | mesh bodies in the node tree's components, materials as appearances | `.glb`: placed bodies with their colours, metallic and roughness, in metres with Y up |
| OpenUSD (`.usd`, `.usda`, `.usdc`, `.usdz`), through cadmpeg | mesh bodies in the prim tree's components, materials as appearances; with `geometry: "exact"`, its B-reps as B-rep bodies | each body's mesh, named, with its exact B-rep where cadmpeg's model holds it; looks with metallic, roughness and opacity; the component tree; in metres with Z up, or meshes only with Y up for viewers (`purpose: distribution`) |
| 3MF with face tags | as 3MF | each triangle tagged with its B-rep face, exact coordinates |
| URDF | | the assembly as a robot: links with meshes, mass and inertia, joints from the assembly's joints |
| DXF, SVG | into a sketch | sketches and flat patterns as DXF |
| Airfoil coordinates (`.dat`, Selig or Lednicer) | into a sketch, as one spline at the chord you set | |
| PNG, JPEG | canvases and decals | |

**File → Export GLB…** (`file.export` with a `.glb` path) writes one binary glTF file for web viewers,
renderers such as Blender, and game engines. Each body is a node named after it, where the design places
it. Its colour, metallic and roughness become a glTF material, and a face with a look of its own gets that
look. A look's glow becomes the material's emission. A body with no colour gets the Render workspace's grey. The file is in metres with Y up, as glTF
requires, through one root node. A transparent body or face, and a body that a render setup gives an
image texture or optics, are refused with a message that names the body, since the file would show it
wrongly; leave such a body out with `bodies`. A refused export leaves a file already at the path as it was.
For a program that treats each face apart, `file.export` with `face_ids: true` also gives every vertex the
number of the face it is on, as the vertex attribute `_FACE_ID`: a decimal number, counted from 0 in the
order `3mf-tagged` uses.

**File → Export OpenUSD…** (`file.export` with a `.usd`, `.usda`, `.usdc` or `.usdz` path) writes an
OpenUSD stage for NVIDIA Omniverse and Isaac Sim, Blender, Apple's tools and other USD viewers. The
extension picks the encoding: `.usda` is text, `.usdc` and `.usd` are binary, and `.usdz` is a package of
one text file with its images. The design is written straight into cadmpeg's model, which cadmpeg writes as USD. With
no bodies chosen, each component placement is an `Xform` prim named after the occurrence, holding its
component's bodies; a component placed more than once is written once, under the abstract `Prototypes`
prim, and referenced at each placement. Chosen bodies are written where the design shows them, under one
prim named after the design. Each body is a prim named after it, holding its exact B-rep (a `BrepArray`
prim) and the mesh SolidCraft draws it with, made at the export's Mesh quality (`quality`: standard, fine
or finest, as for STL). A mesh body has its mesh alone, and so has a body whose shape cadmpeg's model
cannot hold exactly yet, with a warning naming it. Looks become `UsdPreviewSurface` materials named after them, with their colour,
opacity (a transparent look stays transparent), metallic, roughness and index of refraction; a face with a
look of its own gets that material. The stage is in metres with Z up and says so in its metadata.
With `purpose: distribution`, the file is for a viewer or a game engine rather than a CAD program: each
body is its mesh alone, the pictures shown on the model go into a `.usdz` package, and the stage has Y up,
the whole design turned to stand in it under one prim. A body with no colour gets a grey material, the
app's own default body colour, as a viewer may show a body without one in a look of its own. Use it for a
`.usdz` to send to an iPhone or iPad, whose AR Quick Look shows the part at true size. On the command line
it is `solidcraft-cli run --in part.sc --out part.usdz --purpose distribution`. File → Export OpenUSD writes the file for CAD. An export that
writes physics keeps Z up whatever its purpose. An export that asks for `physics` but cannot write it
(it names `bodies`, or the design has no components placed rigidly) writes no physics, says so in a warning
and follows its purpose.
With `physics: true`, an export of the whole design also writes OpenUSD physics for a simulator: its
rigid, revolute, slider, cylindrical, planar and ball joints (revolute and slider joints keep their limits;
the others are written without them, with a warning), each grounded placement fixed to the world, each
placement of a component as a rigid body, each component's mass, centre of mass and principal inertia from
its bodies' materials, and a physics scene. Gears between two revolute joints and a rack and pinion become
PhysX gear and rack-and-pinion joints beside the articulation, which Newton does not read. With
`couplings: mimic`, each motion link between revolute or slider joints (gears, a rack and pinion, a screw)
becomes instead a mimic constraint on the joint it drives, inside the articulation, which Newton and Isaac
Sim both read: the driven joint's value is the ratio times its driver's, with the ratio's sign. Between two
joints of one kind it is written both as PhysX's mimic and as Newton's (`NewtonMimicAPI`), with MuJoCo's
equality parameters (`MjcEqualityJointAPI`'s `solref` 0.005 s, critically damped, and a nearly hard
`solimp`), so a coupling carrying load holds in Newton's MuJoCo solver. A chain of
links is coupled to its farthest written driver. A driven joint without limits gets its driver's range
through the link, which PhysX needs before it applies a mimic; `follower_margin` (degrees, or mm for a
slider) widens it so the driver's own limit stops the pair first. A link whose driver has no limits, or
whose joints are not in one articulation (PhysX applies a mimic only within one), stays a PhysX coupling
joint, with a warning. Cams, suppressed joints and links of other joint kinds are left out with a warning.
For a robot a simulator loads as it is: `floating_base: true` leaves the grounded placements free instead
of fixed to the world (the articulation stays rooted there); `physics_scene: false` leaves the scene out,
for an asset loaded into a simulator's own scene; `name` names the root prim; and
`link_names: component` names each part placed once after its component (`Arm`, not `Arm_1`). `base_frame` names a joint origin on a part placed in the design itself: that part's link is written about the origin's point, with its own axes (an IMU's point, so the base's velocity is the one it measures); its meshes, mass and joint frames follow, so nothing moves in the world. The joints
keep their names. Each revolute or slider joint's saved dynamics (`joint.dynamics`) go with it: a
position drive as a `UsdPhysics` drive limited by the effort, the armature and speed limit as
PhysX joint attributes, and the friction as PhysX's per-axis friction effort; Newton, which reads its own
attributes, gets the armature, passive damping, friction and speed limit as `NewtonJointAPI`'s;
`self_collision: false` (or `true`) turns an articulation's
self-collision off (or on). Each body collides as `body.collision` says: `auto` and `mesh` as its
mesh's convex hull, `box` and `sphere` as its bounding box or sphere (`cylinder` as the hull, with a
warning) and `none` not at all; a body whose material has contact properties (`material.contact`:
static and dynamic friction, restitution) has them bound to its collider as a physics material. They
come along when a design is inserted into another or pasted there; a built-in material keeps the
values this design gives it, if any.
An open surface has no collision unless `box`, `sphere` or `cylinder` is
chosen for it, and a warning says so. A cylindrical, planar or ball joint is written without its saved
drive and dynamics, with a warning. The reply's `joint_settings` lists what became of each number saved on
each joint: its saved value and unit, the value written, where it came from (the joint's dynamics, its limits, or
a motion link) and the attributes that hold it, or that it was left out and why (an effort limit is written
only with a position drive). `motion.simulate` replies the same list for its run, with each number applied,
only warned about, left for an export, or not used, so the two can be compared joint by joint. Both give the
occurrences each joint connects, the axis a growing value turns or slides about in the world, and the
collision shapes. "Written" says nothing of how a simulator uses a value. `read_back: true` reads the written file
again with SolidCraft's own reader and says of each attribute whether the file holds the same number, another
or none, and whether the joint has its two sides the same way round; it runs no simulator. With bodies chosen, a placement that is not rigid, or copies of a
flexible subassembly in different poses, no physics is written, and a warning says why. With `render_setup: <name>` and a `.usdz` path, the images that render setup gives the
bodies (base colour, roughness, metallic, and a normal map the file can show as the renderer does) go
into the package, on each body's mesh; a `.usda` or `.usdc` file is written without them, with a warning.
With `images: true` and a `.usdz` path, each picture shown on the model (a decal or a placed image) goes
into the package as a body of its own in its component, named after it: a quad lifted 0.2 mm off each
side, its image as its colour and, for a PNG with transparency, its opacity. A hidden picture is not
written; a `.usda` or `.usdc` file, or an export of chosen bodies, leaves the pictures out with a warning.
With `render_setup`, a body the setup gives optics is written as glass, in every encoding: the setup's
index of refraction, and full transmission on the MaterialX OpenPBR shader with the colour 1 mm of the
absorption leaves (a reader of the preview surface alone shows it opaque, and a warning says so).

**File → Export Rhino…** (`file.export` with a `.3dm` path) writes a Rhino 8 file through cadmpeg, from
the design directly. cadmpeg's Rhino writer does not write assemblies yet, so every body is written where
the design shows it, named after it and in its colour. A body whose faces are all flat and whose edges
are all straight is written as its exact shape; cadmpeg cannot write any other exact shape to Rhino yet,
so a body with round faces is written as its mesh, at the export's Mesh quality, without its name or
colour. A face's own colour is not written. The reply's warnings name each body this applies to.
FreeCAD files cannot be exported yet: cadmpeg only writes back a FreeCAD file it read. Rhino export is
not available in the browser yet.

An IGES file can hold only ASCII characters in names. In the name of a body or a sketch, any other
character, such as `ä` or `板`, is written as `_`, and a number is added when another body or sketch already
has that name in the file: `底板` and `盖板` become `__` and `__ (2)`. The reply's warnings give the old and
the new name of each one this changes.
STEP keeps such names as they are.

STEP and IGES are written by SolidCraft's own writers. To compare them with cadmpeg's, turn on
Preferences › General › Export STEP and IGES with cadmpeg (off by default), or pass `writer: "cadmpeg"`
to `file.export` (`writer` applies to STEP and IGES only). cadmpeg then writes the file from the design:
STEP AP242 (edition 1, as SolidCraft's writer declares) with the components and placements, each
body's colour and each face's own colour, but without the bodies' names, and IGES 5.3 with each body where the design shows it,
named and in its colour, as cadmpeg's IGES writer writes no assemblies. The reply's warnings say what
the file leaves out.

SolidCraft writes AP242 Edition 1 (2014) by default. If the receiver asks for Edition 2 (2020),
3 (2022) or 4 (2025), choose it under File › Export › CAD & 2D › STEP options. In a script, pass
`"ap242_edition": 2`, `3` or `4` to `file.export_step`. The reply includes the edition you requested.
SolidCraft's STEP writer changes only the schema identifier and protocol year. The model and PMI
records stay the same.

A STEP export by SolidCraft's own writer warns about each body with edges shorter than 0.001 mm. The file
holds the exact shape, but a slicer that meshes it may leave gaps beside edges that short. For 3D
printing, export the body as 3MF.

With the PMI included, STEP options shows before the export how many datums, tolerances and dimensions
the file will hold, and lists each item it will leave out with the reason. To ask the same from a script,
call `file.export_step` with `{"pmi": true, "dry_run": true}`: it answers without writing a file.

A STEP or IGES file can also hold the curves of your sketches, such as a rim line or a cable path.
Check **Sketch curves** under File › Export › CAD & 2D › STEP options or IGES options, or pass
`"sketch_curves": true` to `file.export`; a list such as `["Rim line"]` writes only those sketches.
To send one sketch without the bodies, right-click it in the **Browser** and choose
**Export STEP or IGES…** (`"sketch_curves_only": true` in a script).
Each sketch is one named set of curves where the design has it, and a design with no bodies exports
too. Construction curves are left out. The details are in
[`docs/formats/sketch-curves.md`](https://github.com/tangency-labs/solidcraft/blob/main/docs/formats/sketch-curves.md).

A STEP file also says which unit its lengths are in, and SolidCraft writes millimetres, whatever units
the design shows. When the receiver asks for another, choose centimetres, metres, inches or feet as the
length unit in the same STEP options, or pass `"units": "in"` (`mm`, `cm`, `m`, `in` or `ft`) to
`file.export_step`. The model keeps its size.

When you insert a STEP assembly with `file.insert_step`, the file becomes a component in the
design. Exporting the whole design adds a level above that component. To keep the same assembly
depth across repeated imports and exports, call `file.export_step` with
`{"path": "assembly.step", "structure": "component"}`. This writes the component as the root,
keeping the placements and shared parts inside it. The design must have just one top-level
occurrence, with no rotation or translation, and no bodies outside it. Omit `bodies`, face names,
named selections and PMI for this export. It writes every body of the component, so with
`visible_only` it is refused while a body is hidden.

To let another CAD program pick each body as a separate part, call `file.export_step` with
`{"path": "parts.step", "structure": "products"}`. Each placed body becomes a product with
the body's name and colour, directly under one assembly. Add `"bodies": ["Alpha", "Gamma"]`
to include only those bodies. This also works for designs with no components, which normally
export as a single product. For face names or semantic PMI, omit `structure` and use a flat export.

To export a [sketch](sketching.md) with real circles, arcs, and lines, right-click the sketch
in the **Browser** and choose **Export DXF…** (`sketch.export_dxf`). These become DXF
`CIRCLE`, `ARC`, and `LINE` entities; a rectangle is four `LINE` entities. Other curves, such as
splines, are written as short straight `LINE` segments, and construction curves are left out.
A sketch with nothing else to write is not saved: the export says so instead of making an
empty file.
To export one flat face of a body, for laser cutting for example, right-click the face in the
canvas and choose **Export › Export Face as DXF…** (`file.export_face_dxf`). The file holds the face's
outline and its holes at real size in millimetres, seen from outside the body, and no sketch is
added to the design. Curved faces, surface bodies and mesh bodies do not offer it.
**File → Export Current View as DXF…** instead writes a projected drawing made of straight
segments, so circles and arcs become segmented curves. See
[view DXF export](https://github.com/tangency-labs/solidcraft/blob/main/docs/view-dxf.md)
for projection and tolerance settings.

Opening a STEP, IGES, FreeCAD, Rhino or Creo file creates a design with the file's bodies as a base feature, and
inserting one adds them to the current design. Later features build on them. A FreeCAD file's
sketches and features are rebuilt as SolidCraft features instead, so its dimensions can be edited;
when one cannot be, its bodies come in as a base feature with its sketches beside them (those
hidden in FreeCAD start hidden; in a file saved without a window, only those of them that another
object was built from), and a warning says why, naming every feature type that is not
rebuilt (Preferences › General › FreeCAD files turns the rebuild off). A FreeCAD body that starts from a copy of another
object's shape (its BaseFeature) keeps that shape as a base feature when the file stores it as one
solid, and the features after it are rebuilt on it. A copied object outside a PartDesign body is
left out, with a warning, when FreeCAD hides it, whatever its type. A copied object that FreeCAD
shows comes in as its own feature when its type is rebuilt (a Part box, for one); when its type is
not rebuilt (a solid read from a STEP file, for one), the file's bodies come in as a base feature
as before. Preferences › General › Import with cadmpeg (off
by default) reads STEP, IGES, FreeCAD and Rhino files with cadmpeg straight into B-rep instead of
through SolidCraft's own STEP and IGES readers, to compare the two. Mesh bodies render,
measure, move and export, but solid features need B-rep bodies.

A **packed STEP file** (`.stpZ`, `.stepZ`, `.step.gz` or `.stp.gz`) opens and inserts like the
STEP file inside it, with the same bodies, names, colours and PMI. SolidCraft tells ZIP, GZip and
plain STEP text apart by the file's first bytes, so a file with the wrong one of these endings, or a
packed file named `.step`, opens too. A ZIP archive must hold exactly one STEP file. One with
several is refused with their names: unpack it and open the one you need. An archive with a password,
or with a path that leads out of its folder, is refused as well. The file is unpacked in memory and
never changed, and nothing keeps a link to it. As with any STEP file, opening it makes a new,
unsaved design, and inserting it adds its bodies to the current design. With **Save as separate
files**, the parts are written as `.sc` designs, and the top one of these is opened or inserted.
STEP packages (`.stpA`) and packed STEP XML (`.stpxZ`) are not read.

A FreeCAD or Rhino object whose shape lists loose edges or points beside its faces (a compound
made from a vendor STEP often holds the solids' own edges a second time) comes in as its solids:
when those loose pieces make the file's model fail cadmpeg's check, they are left out with a
warning naming how many, rather than the whole file being refused. A file that still fails is
refused with the errors named.

A storey or a building in a FreeCAD file repeats the shapes of the walls, slabs and windows it holds.
Each of them comes in once, and one that FreeCAD hides stays out.

A Creo file is always read with cadmpeg straight into B-rep. cadmpeg reads Creo's planes, many
cylinders, cones, tori and spheres, and B-spline surfaces; a face it cannot read yet is left out
and the import says what was not brought over. Many real parts come in incomplete this way: such
a part is an open surface, not a solid, and the import says so first. Export it as STEP from Creo
to get all of it. Sizes follow the file's own unit (inches, millimetres or centimetres); when
the unit is not one of these the import takes millimetres and says so, naming the file when it
is one of an assembly. An assembly (`.asm`) holds only where its
components go: each part and subassembly is read from the file of that name in the assembly's
folder (the latest version when several are saved, `bracket.prt.3` over `bracket.prt.2`), and a
component whose file is not there is left out with a warning naming the file. Placing a part
twice brings it in once, placed twice. Creo files are not written.

A STEP XML file (`.stpx`) holds no shapes. It says which parts an assembly has and where they go,
and names the STEP file each part's shape is in. SolidCraft reads AP242 Edition 3 and opens the
`.stp` and `.step` files from the folder of the STEP XML file and the folders below it, so keep
them together. Each part becomes a component named after it, placed as often as the file says, and
each part file is read once. If a part file is missing, the other parts open and a warning
names the file and the part. The same goes for a part in a format SolidCraft doesn't read there (JT,
or another `.stpx`), and for a path that leaves the folder: SolidCraft never opens such a file. An
assembly can name a STEP file of its own beside its parts, and both are read. A warning names it,
because its bodies may be there twice if that file holds the whole assembly. What else the file
holds, such as properties and documents, is not read, and a warning says how much of each kind there
was. A file of another edition is refused with its edition named. So is a file with none of its part
files beside it, as in the browser, which hands over only the file you pick. STEP XML files are not
written, and an assembly opened from one keeps no link to it.

The stand-up offer for STEP and IGES files remembers your answer for unchanged files; Preferences › Design lets you turn this memory off or forget all remembered answers.

Reopening an unchanged STEP or IGES file reuses its untouched import from a local cache,
keyed by the file's SHA-256, import options and application build. It uses the same lossless,
validated model cache as saved designs; a missing, damaged or incompatible entry imports
again. Later edits and stand-up rotations are never stored in it, and your remembered
stand-up answer still applies when you reopen. The cache keeps at most 512 MiB and 500 entries,
removing the oldest first, in SolidCraft's data folder across updates. Preferences › Design ›
**Reuse imports I've opened before** is on by default; turn it off to import every time,
or use **Clear** beside it to remove cached imports without forgetting stand-up answers.

Every imported file (STEP, IGES, 3MF, STL, OBJ, glTF or OpenUSD) comes in as a new component named after the
file, so its bodies never mix with yours. A STEP assembly keeps its structure: its parts and
sub-assemblies become nested components, and a part used several times is one component with an
occurrence for each place. The imported assembly is rigid: moving its component moves everything,
and its parts don't move on their own. Right-click the component and choose **Placement → Unlock Contents** to
joint the parts one by one. Undo removes a whole import in one step.

To look inside assemblies by pulling their parts aside, turn on Preferences › Design › **Open
assemblies with their parts unlocked**. An assembly you open then starts in
[Assemble mode](assemblies.md) with nothing holding its parts: drag a part or a sub-assembly, and
press **Ctrl+Z** to put it back. **Finish Assemble** goes back to modelling. It is off by default,
and a file you insert into a design still comes in locked.

Body folders travel through STEP as presentation layers. A STEP export puts each body in a folder
on a layer named after the folder's path: a body in the folder Rails inside the folder Frame is
on the layer `Frame/Rails`. A body in no folder is on no layer. When you insert or open a STEP
file, each body on a layer goes into a folder of that name in its component's Bodies folder, and
a `/` in the name nests the folders, so an exported design comes back with the same folders.

Physical materials travel through STEP too, as the CAx Implementor Forum's recommended practice
for material identification and density writes them: a STEP export states each body's material
by name and density, unless it is the Default material. When you insert or open a STEP file that
states a body's material this way, the body gets it: the built-in material when the name and
density are a built-in's, otherwise a material of this design with the file's name and density
(made once; when the name is taken by a material of another density, it is followed by
`(imported 1)`). A file that names a material without a density gets it only if the design has
a material of that name. A file that gives the material in another way (for example as a product
the part is made from) comes in with the Default material, as before.

A glTF file (`.glb`, or `.gltf` with the `.bin` files it names in the same folder) comes in the
same way: its nodes become nested components, a mesh placed several times is one component with
an occurrence for each place, and the whole import is rigid until you unlock it. glTF is in metres
with Y up, so the import is scaled to millimetres and turned to stand Z up (`up: "z"` keeps the
file's axes). Each material's base colour, metal and roughness become the body's appearance, so
the model looks right in Render; textures, skins and animations are not imported. Scaled or
mirrored nodes are baked into their meshes. Compressed meshes (Draco, meshopt) are refused with a
message: save the file uncompressed first.

An OpenUSD file (`.usd`, `.usda`, `.usdc` or `.usdz`) comes in the same way as a glTF file. cadmpeg reads
the stage and composes it within its own layer: variants, internal references, inheritance and instancing.
Each mesh becomes a mesh body, each placed prim a nested component, and a prim placed again with the same
contents another occurrence of one component. Lengths become millimetres from the stage's `metersPerUnit`,
and a stage that says Y is up (or says nothing, as OpenUSD then means Y) is turned to stand Z up
(`up: "z"` keeps its axes). A material's base colour, opacity, metallic and roughness, or else a prim's
constant display colour, become the body's appearance. Scaled or mirrored prims are baked into their
meshes. Invisible prims, NURBS patches, B-rep with no mesh, curves, intrinsic shapes such as `Cube`,
and references to other files are left out with a warning.

With the `geometry: "exact"` parameter (on the `doc.open` and `file.insert_mesh` commands, and the
MCP tools that call them), an OpenUSD file comes in by its exact geometry instead, as a FreeCAD or
Rhino file read with cadmpeg does: each B-rep (a `BrepArray` prim's solids and shells, such as
SolidCraft's own exports carry) becomes a B-rep body of one Import feature, with exact faces and edges
to pick, fillet and measure, and only a mesh with no B-rep beside it becomes a mesh body of that
feature. A mesh that only shows a B-rep (its fallback mesh) is not read a second time, unless that
B-rep cannot be built: the body then comes in as its fallback mesh, with a warning saying why. A
`NurbsPatch` is left out with a warning for now: its boundary is not read. The prim tree becomes the component tree, a part placed again another occurrence of it,
and the stage's up axis stands the import up as for its meshes (`up: "z"` keeps its axes). Each body
takes its material's base colour and opacity. Unlike the mesh import, metallic and roughness are not
carried, a prim placed by a scale or a mirror is left out with the reason rather than baked, and an
invisible prim comes in hidden. The default, `geometry: "meshes"`, is the mesh import above.

A 3MF project saved by a slicer comes in too, also when it keeps its objects in model parts of
their own inside the file (the 3MF Production extension): each object on the build plates becomes
one mesh body, with all its volumes merged where the slicer placed them. Each body is named after
its object: the name in the model, else the one the slicer keeps in its project settings (Bambu
Studio's `Metadata/model_settings.config`), else Mesh1, Mesh2, … Other slicer-only data
(modifier, negative and support volumes, painting, per-object settings) is not read: modifier and
negative volumes come in as ordinary solid geometry.

**File → Export STL…** and **File → Export 3MF…** (also **Save As Mesh** on the Insert tab's Files
panel, and under **Export** in the right-click menu of a body) open the same dialog with that format chosen; it saves
the selected bodies as STL, 3MF or 3MF with face tags (below) to a file you name, and you can change
the format there.

**Quality** sets how closely the mesh follows curved faces. **Standard**, **Fine** and **Finest**
follow each body's size. **Custom** shows two more rows: **Tolerance**, the farthest the mesh may
lie from a curved face (0.001 mm to 1000 mm, the same for every body), and **Curved faces**, where
**Compact** uses only as many triangles as the tolerance needs. That makes a smaller file, with long,
thin triangles. SolidCraft keeps the choices for the next time.

**Threads in the file.** Threads you leave cosmetic keep a design light, but a cosmetic thread
prints as a plain cylinder. For a design that has cosmetic threads or cosmetic tapped holes, this
dialog, Send to Slicer and Send to App have a **Threads** row: **As in the design**, or **Modeled in
the file**, which cuts them in the exported copy only and leaves the design as it is. **Clearance**
then moves each thread away from its material by that much per side, so that a printed bolt turns in
a printed nut; what fits depends on your printer and filament, so print a small test first. A taper
pipe thread, a thread too shallow for the clearance and a tapped hole are cut at their own size. The
message after the export is about all the threads of the design, also those on bodies you left out
of the file, and names each one that went in otherwise than you asked. Both choices are
kept for the next file. Scripts and agents give the same choice as `model_threads` (`"all"`, or a
list of feature names) and `thread_clearance` (mm per side) to `file.export`, `file.save_mesh`,
`file.send_to_slicer`, `file.send_to_app` and `file.open_in_easyprint`.

If a body cannot be meshed, STL, OBJ and 3MF exports still write the other bodies. The toast
names each body that was left out and stays until you dismiss it, and the command's reply lists
them in `skipped`, with the reason for each in `warnings`. If no body can be meshed, the export
fails.

A 3MF has one object per body, so a slicer arranges the bodies of a multi-body part apart on the
bed. Scripts and the control channel can keep each component together: `file.export` or
`file.save_mesh` with `objects: "component"` writes every placed component that holds two or more
bodies as one 3MF object whose parts are those bodies. PrusaSlicer, OrcaSlicer, Bambu Studio and
Cura then load it as one object with a part per body, and each part can take its own filament. The
design's own bodies, and a component with a single body, stay objects of their own.

A part placed many times is written once in a 3MF: each other placement is an object of its own
name that places the same mesh, so the file grows with the number of different parts. A placement
in another colour, a mirrored body, an imported mesh, a body laid on its print face, and every body
of a 3MF with face tags or a file sent with **Send to Slicer** keep a mesh of their own.

**File → Send to Slicer** (also on the Insert tab's Files panel, and under **Export** in the right-click
menu of a body) is the short way: it saves the selected bodies as a 3MF in millimetres, without face tags,
and sends it to a slicer. It always asks which one and pre-selects the slicer you used last time,
so the usual case is one click or Enter. The list shows the slicers found on the computer with their
icons; **Custom…** adds any other program to the top of the list (kept between runs; hover an entry
you added and press Delete to remove it). On Linux only, a program whose desktop entry says it opens
3MF or STL files is listed even if SolidCraft doesn't know it by name. Windows and macOS list the
known slicers only, found in the usual program folders and on `PATH`. It falls back to an STL if the
3MF can't be written. Scripts and the control channel use `file.send_to_slicer`
with a `slicer`, which sends without a dialog. They can start only the slicers in the
list and programs you added under **Custom…**; any other program path is refused, and an AI agent's
request to save a mesh or send it to a slicer asks first and names the slicer.

The bodies of one placed component go to the slicer as one object, each body a part of it, so a
print-in-place design keeps its parts where they are. Tick **Each body as its own object** (3MF only)
to send every body as an object of its own instead, laid on its own print face, which the slicer can
then move, turn and arrange apart. The window remembers it for the next send. Scripts pass
`objects: "body"` to `file.send_to_slicer`.

**The Linux Flatpak can't open slicers installed on your computer.** It runs in a sandbox, and a
program added with **Custom…** is started inside that sandbox too. An AppImage slicer doesn't open
there, because the sandbox has no FUSE, even though SolidCraft says the file was sent
([#30786](https://github.com/tangency-labs/solidcraft/issues/30786)). Save the file with
**File → Export 3MF…** instead, and open it from your slicer. Export 3MF saves each body as it
lies, not turned onto its print face (below), so orient those bodies in the slicer.

A body can have a **print face**: the flat face it should lie on in the slicer. Select the face
and press **Ctrl+B** (or **Modify › Print Face** in the face's right-click menu); press it again to clear
it. The Send to Slicer window shows the print face of each body being sent in its **Print
face** row. A face you pick there in the viewport becomes the print face of its body, in place
of the one it had; take a face out of the row to clear its body's. Each send then turns a
copy of the body so the print face points down at Z = 0, with its centre of mass over the
origin; the design itself does not move. This goes for STEP too, and in a 3MF or a STEP the
bodies of one placed component are turned together. The face is tinted and outlined in the
viewport, and a copy made with Move/Copy or Mirror keeps it. A print face that is gone or no
longer flat is reported, and the body is sent as it lies. Curved faces and mesh bodies can't be
print faces.
Scripts and agents can write the same laid-down copies to an STL or 3MF file without a slicer:
`file.export_stl`, `file.export_3mf`, `file.export` and `file.save_mesh` take
`lay_on_print_faces: true`, and the reply names the bodies that were laid on their print face.

Laid on their print faces that way, several bodies all end up over the origin. To print them
together from one file, tick **Lay out side by side** in the **Save As Mesh** window (or give the
same commands `side_by_side: true`): the file then holds the parts in rows, 5 mm apart, each
standing on the bed and on its print face if it has one. They stay in the design where they are. In a
3MF written with `objects: component`, the bodies of one component are one object and move together:
they keep their places to each other, so they need not be 5 mm apart or each touch the bed. Such an
object is turned onto a print face only when exactly one of its bodies has one, so look at how it
stands in the slicer. The status line, or the command's reply, says how much room the parts take together, so you can tell
whether they fit your bed.

Known limitation: after a shell of a body that is already shelled, no face of that body can be
marked, as no sketch can be attached to one either; this needs kernel work in solidcore.

The list also has a plain **EasyPrint (Printables, in the browser)** row, and it is the one entry
that works in the browser build too. EasyPrint is Printables' slicer, so choosing it uploads the
selected bodies (a 3MF, 100 MB at most) to Printables' servers and opens the model there in your
browser. The link expires after 30 minutes, and you need to be signed in to Printables. SolidCraft
asks once before the first upload and remembers that you agreed. Nothing is uploaded unless you pick
this row. SolidCraft isn't affiliated with Printables. Scripts use `file.open_in_easyprint`, which refuses unless it gets `consent: true`,
and an AI agent's request to use it asks first.

Files sent to a slicer go to a folder only you can
read: `~/.cache/solidcraft/slicer` on Linux, `~/Library/Caches/SolidCraft/slicer` on macOS and
`%LOCALAPPDATA%\SolidCraft\slicer` on Windows. The name stays the same for the same design and
the same bodies, so sending again **replaces the file the slicer has open**: use the slicer's
Reload from disk to pick it up. If Windows won't let the file be replaced because the slicer holds
it, the new copy gets a number (`name-2.3mf`) and the status line says so. Files older than seven days are
deleted the next time SolidCraft starts.

To keep the file with your other parts instead, tick **Keep in a folder** in the Send
window (the desktop app only) and **Choose…** a folder. The file is then saved there, named after the
design with the next free version (`Mount plate-v1.3mf`, `Mount plate-v2.3mf`, …), and the slicer
opens that file. Tick **Replace file** to keep one file (`Mount plate.3mf`)
instead. SolidCraft remembers the folder for each saved design (a design that was never saved asks again), so the next send of it starts with
the folder already chosen; untick the box to go back to the slicer folder. Scripts pass `copy_to`
(the folder) and, to replace the file, `copy_overwrite: true` to `file.send_to_slicer`; the reply has
`copy: true` and the `version`.

If the slicer is already running, PrusaSlicer, SuperSlicer and Cura load the file in
the open window instead of starting another one (they are started with `--single-instance`).
Other slicers, Bambu Studio and OrcaSlicer among them, are started as they are, so they may open a
second window. You can turn this off in
Preferences → General, except for PrusaSlicer 3.0, whose launcher can't hand a file to a running
window without it. Scripts pass `single_instance: false` to `file.send_to_slicer` or `file.save_mesh`.

PrusaSlicer 2 and 3 behave differently, so SolidCraft reads which one an install is from the
version in its installed metadata (a Flatpak's own files, or the `metainfo` file of a package); it
never runs the program to ask. PrusaSlicer 2 is sent the file with `--single-instance`. PrusaSlicer 3
is started on its own first, SolidCraft waits up to ten seconds for it to be ready, and then sends the
file. If the version can't be read, the command decides: the `slic3r-app-launcher` launcher is
treated as PrusaSlicer 3, and any other entry is left as it is.

### Send to App

**Insert → Files → Send to App** sends the
design to any program you add, in a format that program takes. Unlike Send to Slicer, the list is
yours: choose **Add app…**, pick the program, give it a name, and say which formats it takes (3MF,
3MF with face tags, STEP, STL, or **SolidCraft design (.sc)**, a copy of the whole design) and which
is the default. The window shows the command with sample values before you add it, and every send
shows the real command in the status line. **Remove** takes an app off the list and leaves the program
alone. The desktop app only: a browser can't start a program, so there Send to App says so and you
download the file instead.

The **Arguments** are a list, one per line, not a command line. Each may contain `{file}` (the
absolute path of the file sent), `{name}` (the design's name as a safe file name), `{dir}` (the
folder that holds the file) and `{format}` (such as `step`); the default is just `{file}`. They are
replaced inside the argument and never split, so a name with spaces stays one argument, and no
shell is ever started. An argument may not start with `{name}`, so a design called `-rf` can never
become an option: write a value after an option joined to it, `--title={name}`. A shell, a script
interpreter or a `.bat`, `.cmd`, `.ps1` file can't be added. The program runs in the folder that holds
the file, with no input.

Files go where Send to Slicer's go (the private send folder, or **Keep in a folder** with the next
free `-v<N>` and **Replace file**). A `.sc` copy is never replaced by a later send: each send is a
new `-v<N>` file, and the design you have open is never written. If the program ends within a few
seconds with an error, the status line says so with its exit code; one that keeps running is left
running.

Scripts and agents use `file.apps` (the apps you added, and whether each program was found) and
`file.send_to_app` (`target`, `format?`, `bodies?`, `name?`, `copy_to?`, `copy_overwrite?`, `wait?` in
milliseconds). The optional `name` sets the file name without extension, with the same validation
as Send to Slicer. Design copies still add a fresh `-v<N>`; `copy_to` uses the design name instead.
They can start only an app you added: there is no command that adds a program, and a
program path is refused as `target`. An agent's request asks first and shows the command the app
would start. The reply can include the full `command` even if the program failed to start.

For example, if you added an STL checker called **Plate check**, select the bodies and call
`file.send_to_app` with `{"target":"Plate check","format":"stl","wait":3000}`. SolidCraft waits up
to three seconds. The default is `0` (return immediately) and the most you can ask for is `10000` ms.

Check `app_error` first. It reports a failure to start, a non-zero exit code or a program stopped
without an exit code. If the wait runs out, SolidCraft leaves the program running and omits
`exited` and `exit_code`.

These fields describe the process SolidCraft started. If you selected the checker executable
itself and it returns zero on success, proceed only with `exited: true` and `exit_code: 0`.
On macOS, selecting an `.app` bundle starts `open -a`. Its exit code tells you whether the
launcher succeeded. The checker may still be running. Read the result for this export from
the checker or select its executable directly.

Closed meshes can be rebuilt as solids with the `mesh.convert` command (command palette,
scripts and the control channel): a mesh with a constant cross-section as analytic planar and
cylindrical faces, any other closed mesh as the faceted solid its triangles describe.

Its **Method** list chooses how the faces are found. **Standard**, the default, is the rule above.
**Reconstruct** (`method: "reconstruct"`) paints the mesh into faces and fits each one a plane,
cylinder, cone, sphere or torus, then rebuilds the solid on those surfaces, meeting along their
intersections. A fitted face holds its vertices within the tolerance (kept between 1e-5 and 1e-2
of the mesh's diagonal). A face whose fit is only doubtful is kept too: its vertices may lie up to
1e-3 of the diagonal from its surface, or twice the tolerance when that is more. A face stays the
mesh's planar facets when no primitive holds it, or when its neighbours' surfaces do not meet
near the mesh; the feature's warning counts the facets of both kinds. It rebuilds one closed
body; a mesh of several separate bodies is refused. The painting and fitting come from
[untessellator-rs](https://github.com/romanjumper/untessellator-rs) (`crates/feature-mesh-fit/src/untessellator`).

**Repair mesh first** (`repair: true`) repairs the mesh, without moving it, before either method
runs: holes filled over their own corners, doubled, flipped and stray facets put right. A mesh
the repair cannot close is refused, naming the edges left. Solids that touch along a shared edge
are refused too, as the repair cannot tell where to part them; solids a hair apart there stay
apart. Round ones that share a line, like two cylinders side by side, are closed where that cuts no
more than 1 % off each of them, all its lines together.

Before converting, scripts can run `mesh.check` with `{"body":"Scan"}` or omit `body` for
the selected mesh. The reply names the source in its component, its triangle count and
whether it is closed. The `repair` section shows what **Repair mesh first** would do.
For example, `repair.triangles_added` counts estimated triangles filling holes.
`repair.open_edges` and `repair.crowded_edges` count edges still meeting one or more
than two triangles respectively. A sheet can stay open. When a pinched edge is found,
`repair.first_pinched_edge` gives both endpoints in the owning component's coordinates
in mm. A closed result alone does not prove that the shape is unchanged or that conversion
will succeed. The check discards the trial mesh and leaves the timeline unchanged.

**Replace source mesh** is on by default: the solid takes the mesh body's place and name. Untick
it (`replace_source: false`) to keep the mesh and add the solid beside it as `<mesh> Solid`, where
the mesh shows: a placement of the mesh is built into the new solid.

To convert a standalone STL file without adding it to the open design, use
`file.stl_to_step` with `input` and `output` paths. It imports the STL into a temporary design,
converts each mesh body using the same rules as `mesh.convert`, then writes a STEP solid.
Coordinates are millimetres by default; `units` can specify `mm`, `cm`, `m`, `in` or `ft`, and
`tolerance` defaults to `0.05 mm`. The input must be a closed mesh that can be converted; an
import or conversion failure leaves the open design and output file unchanged.

To see how a mesh body is triangulated, right-click it and choose **Inspect › Show Triangle Edges**. Each
side of its triangles is drawn as a faint, thin line under its outlines, in every visual style and
even with its edge lines hidden, and the setting is saved with the design. **Hide Triangle Edges** turns it off.
Other bodies keep their look. Meshes of more than 400,000 triangles draw only their outlines.
Scripts call `body.triangle_edges` with `body` (or `bodies`) and `show`.

Use **Surface → Mesh → Reduce Mesh** to create a separate, simpler mesh without changing the
original. Select the mesh body and choose either a retained percentage (greater than 0 and less
than 100) or a positive target triangle count. The status reports the original, target and achieved
triangle counts, including when a run stops above the target. Open boundary edges and original
creases sharper than 30° stay in place. The reduced body inherits the source body's colour
and placement and preserves per-corner normal seams. Reduction does not repair the source.
Smaller targets can remove more detail: the triangle count is not a geometric tolerance.
The reduced body can be selected for Convert Mesh, which still requires a closed mesh within its
triangle limit. Tick **Replace source mesh** (`replace_source: true`) to have the reduced mesh
take the source body's place and name instead of sitting beside it, keeping its placement and
component: the browser then lists one body, the reduced one, the full mesh stays in the timeline,
and undo or rolling back brings it back. The reported count describes the body in the design: mesh exporters that weld
nearby vertices can write a different count. Scripts can call `mesh.reduce` with `body` and
exactly one of `percentage` or `triangle_count`, an optional `replace_source`, and an optional
`name` for the history feature. Without `replace_source` the reply's `created_bodies` names the reduced copy; with it the reduced
mesh keeps the source's name.

The **Mesh** section also contains **Convert Mesh**, **Insert Mesh**, and **Save As Mesh**.
Tools such as Extrude or Hole need a solid and refuse a mesh body. Their message has a **Convert Mesh**
button, which opens Convert Mesh with that body picked.
To restore the previous Surface toolbar, enable **Use legacy Surface toolbar** in Layout preferences.
Mesh panel customizations are kept but hidden while the legacy toolbar is enabled.

To model against a mesh body, such as a 3D scan or the STL of an existing part, use
**Surface → Mesh → Section Stack** (`mesh.section_stack`). Pick the mesh body and a plane, and
give the spacing (and, if you like, the first and last distance from the plane; by default the
whole body). Each plane that meets the mesh gets an ordinary sketch holding the lines, arcs and
circles fitted to the section there, as **Fit Curves to Mesh Section** fits one. Tick **Extrude
slabs** to extrude each section's outline to the next plane, each slab a body of its own, for a
stepped stand-in for the mesh. A slab never runs past a plane that missed the mesh, and the last
one stops where the body ends. A section whose slab cannot be built is listed in the command's
reply with the reason, and the other slabs stand. The sketches and slabs go into one timeline
folder, and one Undo removes them all.

**File → Export 3MF…** with the format changed to **3MF with face tags** (`file.export` or `file.save_mesh` with `format: "3mf-tagged"`) writes an
ordinary 3MF in which every triangle also names the B-rep face it lies on and every coordinate
is the tessellation's own double-precision value. Meshing and analysis tools can use the tags to
keep a model's faces (for loads, boundary conditions or feature edges); other 3MF readers ignore
them. The format is specified in [`docs/formats/3mf-face-tags.md`](https://github.com/tangency-labs/solidcraft/blob/main/docs/formats/3mf-face-tags.md).

`file.export` with `format: "stla"` (or `file.export_stl` with `ascii: true`) and `solids: "face"` writes an ASCII STL with
one named `solid` block per B-rep face, named by the face's persistent name, so CFD meshers such as snappyHexMesh and
cfMesh make a boundary patch of each. It is command-only for now. The naming rule is in
[`docs/formats/stl-face-solids.md`](https://github.com/tangency-labs/solidcraft/blob/main/docs/formats/stl-face-solids.md).

**File → Export URDF…** (`file.export` with a `.urdf` path) writes the assembly for robot
simulators and ROS: a link per component placement with its mesh, mass and inertia, and the
assembly's joints, so the parts move in the simulator as they do in SolidCraft. The meshes are
written as STL files next to the `.urdf`. See [`docs/urdf.md`](https://github.com/tangency-labs/solidcraft/blob/main/docs/urdf.md).

Saves are atomic: a crash at any moment leaves either the old file or the new one, and the
replaced version is kept as `<file>.bak`. If the file on disk is empty, or is a `.sc` cut short, for example after
a power cut, a save over it leaves a good `<file>.bak` as it is. A save keeps the file's permissions, and a design
opened through a symbolic link (a synced folder linked into a project) is saved into the file the
link points to, so the link stays. Unsaved changes in every open tab are autosaved to separate
entries in a recovery folder, and the next launch offers to recover each design. Saving or
closing one tab removes only its recovery entry. Older design files are upgraded on open, and files
from a newer version open with a warning.

Some shared folders on Windows let you change a file but not delete it, so a new file can't take the
old one's place. There SolidCraft copies the old version to `<file>.bak`, then writes the design in
place. A crash during that write can leave the design incomplete. To recover the previous version,
copy `<file>.bak` to a new name ending in `.sc`. An export has no backup, so SolidCraft does not
replace an existing export in such a folder: export under another name.

**Save** writes a container by default; files named `.json` keep JSON on subsequent saves.
**Save As** offers a container or plain JSON on
desktop; **Save As JSON** is also available in the File menu on desktop and web. Both start
from the name of the open file, or from the design's new name when it was renamed since it
was opened or saved; a new design starts from its own name. Choose
the `.json` extension for plain JSON. **Export Design as JSON** writes an independent,
self-contained copy without changing the current file. Scripts can explicitly pass
`"format": "json"` to `file.save` or `file.save_as` even with a `.sc` name.
Opening detects the format from the contents, so existing JSON designs keep working.
Containers favor fast reading and saving by default. Scripts can request
`"compression": "compact"` when file size matters more than CPU time.

Containers deduplicate identical STEP, mesh and image payloads. Mesh coordinates retain
their original double precision; this is not a conversion to STL. Geometry still rebuilds
from the timeline when opening. When a saved display preview is available, desktop Open
shows it while checking geometry; editing starts after the complete rebuild. Cancelling
keeps the current design. Previews cannot be edited or measured. Scripts can opt in to a disposable geometry
cache with `cache: true` on warm saves; saving never rebuilds cold geometry just to
create one. Ordinary saves and browser downloads default to `cache: false`. An additional display-mesh cache remains opt-in
with `preview: true`. Unsupported or mismatched caches are ignored. Browser opening
still rebuilds synchronously.
A save also includes a picture of the design, from the window, the command line or a script. It
travels with the file, so Home and the parts library can show the design without rebuilding it.
It shows the model alone from the isometric view. SolidCraft draws a grid under it in your theme's
3D view colours, and the model lifts off the grid while the pointer is on its card. If your system
turns animations off, it stays still. A missing picture is drawn again, and saving with
`cache: false` omits it.
The repository's `docs/design-container.md` describes limits and encoding details.

Designs are saved in the newest format this version of SolidCraft knows (`"format": "solidcraft/N"`
in the file). It opens designs of every older format and upgrades them as they open. A design
from a newer version opens too, with a notice saying so: what this version can read is read, and
a feature it can't read stays on the timeline with an error saying so, so you can see what is
missing. Saving such a design keeps what this version can't read and the file's format number, so
the newer version finds its work again. Development (nightly) builds save a format number no release
reads yet.

Sketch patterns retain their live direction-line references and placement settings when saved.
Older patterns keep their fixed vector directions and original placement defaults.

Upgrading keeps what a design meant. Designs keep recorded body transfers, explicit 3D curve coordinate
spaces and certified face bindings, alongside semantic configuration styles, associative
free-form offsets and cylindrical emboss selections. Older ownership maps, geometry and
expressions retain their saved meaning. Legacy 3D curves with retained associations receive
their producer's coordinate-space marker without changing any saved points; detached curves
retain world coordinates. A lost cross-component association refreshed by an older build may
need an explicit relink or refresh when its source returns. Loading never guesses a numerical
correction. Association records, coordinate arrays and placements are bounded and checked.

## Airfoil coordinate files

Wing sections are published as plain-text coordinate files (`.dat`): a name line, then `x y`
pairs with the chord running from 0 to 1, in one of two layouts. **Selig** files hold one loop from
the trailing edge over the upper side to the leading edge and back; **Lednicer** files give the two
point counts, then the upper and the lower side, each from the leading edge. `sketch.insert_airfoil`
reads either, told apart by the content (`format` overrides it), and draws the section into a
sketch as one fit point spline through every point of the file, scaled to `chord` in millimetres.
The spline is not closed round: the trailing edge stays sharp, and when the file leaves it open a
straight line closes the gap, so the sketch has one profile to extrude or loft. `pivot` names the
share of the chord that `at` places and `angle` turns about (0.25 for the quarter-chord line),
`flip` mirrors the section across its chord line, and `tolerance` says how close two points must be
to become one. Real files vary, and the reader takes what they do (CRLF, `#` comments, counts
written as `61.0`, a leading edge written twice, an `x` a hair above 1); what it can't read it
refuses with the file's name and line, and never reads a placeholder as 0.

The reply says what came in: the name, the layout, the point count, whether the trailing edge is
open or closed and its gap, how far at most a merged point is from the curve (0 unless points
merged within the tolerance), and how far at most the spline bows from the straight lines between
the file points, which shows an overshoot at the nose as a number. A sketch per section and a loft between them make a
wing. `angle` turns counter-clockwise in the sketch plane, so on the planes below, whose sketch `y`
points up (+Z), a positive angle lowers the leading edge: the usual washout at the tip.

```json
{"commands": [
  {"command": "sketch.insert_airfoil", "params": {"path": "mh45.dat", "chord": 180, "pivot": 0.25, "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Root"}},
  {"command": "sketch.finish", "params": {}},
  {"command": "sketch.insert_airfoil", "params": {"path": "mh45.dat", "chord": 120, "pivot": 0.25, "angle": 2, "plane": {"origin": [0, 400, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Tip"}},
  {"command": "sketch.finish", "params": {}},
  {"command": "solid.loft", "params": {"sections": [{"sketch": "Root"}, {"sketch": "Tip"}], "body_name": "Wing"}}
]}
```

## Unified design and Linked design

There are two ways of working, and they mix freely:

- **Unified design:** one `.sc` file holds everything, its parts, assemblies and drawings. This is
  the default, and how SolidCraft has always saved.
- **Linked design:** parts, assemblies and drawings are files of their own that link each other. A
  part is saved as `.scprt`, an assembly as `.scasm`, and a drawing as `.scdwg`.

The extension is only a label and a starting point. A `.scprt` and a `.scasm` are the same design
file as a `.sc`, byte for byte: any of them may hold bodies, components, links to other `.sc`,
`.scprt` or `.scasm` files, and drawings, and renaming one to another loses nothing. **Save As**
offers all three; it starts on the type of the file open.

Each kind opens at its own starting point, and so do **New Part** and **New Assembly**: a `.scasm`
opens in Assemble mode, a `.scprt` in modelling on the Model tab, each with the Browser in front,
and a `.scdwg` on its drawing's sheet. A `.sc` opens as it always has. The starting point locks
nothing: **Finish** leaves Assemble mode as usual, and every command works in every kind of file.

A `.scdwg` drawing file keeps one drawing beside the part or assembly it draws, and names that file
relative to its own folder. Opening it (File > Open, a double-click, dragging it in, `solidcraft
bracket.scdwg` or `doc.open`) opens the design it draws, in the tab that already has it open if there
is one, with the drawing open in Drawing. Saving the design then writes the drawing back to its
`.scdwg`, not into the design's own file. Saving the design to another file (**Save As** outside
Drawing, or **Save a Copy**) does not change the `.scdwg`, which still draws the original: the new
file holds the drawing itself. In Drawing, **Save As** writes the drawing to a new
`.scdwg`. `drawing.save_file` moves a drawing of a design into a `.scdwg` of its own; the design's
file leaves it out from its next save. In the web app a drawing opened from a `.scdwg` is saved with
its design.

## Opening a file while SolidCraft runs

Opening a design from your file manager, or with `solidcraft part.sc`, while SolidCraft is already
running opens it in that window, as File > Open does, and no second app starts. The two launches
talk through a socket in your settings folder (a named pipe on Windows) that only you can reach;
nothing listens on the network, and only file paths are sent, with whether they open read-only.
If the running window does not answer within a moment, the new launch starts normally.
`solidcraft --new-instance part.sc` always starts a separate app.

`solidcraft --read-only part.sc` opens the design read-only, as **Open Read-Only** does (see
[Designs in shared or synced folders](#designs-in-shared-or-synced-folders)): you can change it,
and Save asks for a new file. It covers every file named on that command line, in a new window or
in the running one. A design that another SolidCraft has open opens without asking. A SolidCraft
from before this option doesn't take read-only files from a new launch; that launch opens them in
a window of its own. STEP, mesh and other imported files always open as new, unsaved designs, so
the option changes nothing for them. Without a file it does nothing.

## Large files

SolidCraft opens STEP, IGES and the other CAD files it imports up to **512 MB**, and design files
up to **256 MB**. Mesh files (3MF, STL, OBJ, PLY) and point cloud files (PLY, PCD, E57, XYZ, PTS,
ASC) follow the limit for import files: a point cloud file is read up to 1 GB, and more when that
limit is raised.
A larger file is refused before it is read, and the message says how to raise the limit. For a
packed STEP file (`.stpZ`, `.step.gz`) the limit counts what it unpacks to. In the
desktop app you can raise both:

- **Preferences › General › File size limits** sets each limit in MB, from its default up to
  16 GB (16384 MB). **STEP and import** also controls how much data the FreeCAD reader can
  keep while opening a file. Even a small compressed file can reach that limit. When you
  can raise it, **Open import settings** in the error takes you to the highlighted field.
  The setting is kept between runs; Restore page defaults on the General page puts back 512 MB
  and 256 MB.
- **`--max-file-size SIZE`** at launch (`solidcraft --max-file-size 2GB big-assembly.step`) raises
  both limits for that run only, over the preference, without saving anything. SIZE is a number
  with MB or GB (`2GB`, `1.5GB`, `1500MB`; 1 GB is 1024 MB), at most 16GB. A size below a default
  leaves that limit at its default. A size the app can't read stops it from starting, with the
  reason. `solidcraft-cli` takes the same flag with any command.

Neither setting changes the **64 MB** limit for DXF and SVG drawings inserted into a sketch. A
larger drawing is refused with its size and that limit.

Before you raise them:

- **Memory:** a file is read whole, and what is built from it is held in memory beside it. Expect
  several times the file's size in RAM, more for finely detailed parts, and a long open and a slow
  view for an assembly with hundreds of thousands of faces.
- **Saving:** a design keeps the text of a STEP import, compressed. A design that grows past the
  design limit is still saved (and autosaved), and the save says that the file is over the limit and
  how to raise it to open the file again. An import whose compressed text doesn't fit in a design file is refused when
  it is imported; raise the design file limit too, or
  open the file with `--max-file-size`, which raises both. Opening that design again needs the
  same limits.
- **Web app:** the browser version keeps 512 MB and 256 MB: a browser tab can't hold larger files.
  Its Preferences show a note instead of the setting.

The control channel sets the same preference with `ui.prefs {"max_step_file_mb": 2048,
"max_design_file_mb": 1024}`.

## Export file names

**Preferences → Design → Export file name** sets the name that **File → Export**, **Save As Mesh**
and a body's right-click **Export › Export…** offer in the save dialog. The setting is a template. Each
placeholder in it is replaced:

| Placeholder | Replaced with |
|---|---|
| `{design}` | The design's name |
| `{body}` | The exported body's name. When an export holds several bodies, the first one |
| `{source}` | The name, without folder or extension, of the file the exported body was imported from; for a body a later feature made, the design's first import. Without an import, the design's name |
| `{project}`, `{part_number}`, `{revision}`, `{author}`, `{organization}`, `{description}`, `{license}` | That [design property](#design-properties) |

The help icon next to the setting lists the same placeholders. A design property that is not set
is left out. Other text in braces stays as typed.

With `{part_number}_rev{revision}`, a design with part number RV-102 and revision C is offered as
`RV-102_revC.step`. With `{design}-{body}`, the body Base of the design Bracket is offered as
`Bracket-Base.stl`. Characters that file names cannot hold (`/ \ : * ? " < > |`) become `_`. A
name that Windows keeps for a device, such as `CON` or `NUL`, gets a `_` in front. A long name is
cut to 200 characters and 240 bytes, so it fits with its extension. Left empty, File → Export
offers the design's name, and Save As Mesh and a body's Export… offer the body's name; when what
is exported is exactly the bodies of one browser group, they offer the group's name. The control
channel sets it with `ui.prefs {"export_name": "{design}-{body}"}`.

**Preferences → Design → Send to Slicer file name** names the file that **Send to Slicer** writes,
which is the name the slicer and the printer show. It takes the same placeholders and makes the
name safe in the same way; `{body}` is the first body sent. With `{design}-{body}`, sending the
body Base of the design Bracket writes `Bracket-Base.3mf`. Sending again replaces that file.
Designs that get the same name share one file, so a later send replaces the earlier one. Left
empty, the file is named after the design, followed by a code that keeps designs and body
selections apart, such as `Bracket-71b989e9a18bb966.3mf`. The control channel sets it with
`ui.prefs {"slicer_file_name": "{design}-{body}"}`. A script names the file itself, with the
`name` of `file.send_to_slicer`; the preference does not apply to it.

## Also save as STL, 3MF or STEP

Each design can keep STL, 3MF or STEP copies of itself next to its file. **File → Design
Properties…** has three checkboxes, **Also save as STL**, **Also save as 3MF** and **Also save as
STEP**. The choice is per design: it is saved in the design file, so it travels with the design
and other designs are not affected. A design starts with all three off, and designs saved before
this option existed open with them off.

With one ticked, each time that design is saved to its file (Save, Save As or Save All) SolidCraft
also exports the whole design in that format to the same folder with the same name: saving
`Bracket.sc` also writes `Bracket.stl`, `Bracket.3mf` or `Bracket.step`. Each file is what **File →
Export** writes with nothing selected and its default options, with two exceptions. STEP uses the
cadmpeg writer while **Export STEP and IGES with cadmpeg** is on. STL and 3MF follow the **Flat
faces** choice last used in **Save As Mesh**: **Shaped** (the default) or **Compact**, which writes
far fewer triangles for flat faces.

- **A file already there with that name is overwritten.** Each is written to a temporary file
  first and then replaces the old one in one step, so a failed export never leaves a half-written
  file in its place.
- **The save never waits for the exports.** They are written after the design file, in the
  background. If one fails, the design is still saved, and the status line and Messages name the
  format and the reason.
- **Only explicit saves write them.** A design that has never been saved has no file to put them
  beside, and autosave keeps only its recovery copy, so neither writes any. A design with no
  bodies writes none either. Files go only to the design's own folder on this computer, never to
  a network location.

Scripts and agents set the choice with `document.metadata.set {"key": "also_export", "value":
["stl", "step"]}` (an empty list turns it off). `file.save` and `file.save_as` follow it, and take
`also_export` to choose for one save (`[]` for none); the reply's `also_exported` lists each file
and any error. A save that names its own `also_export`, or runs without the window, writes shaped
flat faces; `file.export` and `file.save_mesh` take `flat_faces: compact`.

## Default folders

**Preferences → Design → Folders** sets where the save and insert dialogs open. The settings are
empty by default. An empty setting keeps the old behaviour: the dialog opens in the folder you used last, or
in the folder of the open design.

- **Designs folder**: **Save** and **Save As** open here for a design that has never been saved.
  **Save As** for a design that is already saved still opens in that design's folder.
- **Exports folder**: **File → Export**, **Save As Mesh**, drawings and the other files SolidCraft
  saves open here. When you choose another folder in one of these dialogs, the next one opens in
  that folder until you quit or change the setting.
- **Insert Design folder**, **Insert STEP folder** and **Insert Mesh folder**: the file window of that
  command always opens here, for example in your own library of parts. You can still go anywhere else
  in it.

Type a folder or choose one with **Browse…**. **Clear** empties the setting. A folder that no longer
exists is ignored, and the dialog opens in the folder you used last. The web app saves through the
browser, so it has no folder settings. The control channel sets them with
`ui.prefs {"designs_folder": "/home/sam/Designs", "exports_folder": "/home/sam/Prints"}`, and the
others as `insert_design_folder`, `insert_step_folder` and `insert_mesh_folder`.

When **Save As** can't write to the folder you chose, the message names another one to try: your
Designs folder, or your home folder. SolidCraft doesn't remember the folder that refused the save.

## Design properties

**File → Design Properties…** (also under **Document Settings** in the Browser, and on the
top component's right-click menu, under **Design**) records who made a design and what it is: project, part
number, revision, author, organization, description, material, finish (with a list of common
finishes to pick from, under any of your own; a design that is one part carries them itself) and
licence. To keep a finish of your own, type it in the field, open the list beside it and choose **Add to
My List**: it is then offered first in every design, and the list's buttons move and remove it. Changes to your list count at
once; **OK** applies the changes to the design as one undo step. Scripts and agents use the same commands: `document.metadata` reads them,
`document.metadata.set` (`key` and `value`, or `values: {key: value, …}`) and
`document.metadata.remove` (`key` or `keys`) change them. `document.inspect` and the MCP
`inspect_design` tool include them.

Exports carry them where the format has a place for them:

| Format | Written |
|---|---|
| STEP | `author` and `organization` in `FILE_NAME`, `description` in `FILE_DESCRIPTION` (on one line) |
| IGES | `author` and `organization` in the global section |
| 3MF | `project` as `Title`, `author` as `Designer`, `description` as `Description`, `license` as `LicenseTerms` |

The part number and revision have no standard place in these formats and stay in the design.

In the file they are one optional top-level `metadata` object; a design without properties has
none, and is saved exactly as before:

```json
"metadata": {
  "project": "ACME enclosures",
  "part_number": "ACME-1042",
  "revision": "B",
  "author": "Jane Doe",
  "organization": "ACME",
  "description": "Vented case for Raspberry Pi 4",
  "license": "CC-BY-4.0",
  "com.acme.description": { "shop_id": 88123 },
  "org.printfarm": { "slicer_profile": "PETG-0.2", "internal_id": 4 }
}
```

- **SolidCraft's keys are unprefixed** and hold text. Every other unprefixed key is reserved for
  later SolidCraft versions.
- **`cache_level`** is the one key that holds a number, 1 to 9: how hard a save of this design
  compresses its saved model (1 is the fastest save, 9 the smallest file), unless that save is
  given a `cache_level` of its own. Without it a save from the window does as Preferences says,
  and a save from a script or the command line uses level 6. Only a design takes it, not a component. In the window it is the
  **Saved model compression** row: Fastest (1), Balanced (6), Smallest (9), or Default.
- **Other tools keep their data under one reverse-DNS key** of their own (`com.example.tool`:
  two or more dot-separated labels of letters, digits, `-` and `_`), holding an object. A tool
  writes only under its own key and leaves the others alone.
- **SolidCraft keeps every key as it is** through open, edit and save, in both the container
  and plain JSON, and never checks what another tool wrote: a well-known key holding something
  other than text (`"author": 42`) is kept, reads as absent, and never stops the design from
  opening. Typing over it in Design Properties replaces it.
- **Other tools' keys are never exported**; Design Properties lists them read-only.
- **Keep values small**: `document.metadata.set` refuses text over 4 KiB, an object over 64 KiB
  or nested more than 32 levels deep, and more than 256 keys or 256 KiB in all. Binary data
  belongs in a file next to the design.

Design properties are first saved in format 21. A command script of the design
(`timeline.export_script`) sets them in one step.

Properties go with the design, other tools' keys included, so a PDM or PLM that keeps its link to
a design under its own key can find it again:

- **Save As** keeps them all.
- **Inserting a design as a linked component** gives the component the design's properties, and
  **Update Links** refreshes them when the design changes. A value typed for the component in the
  assembly stays while it differs from the design's. Once the design has the same value, the
  component follows the design again.
- **Package** keeps the assembly's properties and each component's, with history and without it.

Files a plugin keeps in the design (`storage@0.1`, see the plugins guide) work differently: Save
As and Package with history keep the assembly's own, Package without history leaves them out and
says so in its reply, and a linked design's files stay in that design's file.

## Designs in shared or synced folders

A design kept on a network share or in a synced folder (Dropbox, OneDrive, Syncthing, Google
Drive) can be open on two computers at once. The desktop app watches for two writers:

- **Open elsewhere.** While a design is open, SolidCraft keeps a small lock file next to it,
  `.~<file>.lock` (computer, user, SolidCraft version, when it was opened), refreshes it every
  minute and removes it when the design closes. Opening a design that another SolidCraft has open
  says so: **Open Read-Only** (look at it; Save asks for a new file), **Open Anyway** or
  **Cancel**. A lock not refreshed for three minutes (left by a crash or a lost connection) is
  ignored (unless it is this computer's and user's and its process is still the one running: it
  is late, not stale). The lock also records the process's start time and program name, so a
  lock this computer and user wrote whose process has ended, or whose process id now belongs to
  another program, counts as stale at once. `doc.open` removes a stale lock and says so in its `warnings`, except for a read-only
  open and for a lock outside the folders the caller may use. A live lock is never removed. Lock
  files never show in Open or the recent lists, and a design in a folder you can't write to still
  opens. `file.locks {folder, prune_stale?}` lists the lock files directly in a folder with their
  owner and status (`live`, `stale` with its reason, or `unknown` for another computer's or
  user's); with `prune_stale: true` it deletes the stale ones only.
- **Read-only on disk.** A design whose file is read-only on disk (a PDM marks a checked-in file
  that way: no write permission on Linux and macOS, the read-only attribute on Windows) opens
  read-only, the same as **Open Read-Only** and `solidcraft --read-only`, and SolidCraft says
  why. Save asks for a new file, and nothing replaces the read-only one. When the file is writable
  again, the open design is too: Save writes to it, and you don't have to close and open the
  design. SolidCraft looks at the file when you save, when you open it again and when you come
  back to the window. A design you opened with **Open Read-Only** or `--read-only` stays
  read-only, and so does one that another SolidCraft has open. If the file becomes read-only after
  you opened it, Save stops before writing anything and says so: use **Save As** to keep your
  changes in another file.
- **Changed on disk.** If a sync service changes only the file's modification time, SolidCraft
  checks the contents and saves normally when they match. If another program edits the file,
  Save offers **Save a Copy** (the default), **Overwrite** and **Cancel**. SolidCraft
  checks once more right before it replaces the file, so it also asks when the edit lands while it
  is still saving. An edit that lands after that last check isn't noticed.

Scripts, the CLI and the control channel never get these questions. `doc.open` opens the design
and reports `open_elsewhere` in its result (`read_only: true` opens it read-only; a file that is
read-only on disk opens read-only too, with `read_only_on_disk: true` in the result), and
`file.save` over a file that changed on disk fails with an error until it is given
`overwrite: true`. `file.save` and `file.save_as` never replace a file that is read-only on disk.
`file.save` works again as soon as the file is writable.

`solidcraft-cli run SCRIPT --save FILE` still saves when a fresh lock shows the design is open
in another SolidCraft window. It prints a warning to standard error, even with `--quiet`.
The other window keeps showing the design it opened. Its next save uses the changed-on-disk
check described above.

## Designs in Git

A design saved as `.json` is plain text, so Git shows what changed in it with no setup. A design
saves as the same text each time, with a short list of numbers such as a point `[40.0, 6.0]` on one
line. Choose `.json` with **Save As** for a design without imported files that you keep in a
repository. A `.json` design keeps an imported STEP file inside it as one very long line, so for a
design with imports, keep the `.sc` container and set up textconv as below. The first save of a
`.json` design written by an earlier version puts its short lists of numbers on one line, so commit
that save on its own.

A `.sc` design, a `.scdwg` drawing or a `.scdwgt` drawing template is a container (a ZIP file),
which Git shows only as changed binary data. To see its changes as text in `git diff`,
`git log -p` and `git show`, have Git run `solidcraft-cli textconv` on it. Add these lines to the repository's `.gitattributes` and commit
them.

```text
*.sc diff=solidcraft
*.scprt diff=solidcraft
*.scasm diff=solidcraft
*.solidcraft diff=solidcraft
*.scdwg diff=solidcraft
*.scdwgt diff=solidcraft
```

Then run this once on each computer.

```text
git config --global diff.solidcraft.textconv "solidcraft-cli textconv"
```

Git never runs a program that a repository names, which is why the second step is needed on each
computer. If `solidcraft-cli` is not on your `PATH`, put its full path in the quotes, with forward
slashes. A path with a space needs single quotes of its own inside the double quotes, for example
`"'C:/Program Files/SolidCraft/solidcraft-cli.exe' textconv"`. `git diff --no-textconv` shows the
raw change again. The Snap and Flatpak builds can't read the files Git hands to textconv, so use
the AppImage, a `.deb` or `.rpm` package, or a release download for this.

For a container, textconv prints its `container.json` on one line, then the design or drawing, laid
out as a `.json` save lays it out. Then each other file the container holds, such as an imported
STEP file or the signature log, gets one line with
its size and SHA-256, so a changed import shows as a changed line. The model cache, the preview and
a plugin's own cache are left out, because a save or the plugin writes them afresh. A file textconv
cannot show prints one line with its size and SHA-256 instead, and Git goes on with the rest of the
diff. Web pages that show a repository's changes do not run textconv, so a `.sc` design still shows
as binary there.

textconv shows what was edited. To see what that did to the shape, compare two saves:

```sh
git show HEAD~1:bracket.sc > old.sc
solidcraft-cli compare old.sc bracket.sc
```

It lists each body that was added, removed or changed, with its volume before and after, and counts
the bodies that stayed the same. Bodies are matched by name, and a renamed body is matched by its
shape. A design saved by any release compares: the model kept in its file is used when it still
fits, and the design is rebuilt when it doesn't. If a body can't be compared, a warning says why and
the last line says the comparison may be incomplete. Once both files are read, `--time-limit` (300
seconds by default) stops a comparison that would take too long. `--json` prints the same as JSON,
with the warnings.

A design saved without its linked bodies doesn't hold the parts as they were: `compare` reads them
from the linked files as they are now, and warns if one changed since the save. A copy in another
folder, like `old.sc` above, can also lose its relative links, so put it in the design's own folder.

## Saving in the web app

In Chrome, Edge and Opera, **Save As** opens your browser's save dialog and writes the
`.sc` file to the folder you choose, and **Open** opens the browser's open dialog.
**Save** then writes back to that same file. The browser remembers the file, so after you
reload the page the first **Save** asks once for permission to write to it, and carries on.
A design you open from your computer saves back to the file you opened.

In Firefox and Safari, which can't write to a folder, **Save** and **Save As** keep designs in
this browser's private storage instead, and the app says so. Clearing the site's data
can remove those designs. Download a copy to keep it outside the browser or move it to
another device.

To get a copy as a download in any browser, choose **File → Download design**. It holds the
current design, including its unsaved changes. In **File → Files in this browser…** (and in
Firefox and Safari, **File → Open**), **Download open design** does the same, and **Download**
beside a stored file gives its last saved contents. Whether a folder chooser appears depends
on your browser's download settings.

Use **Open from computer…** in the same window to open a design from your computer; where the
browser can write to a folder it saves back to that file, otherwise it works on a copy kept
in the browser. Use **Rename** beside a stored file to change its name. Autosave and recovery
stay in the browser's private storage in every browser. Exports such as STEP and STL are
downloaded.

By default, closing or reloading the tab while a design has unsaved changes shows your browser's
own "Leave site?" box. SolidCraft also keeps one backup of the design you are working on, written
about a second after you pause, and offers it on your next visit. After a large design's backup, or
one the browser refused, it waits up to 30 seconds before it starts the next. To keep every open
design instead, turn on **Preferences → General → Saving → Keep unsaved work in this browser**.
SolidCraft then keeps a copy of each open design's unsaved changes in this browser's private
storage, updated about a second after each change and again when the tab is hidden. Turning it on alone doesn't skip the box: it is skipped only when **Still
ask when the tab closes** is also off and every kept copy is current. A change made in the last
moment before closing can still bring the box up while its copy is written. On your next visit,
SolidCraft asks **Restore unsaved design: <name>, changed <time>?** (one window lists them all when
there are several). **Restore** opens the design with its changes, still unsaved, **Open saved
version** opens its file as last saved, and **Discard** drops the copy. A copy older than the
design's last save isn't offered. Closing a design inside SolidCraft (its tab's ×, **File → Close**
or Ctrl+W) still asks **Save changes to <name>?**, and **Don't Save** drops its copy.

## Reference images (canvases)

A canvas is a picture on a plane or face that you trace over in a sketch. On the **Insert** tab's
Images panel choose **Canvas**, pick a PNG, JPEG or SVG file, then click a plane or face.

**To make the image more or less see-through**, right-click it under **Canvases** in the Browser,
choose **Edit Canvas** and drag the **Opacity** slider: 0 is invisible, 1 is solid. A new canvas
starts at 0.5. The same window flips the image and, unless the canvas follows a sketch frame, sets
its centre, width and angle. If **Edit Canvas** is greyed out, the canvas is locked: right-click it
and choose **Unlock**.

**To see all of an image that is larger than its face**, tick **Show the whole picture** in the same
window. Without it, an image on a face shows only on that face.

**To see an image that is behind a body**, make the body see-through instead: right-click the body,
open **Modify › Opacity** and choose a percentage. To do it with one key, give the command **Toggle
See-Through** a key in Preferences → Keyboard Shortcuts: it draws the selected bodies and components
at 40%, and the next press makes them opaque again.

To give the image its true size, right-click it, choose **Calibrate**, click two points on it,
enter the real distance between them and click **Calibrate**.

If **Calibrate** is greyed out in the menu, the canvas is locked or follows a sketch frame. Unlock a
locked canvas first. A canvas that follows a frame takes its size from the sketch: in **Edit
Canvas**, either click **Edit Sketch** and resize the frame, or untick **Follow a frame in the
sketch** and then calibrate.

## Canvas to Sketch: selected regions and shared tolerance

Open **Trace Region** from a canvas context menu. Click a shape to select its region.
A plain click replaces the selection. Ctrl-click (Cmd-click on macOS) adds an
unselected region or removes a selected one without making a duplicate row.
Shift-click follows the shared selection setting: when Shift is set to add only,
it adds an unselected region and leaves a selected region in the list.

By default, the tolerance slider adjusts all selected regions together. Newly added
regions inherit the current tolerance. Selecting a row or its numbered marker in the card highlights that
region without changing the tolerance or the slider's shared scope.

Turn on **Set tolerance per region** to adjust one region at a time. Select a row
and check the region number next to the slider. Each additional region starts
at 20%. Turn the option off to apply the active region's value to all selected
regions. The next time you open the card, the slider is shared again.

To adjust the same value as the slider from the image, tick **Adjust tolerance with
Alt/Option + wheel** in Trace Region. With a region selected, turn the wheel
slowly for 0.01 percentage-point steps, or faster for larger changes. The
setting is remembered. It starts off, so Alt/Option + wheel zooms as usual.
Ordinary wheel input still zooms when the option is on.

**Remove** removes that region from the pending trace. **Trace** creates one sketch
from the union of the selected regions. Cancel closes the card without tracing.

The image shows a translucent colour overlay for each selected region. The coloured
dot in a region row matches its overlay. The active region appears more strongly
and takes priority where overlays overlap. Colours repeat after five regions;
the numbered rows and markers identify selections independently of colour.

Changing the shared tolerance updates every selected region preview. **Updating region preview…**
means the selected pixels are being recalculated. The card keeps the status space
reserved, so the slider stays in place. The region list grows vertically within
the workspace and then scrolls. **Remove** buttons stay aligned on the right.

The preview shows connected selected pixels at the chosen working resolution.
The final outline also applies the existing smoothing and small-outline filtering,
so tiny coloured details may not produce separate curves. If the preview cannot
be prepared, the card reports the problem; **Trace** still checks the image.
Regions and preview colours are transient tool options. Created sketch geometry
is saved normally.

Programmatic callers can supply separate tolerances through the additive `regions`
input to `canvas.to_sketch`. Independent adjustment in the interactive card is
reserved for a future optional extension; it is not available in this version.

### Lines, arcs and circles

With **Lines, arcs and circles** on, the trace is a light sketch of the shapes the picture
was drawn with: straight sides that meet in sharp corners, arcs that run smoothly into them,
and a circle for a round hole. A free curve still becomes splines, as few as it takes to
stay within about a pixel. The switch is off at first; then every curve and rounded corner
is a chain of splines. The sizes are read from the picture, so check the ones that matter.

### Resolution and preview load

**Resolution** controls both preview sampling and the final trace. Choose **512 px**,
**1024 px**, **2048 px**, **4096 px** or **Source image**. Source image uses the stored
image's original pixel dimensions. Smaller images are never enlarged. The proposed
interactive default remains 512 px. Programmatic calls also default to 512 when
resolution is omitted.

Higher resolutions use more time and memory. The preview indicator reports the
latest mask preparation and overlay composition measurements. Below 100 ms it shows
**Fast**; from 100 through 500 ms it shows **Moderate load**; above 500 ms it shows
**Heavy calculation**. These are provisional thresholds, not a measurement of the
whole application's responsiveness. You remain free to choose the resolution.

On desktop, larger final traces run beside the window. **Tracing image…** shows
that work is pending. Region controls are disabled during final tracing. Cancel
closes the card and drops the pending result. A running calculation may finish in
the background. A result computed before another design edit cannot replace that edit.

The existing limits of 40 megapixels per decoded image and 64 selected regions
remain. These are not guarantees that every combination fits available memory.
The browser path remains synchronous and has additional memory constraints;
see [the developer assessment](../../../canvas-trace-resolution.md).
