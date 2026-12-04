# IFC import and export

SolidCraft reads and writes IFC building models (`.ifc`, the ISO 10303-21 text encoding) of the schema versions IFC2X3, IFC4 and IFC4X3. The IFC building model, schema mapping and serialization live in `crates/ifc` (`solidcraft-ifc`), written from the buildingSMART specification and ISO 10303-21. STEP text parsing uses the shared SolidCore record parser through `solidcraft_kernel::services::p21` and `crates/ifc/src/step.rs`; IFC does not maintain a separate tokenizer or parser. `crates/io/src/ifc_in.rs` turns a file into bodies and `crates/io/src/ifc_out.rs` writes a design back.

- **Open**: File → Open lists IFC files. Choosing one asks its import options, where **Elements** can be **Mesh bodies** (the default) or **Solids where possible**; the file opens as a new, unsaved design, also when chosen with Insert. Preferences › General › Dialogs "Ask for a file's import options" turns the question off. `solidcraft house.ifc` opens one from the command line. `doc.open` also accepts `representation: "mesh"` or `"brep"` (default `"mesh"`).
- **Export**: File → Export → CAD & 2D → Export IFC… opens a schema chooser (IFC4 by default, IFC2X3 or IFC4X3). The `file.export` command accepts a `.ifc` path and `format: "ifc"` (IFC4), `"ifc2x3"` or `"ifc4x3"`.

The geometry is built once, at import: the design stores the resulting meshes and solids, so it reopens without the IFC file.

## What comes in

- **Elements as bodies.** Every element with a shape becomes a body under the element's name: walls, slabs, roofs, beams, columns, members, plates, footings, coverings, stairs, railings, windows, doors, curtain walls, furniture, reinforcement, fasteners, building services and proxies. An element whose parts have different surface styles is one body for each (a window's frame and its glass), the others named after their style: `Window`, `Window (Glass)`. An element its openings cut apart is a body for each piece (a wall a doorway goes right through: `Wall`, `Wall (2)`); the element is shown by all of them.
- **Shapes.** Extruded area solids (arbitrary profiles with voids, rectangles and circles, solid or hollow, and the I, U and C shapes), triangulated and polygonal face sets, faceted breps and surface models as their facets, advanced breps (their flat faces as their facets; one with curved faces, such as a column whose rims are whole circles, read exactly by the kernel and then meshed), swept disks, mapped items and boolean results, half spaces among them (a wall cut to a roof's slope). Curved outlines are sampled into polygons, a whole circle into 36 sides; where the kernel builds the body, a ring of 36 points evenly round a circle is that circle again. A polygon the file itself gives (a pile written as twenty sides) stays that polygon.
- **Openings.** An element's openings (`IfcRelVoidsElement`) are cut out of it, so a wall comes in with its door and window holes, and so is what its own boolean results take away (the holes punched in a cold-formed profile). An opening may be an extrusion, the faces of a prism, or any other closed solid given as faces (a splayed reveal, an arched head): the last is taken out of the element as a mesh, so an element it reaches is a mesh in both representations. An opening that has no body, only an outline that marks its place (the element's shape is already cut), is recorded and cuts nothing. One the reader can't read (not a closed solid, or of more than 6000 triangles) cuts nothing either: a single warning names the elements it leaves whole. That includes a box opening one of whose faces is missing. An opening is cut as a box, or as a hole straight through the element, only when it lies square to the element to within 0.001 mm over its size; one turned further is taken out as a mesh, not as the box around it. Comparing many detailed opening outlines has its own work limit; past it the import warns and subtracts the openings as meshes.
- **Closed bodies.** The parts an element's shape is given in are joined into one mesh that is closed wherever they bound a solid (`../crates/ifc/src/faceted_exchange/mend.rs`): corners a hair's breadth apart become one (along open edges, as far apart as a file written in single precision puts them), faces that meet part way along each other's edges are split there, a facet left out of a shell is put in, a face two solids share is taken out, and solids that only touch along an edge, or lie in each other, each stay closed. A surface model's faces are turned to look outwards where that closes it. A closed body has a volume and a mass. Open results include source surfaces (open shells, fittings and furniture whose faces do not meet, trees drawn as cards) and unresolved faceted Boolean cuts described under Limits.
- **Looks.** A surface style's colour and transparency become the body's look, under the style's name; an element without a style of its own takes its material's. What the file makes wholly clear is shown at 10 % opacity, so it can still be seen and picked.
- **Structure.** Each storey is a component, in the building's component when the file has several buildings. An element that has parts, or several bodies, is a component in its storey holding them. An element on no storey (the ground, a tree, a footing given to the building) lies in the file's own component, and the model keeps what holds it: the site, or a building. The components are held together by rigid joints, as an imported assembly's are; `component.unlock` releases them.
- **Placement and units.** Coordinates are converted to millimetres and kept where the file places them. Map-conversion offsets and SI or conversion-based map units are converted to metres. A body that lies further from the origin than a design holds is left out with a warning.

What the reader leaves out is reported in the `warnings` of `doc.open`'s reply, by element name; an element whose shape it can't read whole (its body lists an item the file doesn't hold, or a Boolean cut in it is refused) comes in without a shape, with its data. Property and quantity sets IFC4 relates to an element together, as one set of definitions, are each read; one the file doesn't hold is left out and reported.

Profile meshes use constrained caps with the same boundary as their walls, including long, thin profiles and corners on straight edges. An incomplete or non-finite ring is reported rather than silently filling its hole or returning an uncapped solid. Swept disks use the half-angle mitre at a bend; a degenerate path or mitre is reported rather than shrinking the next section. A bend whose mitre reaches past the end of a leg beside it (a bar thicker than its bend is wide) would fold the wall through itself: it is refused, and the warning names the radius that builds.

Loose-edge repair requires matching, oppositely directed boundary edges and does not collapse an existing edge. The edges must also run along each other within the repair distance (0.02 mm) over the shorter one's length, so a lid turned slightly on its box still closes it. Competing ways to fill a missing triangle are left unresolved. Duplicate solids are kept once even when their windings are opposite. If the work limit prevents verifying contact between closed shells, the shells stay separate and the import reports a warning; exhausting the limit is not evidence of contact.

Fragments produced by cutting one solid keep that ownership through later openings and nested Boolean operations. Closed cut fragments are checked for partial internal contacts before accepting their combined boundary; this additional merging is not applied to independent source items. A later cavity stays with its cut solid, separate from any sibling that fills the cavity. Contact uses the existing corner precision, not the looser open-edge repair distance, so it does not bridge resolved gaps. A T-junction along an edge shared by touching shells is split into matching segments before those shells are told apart.

If a source face labels a hole as its outer bound, the reader can exchange their roles only after the kernel verifies a planar enclosing ring with every other ring forming a separate hole. The original points are kept, and a warning reports the correction, including corrections to Boolean cutters. A larger ring alone is not proof: crossing, disjoint, touching or non-planar bounds that prevent verification are refused and reported, not guessed.

## Meshes or solids

`representation` chooses what the bodies are:

- `"mesh"` (the default): every body is a triangle mesh, in one MeshImport feature. This is the fastest, and it is what any IFC shape can be. A straight extrusion with openings is cut by the reader itself where that leaves a whole mesh (a wall and its windows), and by the kernel where it doesn't (a thin profile with hundreds of round holes), whose solid is then meshed.
- `"brep"`: an element that is a single straight extrusion (most walls, slabs, beams and columns) is an exact solid, built by the kernel with its openings cut by boolean cuts, so its faces and edges can be picked and used in later features. A round profile is a cylinder and a round hole a cylindrical one. The solids are an Import feature of their own beside the mesh feature, as a KiCad board's substrate is. Every other element stays a mesh, and so does one the kernel can't build (the warning says how many, and why the first was refused). At most 8000 bodies of a file are solids, the first in the file's order and the rest meshes with a warning: the kernel reads no more than 10 000 bodies of one STEP file (the pieces an opening cuts a body into count) and keeps none beyond them, and a solid costs many times what a mesh does.

The bodies are the same either way, under the same names.

The kernel takes openings that run through the same slab of space out together, as one tool (`crates/ifc/src/sweep.rs`, `slabs`, gathers them; `crates/io/src/ifc_in.rs` cuts): every cut goes over the whole body, so a row of a hundred holes cut one by one is a hundred passes over a body that grows with each. An opening that ends less than a micron inside a face of the element, the way it is swept (a recess a file writes with its mouth 5 nm inside the wall's face), is carried out past that face: left as written it would be a skin as thin over the recess, or a cavity no IFC reader can triangulate. Bodies are built side by side, on up to 16 threads.

A large file takes a while, so the import reports how far it is: the operations panel shows one bar over parsing, reading the elements, building the bodies and handing the solids to the kernel, and its red X (for an agent, `ui.operations` with `cancel`) stops it at the next check, which every step of the reader and the build makes every few elements. Nothing is opened, and the operation ends `cancelled` (the reader's own error is `IFC import cancelled`). The kernel's writing of the finished solids as one STEP file is a single step and cannot be interrupted.

```json
{"command": "doc.open", "params": {"path": "house.ifc", "representation": "brep"}}
```

The reply's `ifc` says how the file came in: `{"elements": 1013, "storeys": 5, "meshes": 714, "solids": 401}`.

Solids cost time: each is built and cut by the kernel, written as STEP and read back as the Import feature's body. Measured on one machine (16 threads), release build, without a window, the middle of three runs:

| File | Elements | `mesh` | `brep` | Solids |
|---|---|---|---|---|
| A house, 2 MB | 60 | 0.2 s | 0.3 s | 31 |
| A two-flat house, 2 MB | 218 | 0.2 s | 1.1 s | 156 |
| Terraced houses, 14 MB | 1013 | 1.1 s | 2.8 s | 401 |
| A structural model, 11 MB | 4150 | 1.3 s | 7.6 s | 402 |
| A castle, 50 MB | 3621 | 2.6 s | 5.6 s | 548 |
| A building services model, 28 MB | 6824 | 3.1 s | 20 s | 3766 |
| A cold-formed steel frame, 8 MB: 113 profiles with 2656 punched holes | 919 | 35 s | 39 s | 216 |

The last is the costly kind either way: its profiles are cut by the kernel for the meshes too, as the reader's own cutting leaves a thousand of the holes out.

## The building model

The design keeps what the file says beyond shape (`Document::ifc`, saved with the design under `"ifc"`): the project, site, buildings and storeys, the materials and layer sets, and for every element its class, IFC GlobalId, predefined type, storey, the element it is a part of, material or layer set, property sets, named quantities and openings. Two layer sets of one name with different layers stay two: the second is named with `-2` (`External-2`); one with the same layers shares the first one's name. Standard predefined types are exported in their class's enum when the target schema supports them; custom names and newer-schema types remain in `ObjectType`. Named quantity sets take precedence over the summary on export, so GrossVolume is not renamed NetVolume. IFC4X3 uses its numeric quantity type for fractional counts. An element knows the bodies that show it by their names, and follows a body that is renamed. An element whose bodies are deleted stays in the model, without a shape.

To inspect an imported element, right-click its body in the Browser or viewport and choose **IFC Properties**, next to **Properties**. Click **IFC class** to search for a physical occurrence such as `IfcWindow` or `IfcPipeSegment`. **Predefined type** lists only values allowed on that occurrence in the selected schema: for example `SKYLIGHT` for an IFC4 window. A type object's values are not occurrence values: an IFC2X3 window has no such dropdown. `USERDEFINED` requires an **ObjectType** name; **Not specified** leaves an optional attribute unset and is not the same as `NOTDEFINED`. The schema initially follows the imported classification (IFC4 for older designs); changing the picker schema does not change the export dialog's target schema.

The offline catalogue is generated from the [buildingSMART released schemas](https://technical.buildingsmart.org/standards/ifc/ifc-schema-specifications/) for IFC2X3 TC1, IFC4 ADD2 TC1 and IFC4.3 ADD2. It includes concrete physical `IfcElement` occurrences, not type objects, virtual elements or host-dependent features such as opening elements. When a class requires numeric engineering attributes, the picker first fills them from the imported class attributes or unambiguous, matching typed properties and quantities, then shows editable fields for anything still missing; it does not invent dimensions. StandardCase and ElementedCase classes (`IfcWallStandardCase`, `IfcSlabElementedCase` and the like) are kept as a file gives them but are not offered: IFC4 and IFC4.3 deprecate them ("may be imported, shall not be exported"), and IFC2X3's `IfcWallStandardCase` needs an `IfcMaterialLayerSetUsage`, an `Axis` curve and a `SweptSolid` body, which SolidCraft does not keep. Export writes such an element as its supertype (`IfcWall`) with the same predefined type, `ObjectType`, material association and decomposition. Editing the class, predefined type or `ObjectType` of such an element changes it to the supertype. An explicit selection is written as the actual STEP entity and enum, or export refuses an incompatible target instead of substituting a proxy. For unedited imports that cannot be represented, the historical family mapping still applies.

**Material association** shows what the element is made of, as export relates it with `IfcRelAssociatesMaterial`: its layer set (with the number of layers and total thickness; expand **Layers** to see each material and thickness) or its material. Choose another layer set or material of the model, or **New material…** to name one the model gets. Changing only the material association keeps the imported classification as it is.

Below the saved properties, **Standard IFC property sets** lists buildingSMART property sets applicable to the selected occurrence class and schema. Choose a set and property to see its definition and IFC data type, then add a value. Boolean and enumerated properties use constrained choices; simple text and numeric values are entered directly. Complex property forms the editor cannot represent remain visible but cannot be added. Standard single values and enumerations are exported with their schema-defined IFC types; a whole number fits a count in every schema. A value its standard type cannot hold, such as a range or list read from a file as text or an enumeration value outside the list, is exported with the type it was read with instead of stopping the export. This is a catalogue of standard definitions, not a project requirement: IFC itself does not require every listed property, and project-specific IDS or data standards may impose additional requirements.

**Apply** changes a class, subtype, required class attributes and the material association together in one undo step; **Cancel** leaves the model alone. Reclassification does not rename a body, convert its geometry, or rewrite its property sets or quantities. To change a property value instead, expand its set and choose **Edit**. Measured values show their units; named quantities are read-only. Save the `.sc` design to keep edits or export a new IFC to share them. The original IFC is not modified.

The inspector's **Geometry (calculated from shape)** section measures the current body geometry and shows each body's overall dimensions, surface area and, for closed bodies, solid volume. These are calculated display values, not IFC quantity-set values. IFC `Qto_*` quantities are shown separately when the imported file contains them; they are not replaced by the calculated measurements.

The offline property-set catalogue is generated from buildingSMART's published PSD XML definitions for [IFC2X3 and IFC4](https://github.com/buildingSMART/IFC4.x-development/tree/0f1c7acb287740d7d40e2d0021c216a9cdf638ab/reference_schemas) and the [IFC4.3 ADD2 release](https://github.com/buildingSMART/Standards-builds/blob/d31dbd81dd1b8b2895090d75c5eea76e55794249/IFC/RELEASE/IFC4_3/HTML/annex-a-psd.zip). It includes occurrence-driven and type-driven-override sets applicable to concrete physical occurrence classes; type-only sets are not offered because SolidCraft does not yet model IFC type objects. Some complex property value forms are listed for reference but cannot currently be authored.

These commands also read and change the building model, including elements with no selectable body:

- `ifc.model` → the project, site, buildings, storeys (with their elevations and element counts), materials, layer sets (`layer_sets`, by name), and how many elements there are of each class; `elements: true` lists every element with its GlobalId, name, class, storey and bodies.
- `ifc.element` with `body` (a body's name) or `id` (a GlobalId) → what the model says about that element: name, class, storey (or `held_by`: `site` or a building, for one on no storey), material, layer set (`layer_set`, by name) and its layers, bodies, property sets (`{set: {property: value}}`), summary quantities and `quantity_sets` (`{set: {quantity: value}}`). Named quantities keep NetVolume and GrossVolume separate; lengths, areas and volumes use millimetres, masses grams and counts no unit.
- `ifc.property.set` with `body` or `id`, `set`, `name` and `value` sets, changes or removes (`value: null`) a property, in one undo step. An omitted `value` is an error and leaves the design unchanged, including when parameter checking is off. A property set the element doesn't have is made; a number given to a property that holds a length, an area, a volume or a mass stays one.
- `ifc.class.set` with `body` or `id`, `schema`, `entity`, optional `subtype` and `object_type` sets the exact classification. Schema-required numeric attributes go in `required_attributes` in canonical model units (mm or mm²); values already present in the IFC classification, matching typed properties, or matching typed quantities are prefilled when available. `material` associates a material (one the model lacks is added to it) and `layer_set` one of the model's layer sets, replacing the element's previous association; give at most one of them. With the element's current classification and only `material` or `layer_set`, the classification stays as the file gave it. StandardCase and ElementedCase entities are refused as a new classification. For example `{"body":"Wall-012","schema":"ifc4","entity":"IfcPipeSegment","subtype":"RIGIDSEGMENT"}`. `ifc.element` reports the exact `entity` when known, alongside the broader `class`.

```json
{"command": "ifc.property.set", "params": {"body": "Wall-012", "set": "Pset_WallCommon", "name": "FireRating", "value": "REI 60"}}
```

A design that was not opened from an IFC file has no building model; these commands refuse it.

## Export

`file.export` writes the whole design as one IFC file: the building model with each element's shape as its bodies are now, where the assembly places them, in the looks the design shows them in. A property changed with `ifc.property.set`, a body that was moved, cut or recoloured, all go out as they are; GlobalIds are kept, so another tool recognises the elements. An element whose bodies are gone is written without a shape. A body no element shows (one modelled in SolidCraft, or any body of a design that never was an IFC file) is written as a building element proxy under its own name. Its GlobalId is allocated once, after a successful export, and kept in the design's `ifc_proxy_ids`, keyed by the producing feature, its body slot (or frame sketch line) and the complete occurrence path, not by labels. Save the design after its first export to retain those identities across reopen. Renaming the body, component or design keeps its identity; separate placements have separate IDs. A design that never was an IFC file is given a project GlobalId at its first export, kept with those identities: the file's other generated IDs follow from it, so two designs of one name share no IFC id. Undo, redo and going back to a checkpoint keep the identities of bodies that are still the same objects. A failed export changes neither the existing file nor the design's identities.

Each product's geometry is written relative to a point on that product. Its `IfcLocalPlacement` carries the translation, so parts of a product keep their spacing and the model opens in the same world position. Map conversion is unchanged. This does not restore the placement axes of the original file.

The project owns the root `Model` representation context. Product shapes, including shapes inside representation maps, use its `Body` subcontext (`MODEL_VIEW`). Map conversions refer to the root, not to the subcontext.

Native CAD solids are written as `IfcAdvancedBrep` (or `IfcAdvancedBrepWithVoids` for a solid with a cavity) in IFC4 and IFC4X3. Planes, cylinders, spheres and tori keep their elementary surfaces; conical and revolved faces use the kernel's exact B-spline surface and its trims rather than tessellation. Native geometry goes through the kernel's `Exchange::step_brep_with_forms` interface and router, not the retired `services::step` adapter. Edges carry their 3D curve only, as the advanced-face rules ask. A solid whose geometry or topology cannot be represented still falls back to a mesh without affecting other solids. The normal export reply's `warnings` names that body and the extraction failure; expected IFC2X3 tessellation and sources already stored as meshes do not produce this warning.

Meshes are written as the flat faces their triangles tile: triangles that meet edge to edge on one plane and face the same way are joined into one polygon, with holes where they ring other faces, so a wall's side is one face rather than dozens of triangles; curved surfaces keep their facets. A corner may lie up to 0.0001 mm off the plane fitted to its face, and corners nearer each other than that count as one while faces are found; the file declares a precision of 0.001 mm. Mesh bodies use `IfcPolygonalFaceSet` in those schemas (`IfcTriangulatedFaceSet` where no triangles could be joined); their `Closed` attribute is written explicitly, true only when every connected component is a closed, consistently oriented manifold, so an open surface is not mistaken for a solid by a reader. IFC2X3 has no advanced B-rep representation, so native solids are tessellated; closed mesh components are written as faceted breps and open surfaces as shell-based surface models, with the same polygonal faces (holes as `IfcFaceBound`). Separate connected components remain separate shapes. `quality` (`standard`, `fine`, `finest`) controls tessellation only where the selected schema or source body requires a mesh. Alternatively, `chord` sets one tolerance in mm (0.001 to 1000); supplying both is refused. IFC exports the whole model, so `bodies` is refused.

A frame and its glass share one `Body` representation even when the frame is a solid and the glass is an open surface; their styles remain separate. Where pieces of a frame touch along its front, the front is still one face round the opening. Each face is written on its own solid's corners, so solids that only touch stay as far apart as the mesh keeps them. Where a joined outline would cross or touch itself, run back along itself, or come nearer itself than the declared precision, the exporter first leaves out the triangles along the face's edge that are thinner than that precision, writing them beside the face as they are, and otherwise keeps the face's triangles, rather than write a face that a reader could fill across the opening or turn the wrong way.

Planarity and boundary separation are checked on the coordinates actually written, not just the nearby representatives used to discover connectivity. Profile areas and winding are computed about a local origin, so translating a small profile far from the origin does not cancel its area.

Products with `IfcLocalPlacement` and 3D axis placements are positioned on import. Grid and linear placements are not yet resolved; affected elements are retained without geometry and reported in `issues` rather than placed at the origin.

An `IfcBlock` starts at its placed corner and extends along its positive local axes. It is read as a rectangular extrusion, both on its own and as a Boolean operand. Standard `Qto_` quantity sets are exported with `MethodOfMeasurement = 'BaseQuantities'`; other sets are not assigned this method. In IFC4X3 the storey's height is written in its placement, not in the deprecated `Elevation` attribute. If the attribute is absent on import, the height is measured in the building's frame. This does not change product positions.

## Limits

- IFC2X3 and mesh-only bodies do not gain exact curved faces on export.
- A mesh face whose corners lie more than 0.0001 mm off one plane, as some faces of imported roof layers and other imported objects do, may not be joined into one: it is written in several pieces, some of them single triangles, and a viewer draws the edges between them.
- Reader interoperability: IfcOpenShell 0.9.0.post1 tessellates the rational B-spline surfaces in the cone and revolution samples below as if their weights were all one. Dimensions or volumes measured from that reader's triangles can therefore differ from the exact IFC shape. Its EXPRESS evaluator also throws a type error in `IfcSurfaceWeightsPositive` on those samples; this is not a passing validation report.
- As a mesh, a round column or pipe is a prism of 36 sides; as a solid it is a cylinder. Other curves (arcs in a profile's outline, ellipses) are sampled in both.
- An advanced brep with curved faces is read by the kernel one element at a time, without SMLib's check (it is only meshed). On a file with many of them that is a large part of the import: a 110 MB house model with 80 such elements among its 5115 advanced breps took 18 s here; read by their edges alone it took 13 s, with 3 bodies fewer and 84 warnings.
- An element made of several solids, or given as faces, is a mesh in both representations: only a single straight extrusion is an exact solid.
- Solids that lie in each other (a duct fitting given as overlapping boxes) are each kept whole; the body's volume is then their sum, not their union's.
- An element its openings cut apart is a body for each piece; written out and opened again it is one body of the same shape: a file has no word for which of an element's shapes go together.
- Only the end of an opening along its sweep is carried out past the face it all but reaches; an outline that ends a hair short of an edge of the element is cut as the file gives it, and leaves a sliver that thin.
- A solid with another taken away that is no prism (`IfcBooleanResult` with a faceted body) is worked out by the IFC crate's source-facet subtraction (`../crates/ifc/src/faceted_exchange/difference.rs`), not the kernel's B-rep Boolean operations; where the two have faces in one plane that overlap in part, the result may stay open.
- Some half-space-clipped profiles remain open in both import modes even when the source describes a closed solid. These meshes have no reported volume or mass.
- Of an element made of constituents (`IfcMaterialConstituentSet`: a window's frame and glazing) the first one's material is the element's.
- Spaces, zones, grids and annotations are not imported.
- There is no window for the building model yet: `ifc.model`, `ifc.element` and `ifc.property.set` are commands (scripts, the control channel, MCP).
- In the desktop app, File → Open asks for the **Elements** as **Mesh bodies** or **Solids where possible**; the command-line `doc.open` default is meshes and can be changed with `representation`. The Export IFC… dialog lets you choose the output schema.

## Checking files of your own

The [buildingSMART IFC Validation Service](https://technical.buildingsmart.org/services/validation-service/) can check an individual exported file against the standard. To generate synthetic IFC4 and IFC4X3 samples (a cone and a curved revolution), set `IFC_VALIDATION_DIR` to an existing output folder and run `cargo test -p solidcraft-io --lib cone_and_curved_revolution_keep_their_exact_faces`. This writes the samples locally; it uploads nothing. A passing file report is not buildingSMART software certification; no certification is claimed for this exporter.

For these two samples the service reported valid STEP syntax and normative IFC rules. After the `Body` subcontext change it no longer reported `GEM052`. It still reported `GRF003` (these samples have no CRS) and an invalid schema result: `IfcRationalBSplineSurfaceWithKnots.WeightValuesGreaterZero` raised a list/integer type error on two surfaces in each file. All 54 weights in each sample were positive. IfcOpenShell 0.9.0.post1's EXPRESS rules raise the same error locally for a minimal rational surface with positive weights that IfcOpenShell itself wrote, so the error comes from the rule evaluator, not from these weights. These results concern those files, not all exports.

For a broader local check, run the [round-trip matrix](../tools/ifc-validation/roundtrip.py)
with a built SolidCraft CLI and a new output directory. In a separate Python environment
with `ifcopenshell`, `numpy` and `pytest` installed (the EXPRESS rule runner needs pytest):

```sh
python tools/ifc-validation/roundtrip.py --cli target/debug/solidcraft-cli --out ifc-roundtrip-results
```

On Windows pass the `.exe` path. The matrix generates four independent IFC inputs and
two STL inputs, and uses seven synthetic STEP parts from the repository. It validates the
IFC inputs before opening them, exercises both IFC import modes and all three output schemas,
and checks 54 exports including tessellation quality variants. It compares geometry in world
coordinates (bounds within 0.1 mm, volume within 1% for closed bodies), checks BIM data and
georeferencing, and runs IfcOpenShell's schema and EXPRESS rules. It also checks two specific
record requirements: the measurement method on `Qto_` sets and the omission of `Elevation`
on IFC4X3 storeys. These checks are not a full implementation of the buildingSMART rules. The CSV and JSON reports
record findings and export warnings separately. A finding produces a nonzero exit; a missing
body is a finding even in a schema-valid file. Nothing is uploaded.

On the 2026-12-02 matrix run (IfcOpenShell 0.9.0.post1), SolidCraft wrote all 54
files; 52 had no local schema/EXPRESS finding and 43 passed all comparisons. All 18
class-catalog conversions passed, including the documented target-class mappings.
Six mixed-model conversions retained an element's data but not its shape: its Boolean
operands were `IfcBlock`, which that version of the importer reported as unsupported. The corresponding
faceted cavity and the wall opening survived. For the two IFC4/IFC4X3 cone exports, the
reader's mesh exceeded the volume tolerance and the weight rule raised the error above.
For the two dome exports the reader tessellated only the base, despite a spherical face
in the file. The remaining finding was a deliberately coarse IFC2X3 cylinder (`chord`
0.2 mm): its faceted volume was 1.49% below the reference. It honours that setting: its
24 vertices lie on the 10 mm radius and its facets are at most 0.177 mm inside the surface,
so its 140.4 mm³ deficit is below the 502.7 mm³ that 0.2 mm allows over the 2513.3 mm²
surface. These are interoperability
measurements, not proof that the exact surfaces in the files have those volumes.
IfcOpenShell 0.9.0.post1 (source `b5e509b`) builds an advanced face's B-spline surface
without its weights (`src/ifcgeom/kernels/opencascade/face.cpp`), so it reads the exact
cone as a non-rational surface up to about 0.6 mm outside it. Its `IfcSphericalSurface`
mapping returns no surface (`src/ifcgeom/mapping/IfcSphericalSurface.cpp`), so it drops
the dome's spherical face.

Six of those outputs (catalog and mixed model in each schema) were also checked by
buildingSMART: all passed STEP syntax and schema; only the IFC2X3 and IFC4 catalogs
passed normative rules. `QTY001` flagged the missing `BaseQuantities` method on the mixed
models' standard quantity set. `IFC102` flagged the deprecated storey elevation attribute
in both IFC4X3 outputs. These checks do not compare a file with its source geometry.

After the fixes, the same 54 exports were repeated locally using the original input files
(including their GlobalIds). All six mixed-model conversions preserved the closed block
with its internal cavity: net volume 0.784 m³, surface area 8.16 m², and world bounds
(40, 2, 1) to (41, 3, 2) m. All six `Qto_` sets had the required measurement method,
and all eight exported IFC4X3 storeys omitted `Elevation`. In total, 49/54 passed all
local comparisons and 52/54 passed schema/EXPRESS. The two cone, two dome and one
coarse-cylinder findings were unchanged. The same six outputs, corrected, were checked
by buildingSMART again on 2026-12-02: all six passed STEP syntax, schema and normative IFC
rules, with no `QTY001` or `IFC102` result. Industry practices reported `GRF003` for the
IFC4 and IFC4X3 catalogs, which have no CRS. These reports cover only those six files.

The committed regressions check malformed profiles and their warnings, verified face-bound repairs (including Boolean cutters), shell ownership, all three schema round trips, document metadata and saving and reopening all-solid imports. Closure is checked on each owning body: a cavity and a separate sibling filling it have coincident surfaces, not one manifold boundary. Run the IFC, application and UI integration tests together with:

```sh
cargo nextest run --locked --cargo-profile ci --profile ci -p solidcraft-ifc -p solidcraft-io -p solidcraft-doc -p solidcraft-engine -p solidcraft-kernel -p solidcraft-cli -p solidcraft-ui-egui -E 'package(=solidcraft-ifc) | test(ifc) | test(a_read_without_the_check_keeps_the_part_its_check_fails_as_read)'
```

Two ignored tests take files from the environment and print what they make of them:

```sh
# Every body of every file: how many are closed, and why the others are not.
IFC_CORPUS=<folder of .ifc files, or files with ; between> cargo test --release -p solidcraft-ifc --test corpus -- --ignored --nocapture
# How long one file takes as meshes and as solids, with the kernel, and where each step of the import begins.
IFC_BENCH=<file.ifc> cargo test --release -p solidcraft-io --lib ifc_in -- --ignored --nocapture
```

## Where the code is

IFC decodes the schema, units, relationships and analytic-curve provenance. Its
`faceted_exchange` modules handle IFC placements, sampled curves, profile construction,
source bounds and sweep preparation.
Opening selection uses the bounds of the swept source profile, not a display triangulation.
Edge-connected shell classification is structural and lives in `solidcore_record::facets`,
exposed through `solidcraft_kernel::services::faceted_exchange`. Kernel input values come through
`solidcraft_kernel::api`; the IFC crate has no direct dependency on a solidcore crate.
General mesh orientation, connected shells and cavity ownership are shared with mesh repair
in SolidCore's `faceted_exchange::orientation`. IFC additionally refuses contradictory sheet
winding; its element joining, source-facet subtraction and sweeps stay in the IFC crate.
On export, SolidCore joins coplanar source triangles at the precision written in the IFC
context; open sheets, thin rims and unresolved rings keep their source facets. IFC selects
the schema representation and writes the records. A geometry refusal aborts the export
and identifies the element rather than writing it without a shape.

An enclosed Boolean cut keeps its inward-facing shell with its host. A sibling item that
fills the cavity remains a separate body of the same element, even if it has the same
style. The design remembers which imported body owns the void; nesting or reversed facet
winding alone does not turn a separate part (for example one part of a fastener) into a
cutter. For a faceted body with an owned cavity, all three schemas write the outer solid
minus its voids as an `IfcCsgSolid`; internal decomposition faces are not exported.

On import, IFC uses the kernel's mesh and face triangulation services. The swept-disk tubes,
element mesh repairs and Boolean operations specific to IFC live in `crates/ifc/src/faceted_exchange`.
The IFC adapter (`crates/ifc/src/csg.rs`) chooses what to cut and sets the operand and work limits.
Exceeding either is a refusal, not an empty solid.

Sweep meshing returns a typed refusal for an invalid boundary. Exact circular profiles are checked against the design's coordinate limit using their placed analytic extrema, not only their sample points. Cavity ownership uses referenced shell vertices; unused positions do not change which solid owns a void. Coplanar overlap repair visits candidates lazily rather than storing a quadratic table of facet pairs.

| What | Where |
|---|---|
| The building model, IFC schema mapping and serialization | `crates/ifc` |
| Shared ISO 10303-21 parsing; IFC record adaptation | `solidcore_record::step::p21`; `crates/ifc/src/step.rs` |
| Advanced breps with curved faces, read by the kernel's STEP reader | `crates/ifc/src/advanced.rs` |
| Source meshes, their measures and triangulation of source faces | `solidcore::faceted_exchange::{mesh, triangulate}` |
| An element's parts joined into closed meshes | `crates/ifc/src/faceted_exchange/mend.rs` |
| Source-facet subtraction; precision-aware reconstruction of export faces | `crates/ifc/src/faceted_exchange/difference.rs`; `solidcore::faceted_exchange::{faces, boundary, mesh}` |
| The Cancel and progress a running import is given | `crates/ifc/src/watch.rs`; `crates/io/src/ifc_in.rs` (`Watched`) puts the kernel's watch in its place, all steps on one bar |
| Elements → bodies, storeys → components, the kernel-built solids | `crates/ifc/src/bodies.rs`, `crates/ifc/src/faceted_exchange/sweep.rs` (source extrusion and opening sweeps), `crates/io/src/ifc_in.rs` |
| Design → IFC | `crates/io/src/ifc_out.rs` |
| The model in the design (`Document::ifc`), following body renames | `crates/doc/src/ifc.rs` |
| `doc.open` for `.ifc`, `file.export`, `ifc.model`, `ifc.element`, `ifc.property.set` | `crates/engine/src/cmd/ifc.rs`, schemas in `crates/engine/src/schema/ifc.rs` |
