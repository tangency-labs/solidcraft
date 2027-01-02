# Glossary

This page sets SolidCraft's **ubiquitous language**: one agreed term for each idea, defined once
and used the same way in labels, command ids, parameter keys, the design file, the docs, the MCP
tools and every translation.

Two rules apply:

- **One idea, one term.** When this page names a term for an idea, use that term, not a
  synonym.
- **One term, one idea.** A word that means two things gets two qualified terms (for example
  *construction entity* and *construction plane*), and each meaning gets its own entry in the
  message catalogues.

A pull request that adds a new idea (a command, a parameter, a file key, a panel) adds its term
here. A pull request that renames a label, id or key to match this page keeps the old id or key
working as an alias and lists it in `docs/compatibility.md`.

## How an entry reads

Each entry gives the term and a **definition**: one short sentence in plain technical English
that could replace the term in a sentence. It names no product and doesn't use the term to define
itself, in the way ISO 704 and ISO 10241-1 describe for terminology. A note follows, with the
context:

- **In SolidCraft:** the command ids, parameter keys and design-file keys that use the term.
- **Don't use:** the other words for the same idea.
- **Elsewhere:** general names that people coming from other CAD software may know.
- **For translators:** what the term must not be confused with.

Some of the ids and labels below still use a word this page says not to use. They change in
later pull requests, one topic at a time, each pointing at its entry here.

## Terms

### 2D Timeline

A view of the timeline that draws each feature in the row of the component it changes, with one
column for each step.

- **In SolidCraft:** the chevron in the bottom History's header (`timeline_2d`) and the options
  behind its settings button (`timeline_2d_*`); its two parts are the *modeling track* and the *assembly track*.
- **Don't use:** 2D history, matrix timeline.
- **Elsewhere:** multi-track timeline.
- **For translators:** not a 2D sketch. Keep "2D" as written.

### 3D Brush

A tool for drawing and erasing freehand strokes in the 3D view.

- **In SolidCraft:** `sketch.brush_3d` starts the tool or adds a stroke by command.
  `sketch.erase_ink` erases strokes by command.
- **For translators:** a sketching tool for ideas and annotations.

### abbe number

Number measuring optical dispersion as `(nd - 1) / (nF - nC)` at the Fraunhofer d, F and C wavelengths.

- **In SolidCraft:** Glass `model.dispersion.abbe_number`; larger values give less chromatic dispersion.
- **For translators:** an optical material quantity, not a sample or photon count.

### airfoil

The cross-section shape of a wing, blade or fin, published as points along its outline with the
chord running from 0 to 1.

A file of those points (`.dat`, in the Selig or the Lednicer layout) is inserted into a sketch as
one fit point spline through every point, scaled to the chord. The *chord* is the straight line
from the leading edge (the nose) to the trailing edge; the *trailing edge* is open when the file's
first and last point are apart, and a line then closes the profile.

- **In SolidCraft:** `sketch.insert_airfoil`; its `chord`, `pivot`, `flip` and `format` keys; the
  reply's `trailing_edge`, `te_gap`, `deviation` and `bulge`.
- **Don't use:** profile (a sketch's closed region), section (a loft's or a view's), wing shape.
- **Elsewhere:** aerofoil (UK), airfoil section, foil.
- **For translators:** the aerodynamic shape, not a sketch profile and not a loft section; UK
  English says aerofoil.

### appearance

How a body, face or component looks on screen and in renders.

An appearance sets colour and surface finish only. It has no effect on mass or strength. Compare
*material*, *display opacity* and *identification colour*.

- **In SolidCraft:** `appearance.assign`, `appearance.library`, `appearance.list`; the
  `appearances` design-file key.
- **Don't use:** look, colour (for the whole appearance), render material.
- **Elsewhere:** appearance, visual material, colour.
- **For translators:** not the physical material.

### assembly track

The part of the 2D Timeline that lists a design's joints in order, with a row for each component.

- **In SolidCraft:** the "Assembly & Joints" heading of the 2D Timeline.
- **Don't use:** joint timeline, assembly history.
- **Elsewhere:** joint track.
- **For translators:** not an assembly, which is a design with several components.

### automatic centre marks

Centre marks, centre lines and bolt circles a drawing view works out from the model each time it
is drawn, when they are on for that view. Its kinds (holes, other round edges, axes seen from the
side, bolt circles, lines through the rows and columns of hole grids) and sizes (a radius range,
the least arc angle) are its own, else its parent view's, else the drawing's. A mark hidden on a view stays hidden when the rule is applied again.

- **In SolidCraft:** `drawing.auto_center_mark.set`, `drawing.auto_center_mark.defaults`,
  `drawing.auto_center_mark.hide`, a view's `centre_marks` and the drawing's `auto_centres`.
- **Elsewhere:** automated centerlines.
- **For translators:** not manual centre marks, which are placed one by one.

### base feature

A timeline feature that holds bodies as fixed B-rep, with no steps that rebuild them.

A base feature has no parameters to edit. Its bodies are changed by direct edits after it, such as
Press Pull, Delete Face and Move Face.

- **In SolidCraft:** the Import feature that `file.insert_step` adds, and the one Remove History
  (`body.remove_history`) puts in place of the features that built only that body. Its B-rep is
  kept in the design file as a STEP part of its own.
- **Don't use:** dumb solid, frozen feature.
- **Elsewhere:** base feature, dumb solid, imported body.
- **For translators:** not a base flange of sheet metal, and not a base sketch.

### bend allowance

The flat length a bend takes in a sheet's flat pattern, measured along the bend's neutral axis.

For bend angle θ, inner radius R, thickness T and K-factor K, it is θ · (R + K·T). A press brake
chart often gives it for a 90° bend. Compare *bend deduction*.

- **In SolidCraft:** `allowance_mm` in `sheet.export_bend_table`; the `allowance` value of a sheet
  metal rule's `unfold_method` (Sheet Metal Rules › Unfold › Bend Allowance), with the 90° value
  in `unfold_value`.
- **Elsewhere:** BA.
- **For translators:** a length added for the bend, not a permission or a tolerance.

### bend deduction

How much shorter a sheet's flat blank is than its flange lengths measured to the outside of the
bend.

At 90° it is 2·(R + T) less the bend allowance, for inner radius R and thickness T. A press brake
chart often gives it for a 90° bend. Compare *bend allowance*.

- **In SolidCraft:** the `deduction` value of a sheet metal rule's `unfold_method` (Sheet Metal
  Rules › Unfold › Bend Deduction), with the 90° value in `unfold_value`.
- **Elsewhere:** BD.
- **For translators:** a length taken off the flat blank, not a tax or a logical deduction.

### bend offset

The distance an edge flange's bend is moved out past where its bend position starts it.

The panel the flange stands on grows by the strip between, and so does the flat. A negative bend
offset moves the bend in.

- **In SolidCraft:** the Flange dialog's Bend Offset; `sheet.flange`'s `offset` and the edge
  flange feature's `offset` key.
- **Don't use:** flange offset, bend shift.
- **Elsewhere:** offset (of a flange position).
- **For translators:** not an offset plane, not the Combine offset, and not a sketch offset.

### Bevel edge

A Form edit that lays a band two faces wide along selected cage edges, so that the surface turns
there in a tight round whose size the band's width sets.

Every point keeps its place. Along a straight chain the new points stand beside the edge, on the edges that cross it; where selected edges meet in a corner, a new point can also lie inside a face.
Compare a crease, which makes the edge sharp, and Chamfer and Fillet, which cut the edge of an
exact solid.

- **In SolidCraft:** `form.prototype.topology` with `tool: "bevel_edges"`, `edges` and the width
  in mm as `distance`; **Bevel edge** in the topology section of the Forms panel.
- **Don't use:** chamfer, fillet (those shape the edge of a solid); edge weight.
- **Elsewhere:** bevel, edge bevel, support loops, holding edges.
- **For translators:** not Chamfer and not Fillet; the edge is one of a Form's cage, and the
  result is a round on the surface, not a flat slope.

### bill of materials

The list of the components placed in a design or in one component, with the quantity of each.

It lists every part at any depth, or only the direct children. Each component's *bill of
materials type* decides whether it has a row and whether what it holds is counted.

- **In SolidCraft:** `assembly.bom` ("Bill of Materials") and its window on the INSPECT panel;
  each row's `item`, `part_number` and `count`; a component's `metadata` and `properties`
  design-file keys, which `component.metadata.set` changes.
- **Don't use:** BOM in labels; parts list (for the bill of materials itself).
- **Elsewhere:** bill of materials, BOM, parts list.
- **For translators:** not a parts list on a drawing, which is one table that shows it.

### bill of materials type

The rule that decides whether a component has a row in a bill of materials, and whether what it
holds is counted there.

There are five:

- *normal*, something you make: a row; each occurrence adds one to its quantity.
- *phantom*, something just to group: no row; what it holds counts where it is placed.
- *reference*, something to use as a reference: no row, and nothing inside it counts.
- *purchased*, something you buy: one row; nothing inside it is counted or listed.
- *inseparable*, something made as one piece (welded, glued, riveted and so on): one row; of
  what it holds, only the purchased components are listed, and only in a list of every part.

One occurrence can have a type of its own, which replaces its component's for that occurrence
only.

- **In SolidCraft:** the `bom_type` part property, which `component.metadata.set` changes and
  `component.metadata` reads; `occurrence.bom_type` and an occurrence's `bom_type` design-file
  key; the `bom_type` of each `assembly.bom` row.
- **Don't use:** BOM structure, item type, kind; made (for *normal*: it reads as "already
  made").
- **Elsewhere:** BOM structure, BOM type.
- **For translators:** *normal* here is not the sketch line type, a direction or the display
  quality (see *Words with more than one meaning*); *reference* is not a construction plane;
  *phantom* is not a hidden or see-through display.

### body

One connected solid or surface shape that features create and change.

A design can hold many bodies. A component groups bodies; an occurrence places them.

- **In SolidCraft:** `body.rename`; the `bodies` browser folder; `body_name` parameters.
- **Don't use:** part, solid (for a surface body too), object.
- **Elsewhere:** body, solid body, surface body.
- **For translators:** not a component and not a design.

### browser

The panel that lists the design's components, bodies, sketches, construction planes and joints as
a tree.

- **In SolidCraft:** `browser.group`, `browser.move`, `browser.order`, `browser.visibility`, and the
  other `browser.*` commands.
- **Don't use:** model tree, scene browser, parts browser.
- **Elsewhere:** browser, model tree, feature tree, design tree.
- **For translators:** not the web browser. A language with its own CAD word for the tree may use
  it (in French, *arborescence*), so that "browser" and "web browser" don't share a word. See
  *web browser*.

### caustic

A concentration or structured redistribution of light caused by reflection or refraction.

- **In SolidCraft:** Render job `caustics` controls the photon estimate for point and hard directional sources; finite sources also have camera-path estimates.

### chromatic dispersion

Variation of refractive index with wavelength that can separate colours along refracted paths.

- **In SolidCraft:** Glass `model.dispersion`; the current renderer uses three representative wavelength bands.

### centre line

A patterned line that shows a feature's centre or axis in a drawing view.

The initial command joins two named model points and extends beyond each end by a distance in
paper millimetres. This selection and extent interface is proposed in issue #9419. A centre line
can also run between two straight edges: midway between them when they are parallel, otherwise
halving the angle between them, over the length both edges share.

- **In SolidCraft:** `drawing.center_line.add`, `drawing.center_line.between`,
  `drawing.center_line.inspect`, and the drawing's
  `centre_lines` records.
- **Don't use:** construction line (for this drawing annotation).
- **Elsewhere:** centerline, centreline.
- **For translators:** not a sketch construction entity and not an axis in the model.

### centre mark

Two crossing patterned lines that show the centre of a circular feature in a drawing view.

A manual mark follows a named model edge. Its extension beyond the circle is measured in paper
millimetres, so changing the view scale does not change that extension. Its lines run along the
sheet's axes, or along a straight edge it is aligned to, turning with that edge.

- **In SolidCraft:** `drawing.center_mark.add`, `drawing.center_mark.inspect`,
  `drawing.center_mark.align`, and the drawing's `centre_marks` records.
- **Don't use:** crosshair (for this saved drawing annotation).
- **Elsewhere:** center mark, centermark.
- **For translators:** a mark printed on the drawing, not the mouse pointer.

### centre style

How a drawing draws its centre marks and centre lines, as lengths on paper: how far automatic marks
and lines run past their circle or ends (where the Center Mark and Center Line tools start too), and
the gap between a centre mark's small cross and its arms, with the small cross's size, and the break
each side of a dimension that a centre mark or line crosses. It also says what breaks them: a
dimension's lines and text (the default) or its text only, and whether every other annotation that
carries text breaks them too (`break_at_text`: notes, balloons, GD&T, view labels, detail and section
letters, symbols' text and revision tags). A drawing without a style of its own draws the default.

- **In SolidCraft:** `drawing.center_style.set`, and the drawing's `centre_style`.
- **Elsewhere:** center mark style, centerline style.

### circular symmetry

A Form's repetition of equal sectors around an axis, so that an edit to one sector is copied
turned to all the others.

Each control's partner is the control one sector further around; a control on the axis is its own
partner and moves only along the axis.

- **In SolidCraft:** `form.prototype.make_circular` (`axis` or `line`, `sectors`, `keep`,
  `sector_point`, `tolerance`) sets it up; `form.prototype.inspect` reports `symmetry_axis`; a
  Form's saved `symmetry` carries `circular`.
- **Don't use:** rotational pattern, circular pattern (Circular Pattern copies features),
  radial mirror.
- **Elsewhere:** radial symmetry, rotational symmetry.
- **For translators:** not Circular Pattern, which makes copies; this keeps one Form's sectors
  alike.

### component

A named container of bodies, sketches, construction geometry and other components that can be
placed one or more times.

Each placement of a component is an *occurrence*. Editing a component changes every occurrence
of it.

- **In SolidCraft:** `component.create`, `component.activate`, and the other `component.*`
  commands; the `components` design-file key.
- **Don't use:** part, assembly, sub-assembly (for the component itself; see *subassembly* and
  *linked subassembly* for a component that holds components).
- **Elsewhere:** component, part, sub-assembly.
- **For translators:** not an occurrence.

### constraint

A rule that fixes the relation between sketch entities, such as coincident, parallel or tangent.

A constraint with a value is a *dimension*.

- **In SolidCraft:** `sketch.constraint.coincident`, `sketch.constraint.parallel`, and the other
  `sketch.constraint.*` commands; the `constraint` parameter key; the sketch's `constraints`
  design-file key.
- **Don't use:** relation, condition.
- **Elsewhere:** constraint, geometric constraint, relation.
- **For translators:** a joint between occurrences is not a constraint.

### construction entity

A sketch entity that guides the drawing but isn't part of any profile.

A construction entity can be a line, an arc, a circle or any other curve, and it can carry
constraints and dimensions like any sketch entity.

- **In SolidCraft:** the `construction` parameter of the sketch drawing commands; the
  `construction` field of a sketch curve; the `ui.construction` catalogue entry.
- **Don't use:** "construction" on its own where it could mean a *construction plane*.
- **Elsewhere:** construction line, construction geometry, reference line.
- **For translators:** not a construction plane, axis or point. The browser's Construction folder
  and this line type still share the `Construction` catalogue entry, so German, Korean and Turkish
  show the folder as "construction line".

### construction plane, construction axis, construction point

A plane, axis or point that a feature creates to place other features, and that is not part of
any body.

They are listed together in the browser's *Construction* folder.

- **In SolidCraft:** `construct.plane.offset`, `construct.axis.two_points`,
  `construct.point.vertex`, and the other `construct.*` commands; the CONSTRUCT toolbar panel.
- **Don't use:** "construction" on its own where it could mean a *construction entity*; work plane.
- **Elsewhere:** construction plane, reference plane, datum plane (and axis, point).
- **For translators:** not a sketch's construction entity.

### continuous member

One physical length of structural stock following a connected tangent path of straight lines
and circular bends.

- **In SolidCraft:** `frame.member` with `continuous: true`; the selected curves are saved in
  path order and produce one body, with its name pinned to the feature's `$path` key.
- **For translators:** a member group can contain several separate stock pieces; selecting a
  group does not join those pieces into one length of stock.

### cope

A shaped member end that fits against the outside of one or more mating members.

- **In SolidCraft:** `frame.cope` saves the round-tube member, mating members and original path
  end in a `FrameCope` feature. The mating bores do not leave material inside the joint.
- **Elsewhere:** fishmouth, saddle cut, tube notch.
- **For translators:** a physical end treatment, rather than a drawing of nominal uncut stock.

### cope template

A full-size development of a member's actual end-cut profile onto its outer cylindrical surface.

- **In SolidCraft:** `frame.export_cope_dxf` writes a millimetre DXF with an explicit seam,
  axial datum, inward direction and scale check.
- **For translators:** a printable cutting guide; it does not flatten the tube's bends.

### curve

A sketch entity that is not a point: a line, an arc, a circle, an ellipse, a spline or a conic.

- **In SolidCraft:** the sketch's `curves` design-file key; curve ids in parameters such as `path`.
- **Don't use:** geometry, edge (for a sketch curve).
- **Elsewhere:** curve, sketch curve, segment.
- **For translators:** not an edge of a body.

### datum identifier

A letter designation that names a reference used in a geometrical tolerance specification.

- **In SolidCraft:** `solidcraft_geom::gdt::DatumIdentifier` is a boxed label;
  `DatumReference::identifier` names a reference in a frame. On a drawing, the **Datum Feature**
  tool and `drawing.gdt.datum.add` attach one to what a view shows, with its filled triangle
  (`solidcraft_doc::drawing::gdt::DatumFeature`); a frame's datum letters are those of the
  drawing's datum features.
- **Don't use:** construction plane (for the designation).
- **For translators:** the letters identify the reference; they are not the reference geometry.

### design

The model that is open in SolidCraft: its timeline, components, bodies, sketches, parameters and
settings.

A design is saved as a *design file*.

- **In SolidCraft:** `file.new` ("New Design"), `document.units` ("Change Design Units"),
  `document.metadata` ("Design Properties"), `doc.open`, `doc.recover`.
- **Don't use:** document, doc, project, file (for the model itself), part.
- **Elsewhere:** design, document, model, part file, assembly file.
- **For translators:** not the *Project* design property and not the sketch Project command.

### design file

A file in which SolidCraft saves one design, with the `.sc` extension (`.solidcraft` in earlier releases; those files still open).

- **In SolidCraft:** `file.save`, `file.save_as`, `doc.open`; the `solidcraft/N` format tag.
- **Don't use:** document, project file.
- **Elsewhere:** design file, model file.
- **For translators:** "file" is only for what is on disk: opening, saving, importing and
  exporting.

### diametral taper

The change in diameter divided by the distance along the axis of a turned part.
A 1:10 taper changes the diameter by 1 mm and the radius by 0.5 mm over 10 mm.

- **In SolidCraft:** Sketch Dimension (`sketch.dimension`) between a profile line and its axis.

### dimension

A constraint that sets a size, such as a length, a distance, an angle or a radius, by its value.

A dimension can drive the sketch, or be driven by it and only show the value.

- **In SolidCraft:** `sketch.dimension`, `sketch.dimension_text`, `sketch.toggle_driven`; a
  dimension's id is a constraint id.
- **Don't use:** measurement (for a dimension), size.
- **Elsewhere:** dimension, dimensional constraint, driving dimension.
- **For translators:** not a drawing dimension and not a measured value.

### display opacity

How opaque a body or component is drawn in the modelling view, in percent of what its appearance
says. It changes no appearance, and renders and exports do not use it. Compare *appearance*, whose
own opacity is part of how the body looks everywhere.

- **In SolidCraft:** **Opacity** in the menus of bodies and components, **Toggle See-Through**; `browser.opacity`,
  `browser.see_through`.
- **Don't use:** transparency (the opposite scale), visibility (that is Show/Hide).
- **Elsewhere:** opacity.
- **For translators:** in the menus the word is only *Opacity*.

### dogbone

A round relief, of a router bit's diameter, cut into an inside corner so that a square part seats
where the bit would leave a round.

A dogbone runs the length of the corner edge. Its normal style is centred on the corner's
bisector with its circle through the sharp corner; minimal stops a gap short of the corner.
T-bone: the relief is centred on one wall's line, the longer or the shorter one. At a square
corner it bites that wall only; at a sharper corner it also bites the other wall.

- **In SolidCraft:** the `solid.dogbone` command; its `diameter`, `style` (`normal`, `minimal`,
  `t_bone`), `gap`, `side` (`longer`, `shorter`), `max_angle` and `along` parameters; the
  `dogbone` feature type in a design file.
- **Don't use:** relief cut, corner relief (sheet metal's word for the cut where two flanges meet),
  overcut.
- **Elsewhere:** dog-bone fillet, T-bone, mortise relief.
- **For translators:** not a fillet or a round (those add material or round an edge off); the
  relief removes material beyond the corner.

### edge ring

A row of a Form cage's edges in which each edge lies across a four-sided face from the next.

An edge loop runs along its edges, end to end through their points; an edge ring runs across them,
side by side, and stops at a face with another number of sides, an open border or back at its first
edge.

- **In SolidCraft:** **Select edge ring** in the Forms panel, under **More** in **Selection**
  (`forms.prototype.edge_ring`).
- **Don't use:** edge loop (for this row), parallel edges (exact straight edges of a body).
- **Elsewhere:** edge ring, ring selection.
- **For translators:** not an edge loop and not a ring-shaped body or sketch; a different word from
  the edge loop's.

### Edit by Curve

A Form edit that lays a smooth curve with a few handles through a chain of cage edges; dragging a
handle moves the curve, and the chain's points move with it.

The curve passes through its handles. Each point of the chain keeps its place along the curve (its
share of the chain's length, measured when the tool opens) and its offset from the curve, so
nothing moves before a handle does; on request the points go onto the curve instead. Compare
*Smooth, Even out*, which step points toward their neighbours with no curve to steer them.

- **In SolidCraft:** `form.prototype.edit_curve` with `edges`, `handles` or `positions`, `points`
  and `on_curve`; **Handles**, **Put the points on the curve** and **Reset curve** in its panel.
- **Don't use:** curve deform, lattice; control point for a handle (a control point is a point of
  the cage).
- **Elsewhere:** edit by curve, curve editing of an edge loop, deform along a curve.
- **For translators:** a handle is the point on the curve that is dragged, the word used for the
  handles of a spline; a chain is a run of edges joined end to end, not a chain drive.

### end cap

A plate that closes the open end of a frame member, shaped like the member profile's outer outline
and set in from its edge.

An end cap is a separate body named after its member. Compare a mounting plate, which is
rectangular or round and need not follow the profile.

- **In SolidCraft:** `frame.end_cap`; the `frame_end_cap` design-file key.
- **Don't use:** plug, lid, blank (for the plate).
- **Elsewhere:** end cap, end plate, cap plate.
- **For translators:** a closing plate on a tube's end, not a cap of a sketch or surface.

### equation curve

A sketch curve whose shape comes from formulas over a range of one variable.

It is a fit point spline through fixed points that the formulas place, and they place them again
when the design's parameters change. Compare *spline*, whose points are placed by hand.

- **In SolidCraft:** `sketch.equation_curve`, `sketch.equation_curve.edit`; the `equations`
  design-file key of a sketch; `variable_unit` says whether the variable is a plain number or a
  length like its range.
- **Don't use:** formula curve, function curve, parametric curve (for the command).
- **Elsewhere:** equation-driven curve, curve from equation, function plot.
- **For translators:** "equation" is a mathematical formula, not a balance or an equality constraint.

### feature

One step in the timeline that creates or changes geometry, such as an extrude, a fillet or a
construction plane.

- **In SolidCraft:** `timeline.edit`, `timeline.suppress`, `timeline.reorder`, and the other
  `timeline.*` commands; the `features` design-file key.
- **Don't use:** operation, step (in labels); feature (for something SolidCraft can do in
  general: say *tool* or *capability*).
- **Elsewhere:** feature, operation.
- **For translators:** French uses *fonction* for a timeline feature, so "AI features" had to
  become *fonctionnalités IA*. Translate "feature" only in the timeline sense.

### feature control frame

A compartmented indication of a geometrical characteristic, tolerance and any datum references.

- **In SolidCraft:** `solidcraft_geom::gdt::Frame` stores the selected standard and edition,
  characteristic, tolerance zone, supported modifiers and ordered datum references. It supplies
  validated text and local geometry below the UI. On a drawing, the **Feature Control Frame** tool
  and `drawing.gdt.frame.add` place one on a view, controlling an edge, a face's outline or a size
  dimension (`solidcraft_doc::drawing::gdt::FeatureFrame`). A position or concentricity frame picked
  by a rim or the wall of a whole round hole or boss controls that hole's or boss's axis, as it
  would on its size dimension. On the model the tool controls a face, an edge or a size dimension on
  an annotation plane, which position, concentricity and symmetry need.
- **Elsewhere:** feature control frame; geometrical tolerance indicator in ISO terminology.
- **For translators:** not a dimension's size tolerance or a border around a drawing sheet.

### finger joint

A connection made by alternating rectangular projections on two parts.

- **In SolidCraft:** `solid.finger_joint`; the `FingerJointFeature` timeline feature and its
  `bodies`, `count`, `clearance`, `inverted` and `edge_offset` parameters.
- **Don't use:** dovetail joint.
- **Elsewhere:** box joint, finger joint.
- **For translators:** a woodworking connection, not an anatomical joint.

### flexible occurrence

An occurrence of a linked subassembly that has the joints of the linked design, so that its components move.

Each occurrence of a linked subassembly is flexible or rigid on its own. A flexible occurrence
has its own *pose*.

- **In SolidCraft:** `flexible` on `component.insert_design`, `component.relink` and
  `component.link_mode` (with `occurrence`); **Make Flexible** in the occurrence's menu; the
  `flexible` key of a link's `tree` in the design file.
- **Don't use:** adaptive, unlocked.
- **Elsewhere:** flexible sub-assembly.
- **For translators:** the occurrence is flexible, not the bodies in it.
### folder

One of the browser's fixed sections of a component: Bodies, Sketches, Construction, Joints; or a
named container of features and joints that someone makes in the History.

A fixed folder is part of every component and can't be renamed or removed. A History folder is made
with New Folder, holds features next to each other in the History, and has no effect on the geometry.
A container that someone makes for bodies, sketches or other browser items is a *group*.

- **In SolidCraft:** the `folder` parameter of `browser.group`, `browser.order` and
  `browser.visibility` (`bodies`, `sketches`, `construction`); History folders: `timeline.group` (New
  Folder), `timeline.ungroup`, `timeline.rename_group`, `timeline.move_to_group` (Move to Folder), the
  `timeline_groups` design-file key.
- **Don't use:** feature folder, feature group; folder for a group of browser items.
- **Elsewhere:** folder, group, node.
- **For translators:** not a group and not a folder on disk.

### Form Extrude

A command that starts a Form from one closed, flat profile by moving the profile along the normal
of its plane.

The Form's cage follows the profile until it is sculpted, as a Form Pipe follows its path. Compare
Extrude, which makes an exact solid from a profile; a Form Extrude makes a cage to sculpt.

- **In SolidCraft:** `form.extrude` with `distance`, `symmetric`, `segments`, `layers`,
  `corner_angle` and `caps`; a Form's saved `pipe` record carries `generator: {extrude: …}` beside
  its source.
- **Don't use:** Form sweep, cage extrude (for this command).
- **Elsewhere:** extrude in a freeform or subdivision workspace.
- **For translators:** not Extrude, and not the drag that extrudes faces or edges of a Form's cage.

### Form Loft

A command that starts a Form from two or more closed, flat sections by joining them in their
order.

The Form's surface passes through points set on every section, as a Form Extrude's passes through
points set on its profile, so more segments around follow a curved section more closely. Every
section has as many sharp corners, and the corners of one pair with those of the next. The
Form's cage follows its sections until it is sculpted, as a Form Pipe follows its path. Compare
Loft, which makes an exact solid through profiles; a Form Loft makes a cage to sculpt.

- **In SolidCraft:** `form.loft` with `sections` (2 to 32, each `{sketch, curves?}` or `{body,
  edges?}`), `segments`, `layers`, `corner_angle` and `caps`; a Form's saved `pipe` record keeps
  the first section as its source and carries `generator: {loft: {sections, settings}}` with the
  others.
- **Don't use:** Form blend, Form skin, cage loft (for this command).
- **Elsewhere:** loft in a freeform or subdivision workspace.
- **For translators:** not Loft and not Surface Loft.

### Form Revolve

A command that starts a Form from one profile by turning the profile about an axis in its plane.

The profile is open or closed and lies on one side of the axis. Where it meets the axis the Form
has a *pole*. The Form's cage follows the profile and the axis until it is sculpted, as a Form
Pipe follows its path. Compare Revolve, which makes an exact solid from a profile; a Form Revolve
makes a cage to sculpt.

- **In SolidCraft:** `form.revolve` with the `axis` a Revolve takes (a sketch line, `x`, `y`, `X`,
  `Y`, `Z`, a construction axis, `{origin, dir}` or `{edge|face: [x,y,z]}`), `angle` (positive
  towards the sketch normal's side, as a Revolve turns), `symmetric`, `segments`, `around`,
  `corner_angle` and `caps`; a Form's saved `pipe` record carries `generator: {revolve: …}`
  beside its source, with the axis saved as a Revolve saves its own.
- **Don't use:** Form lathe, Form spin, cage revolve (for this command).
- **Elsewhere:** revolve in a freeform or subdivision workspace.
- **For translators:** not Revolve and not Surface Revolve.

### Form Sweep

A command that starts a Form from one profile by carrying the profile along a path.

The profile stays where it is drawn and the path carries it from its start, turning it as the path
bends; sharp corners of the path are mitred. The Form's cage follows the profile and the path until
it is sculpted, as a Form Pipe follows its path. Compare Sweep, which makes an exact solid from a
profile; a Form Sweep makes a cage to sculpt.

- **In SolidCraft:** `form.sweep` with the profile (`sketch` and `curves`, or `body` and `edges`),
  the path (`path_sketch` and `path_curves`, or `path_body` and `path_edges`), `segments`,
  `along`, `corner_angle`, `twist`, `scale` and `caps`; a Form's saved `pipe` record carries
  `generator: {sweep: {path, settings}}` beside its source.
- **Don't use:** Form Pipe (which runs a round section along a path), cage sweep (for this command).
- **Elsewhere:** sweep in a freeform or subdivision workspace.
- **For translators:** not Sweep and not Form Pipe.

### frozen point

A Form control point that edits of the Form's shape leave where it is.

Freeze marks points, Unfreeze releases them. A drag, a soft selection or a projection holds them;
an edit that would move or remove one is refused. Moving or scaling the whole Form takes them
along, and so does a support that Match or a Form Surface follows.

- **In SolidCraft:** `form.prototype.freeze` with `vertices`, `edges`, `faces`, `all` and
  `freeze`; **Freeze**, **Unfreeze** and **Unfreeze all** in the Forms panel;
  `form.prototype.inspect` and a Form's saved definition report the points as `frozen`.
- **Don't use:** locked point, pinned point, fixed point (a Form Surface's rim is fixed by its
  support).
- **Elsewhere:** freeze, pin.
- **For translators:** not a frozen (suppressed) feature or a frozen view; the point stays editable
  by Unfreeze.

### full round

A fillet that replaces a whole end face with a round tangent to the original end and both sides.
On a bar with parallel sides, the radius is half the distance between the sides.

In SolidCraft, choose **Full round** in Fillet or use `solid.fillet` with `type: full_round`.
The three face picks are a side, the end to round and the opposite side, in that order.

### fullness

How far a surface swells beyond the plain one: 0 is the plain surface, more is fuller, less is
flatter.

On a patch or a boundary surface it moves the middle and leaves the picked edges where they are.

- **In SolidCraft:** the **Fullness** row of Patch and Boundary Surface; the `crown` parameter of
  `surface.patch` and `surface.boundary`, from -0.9 to 3, and of `surface.loft`, one for each end.
- **Don't use:** crown (in the window), tension, tangent weight.
- **Elsewhere:** bulge, crown, tangent length, tangent magnitude.
- **For translators:** how full or rounded the shape is, not how much of something is filled in, and
  not a volume.

### gather radius

Radius of the surface neighbourhood used to estimate illumination from nearby photon hits.

- **In SolidCraft:** Caustics `radius_mm`; smaller values preserve sharper details and require more photons to reduce noise.

### group

A named container that someone makes in the browser to keep items together. The container of
features in the History is a *folder*, though its commands and parameters say `group`.

A group changes only how items are listed. It has no effect on the geometry or the order in which
features are computed.

- **In SolidCraft:** `browser.group`, `browser.ungroup`, `browser.rename_group`; the `browser_groups`
  design-file key. For a History folder: the `group` parameter key and the `groups` parameter of
  `timeline.delete` and `timeline.suppress` (a folder with all its features).
- **Don't use:** folder (for a group of browser items).
- **Elsewhere:** folder, group.
- **For translators:** not a rigid group (a joint), not a fixed browser *folder* and not a
  *sketch group*.

### groove depth

How deep the edges of the parts are cut away to make room for a groove weld.

- **In SolidCraft:** `groove_depth_mm` on a side of a welding symbol, which AWS writes left of the
  weld size: `10(16)`.
- **Don't use:** penetration, weld size (how deep the weld itself reaches).
- **Elsewhere:** depth of groove, depth of bevel, depth of preparation.
- **For translators:** a depth of the cut, not of the weld.

### grow selection, shrink selection

Selection steps that add or take off one layer of neighbouring points, edges or faces of a Form's
cage.

Neighbours are of one kind: points joined by an edge, edges that share a point, faces that share an
edge no third face uses. Shrink takes off what Grow added, as far as the selection's shape allows.

- **In SolidCraft:** **Grow selection** and **Shrink selection** in the Forms panel, under **More** in **Selection**
  (`forms.prototype.grow`, `forms.prototype.shrink`).
- **Don't use:** expand selection (Select connected), soft selection (a falloff, not a selection).
- **Elsewhere:** grow, shrink, select more, select less.
- **For translators:** not soft selection and not a scale of the selected geometry; only which
  elements are selected changes. A layer, not a ring: keep the edge ring's word out of it.

### identification colour

A colour that distinguishes a feature, body or component in the modelling view.

The design saves the colour separately from the *appearance* and *material*. Renders and
exports ignore it.

- **In SolidCraft:** **Identification Color** (`appearance.identification_color`) assigns the colour.
  **Component Colors** (`inspect.colored_components`) shows or hides it in the view.

### inset faces

A Form edit that puts a border of four-sided faces inside the selected cage faces, so that a
smaller area stays in the middle.

- **In SolidCraft:** `form.prototype.topology` with `tool: "inset_faces"`, `faces`, and `distance` or
  `fraction`; Edit Form › Topology tools › Inset faces.
- **Don't use:** offset, shell, or Inset Surface (that one makes a smaller surface body).
- **Elsewhere:** inset, face inset.
- **For translators:** the border lies inside the outline of the faces. This is not an offset: nothing
  is raised, lowered or cut out.

### interleaved grooves

The count of separate helical grooves a thread has wound side by side at an even spacing, each turn
of the thread then advancing that many pitches.

- **In SolidCraft:** the Thread dialog's Interleaved Grooves row; `solid.thread`'s `starts`
  parameter and the thread's `starts` design-file key.
- **Don't use:** starts (as a label: it reads as where the thread starts).
- **Elsewhere:** number of starts, multi-start thread, multiple-start thread, number of leads.
- **For translators:** a count of grooves wound together; not the turns of one groove along the
  thread, and not the end the thread starts from.

### Interpolate

A Form edit that moves control points until the Form's surface passes through the places where
the points were.

A Form's surface lies inside its cage and misses its control points. Interpolate solves for the
cage whose surface passes through them, and tells the largest deviation that remains.

- **In SolidCraft:** `form.prototype.interpolate` with `vertices`; the `interpolate` of its reply
  and of a `form.prototype.tool.preview` reply (`points`, `held`, `moved`, `largest_move`,
  `before`, `deviation`); **Interpolate** in the Forms panel's alignment section.
- **Don't use:** fit (Finish fits CAD surfaces to a Form), snap, pull (Pull moves points onto a
  body), surface points (a choice of which points an edit moves).
- **Elsewhere:** interpolating subdivision, limit-point fitting, pass through points, cage fitting.
- **For translators:** the mathematical term, as in "the curve interpolates its points": the
  surface passes through them. Not a blend between two shapes or two values.

### isophote

A line on a surface along which the angle between the surface and a light direction is the same.

It follows the surface alone, so it stays where it is on the model as the view turns. Where two
faces meet, a line broken at the edge shows that only their positions fit, a line with a corner
that their directions fit too, and a smooth line that their curvature fits as well.

- **In SolidCraft:** the Isophotes stripe pattern in Zebra Analysis's details; `inspect.zebra`
  takes it as `pattern: isophote`, with the light's direction as `light.direction`.
- **Don't use:** contour, light line.
- **Elsewhere:** line of equal brightness.
- **For translators:** a line of equal lighting, not an isocurve (a curve along which one of a
  face's own parameters is constant) and not a contour at one height.

### item number

The number that names a row of a bill of materials, the one a parts list and a balloon show.

Until a bill of materials view is numbered, it is the row's place in the list and can change.
Once the view is numbered it is saved with the row, kept when the row's part number changes, and
a new row takes the next number at its level. A row listed under another reads as both numbers
(2.1).

- **In SolidCraft:** each `assembly.bom` row's `item`, with `provisional`, `locked` and
  `duplicate`; `assembly.bom.renumber` and `assembly.bom.item.set`; the design file's
  `assembly.item_numbers`.
- **Don't use:** position, balloon number, find number; index.
- **Elsewhere:** item number, item, find number, balloon number.
- **For translators:** a label, not a quantity or a count; not a part number.

### kept measurement

A measurement saved with the design by what it measures, not by its number, and measured again
each time it is read. It is lost when a face, an edge or a body it measures is deleted.

- **In SolidCraft:** `measurement.add`, `measurement.list`, `measurement.edit`,
  `measurement.delete`; the `measurements` design-file key.
- **Don't use:** dimension (that drives a sketch or stands on a drawing).
- **Elsewhere:** saved measurement, persistent measurement.
- **For translators:** "kept" in the sense of remembered, not of held to a value.

### key parameter

A named value marked with a star for frequent changes.

- **In SolidCraft:** `parameters.favorite`; the Key parameters band and its compact fields and sliders.
- **Don't use:** favourites as the name of a separate, duplicated list.
- **For translators:** a frequently changed input, not a keyboard key or a database key.

### keyboard profile

A built-in set of another CAD tool's keys, mapped onto SolidCraft's own commands.

A keyboard profile sits under the user's own keys: a key the user changes always wins, and stays
when another keyboard profile is chosen. Each one is a file that maps keys to existing commands,
and it never adds a command. It is an app setting, not part of a design, and a settings profile
carries the chosen one.

- **In SolidCraft:** Preferences › Shortcuts › Keyboard profile; the `keyboard_profile`
  preference; the files in `crates/ui-egui/keyboard-profiles/`.
- **Don't use:** keymap, key scheme, preset (for the set of keys).
- **Elsewhere:** keyboard profile, keyboard scheme, keymap.
- **For translators:** a set of keyboard shortcuts, not a settings profile, a sketch profile or a
  frame profile (see *Words with more than one meaning*, "Profile").

### lay

The predominant pattern or direction of marks left on a manufactured surface.

- **In SolidCraft:** `solidcraft_geom::surface_texture::Lay`, used by a surface texture indication.
- **For translators:** use the manufacturing sense of direction and pattern.

### leader

The line from a note to what it points at on the model. It is worked out from where that thing is
now and is never saved: if the thing is lost, the note stays and has no leader.

- **In SolidCraft:** `drawing.note.inspect`'s `point`, where the leader ends.
- **Don't use:** arrow (the end of the line, on a balloon or a dimension); pointer.
- **Elsewhere:** leader, leader line.
- **For translators:** a drawn line; not a person who leads.

### library entry

One material or one appearance kept in a *material library*, known by an id that stays the same
when the entry is edited.

Each edit gives the entry a new revision. A library folder holds one file per entry; the file's
name is only a label.

- **In SolidCraft:** `solidcraft_io::library::Listed` and the catalog's `Entry` (`id`, `revision`,
  `provenance`, `definition`); the `materials/` and `appearances/` folders of a library folder, where a
  material can also be a card file (`id`, `look`, `card`).
- **Don't use:** item, record, preset (a starter appearance's own word).
- **Elsewhere:** library material, library appearance, asset.
- **For translators:** one thing kept in a library; not a line of a list or a table.

### library place

Where SolidCraft reads material libraries from: the built-in library, one library folder, or a
folder of library folders.

A place that can't be read stays listed, with the reason. Where a library's data came from is
its provenance, not its place.

- **In SolidCraft:** `solidcraft_io::library::Place` (`built_in`, `library`, `folder`).
- **Don't use:** source (that is where the data came from), location, path.
- **Elsewhere:** library location, library path.
- **For translators:** a place on a disk or a drive; not a place in a design.

### library receipt

What a design's copy of a *library entry* keeps about where it came from: the library, the entry,
the entry's revision then, and a hash of the values copied.

The design owns the copy; the receipt only lets SolidCraft say whether the library has a newer
revision or the copy was changed in the design, and update the copy. A copy from a library file
(`library.apply`) has no receipt.

- **In SolidCraft:** `solidcraft_doc::library_origin::LibraryOrigin`, the `origin` key of a design
  material and of a look; `library.entry.status`, `library.entry.update`.
- **Don't use:** link (a design's link to another file is something else), reference, source.
- **Elsewhere:** library link, catalog origin.
- **For translators:** a note of where a copy came from; not a shop receipt or a payment.

### line group

The set of line widths a drawing's lines are drawn in, named by the width of its wide line.

A visible edge is a wide line; a hidden edge, a centre line and a thin line are narrow lines, half
as wide (ISO 128). A drawing has one, and a sheet or a view may choose another.

- **In SolidCraft:** `line_group` of `drawing.create`, `drawing.set`, `drawing.sheet.add`,
  `drawing.sheet.set` and `drawing.view.edit`, one of `0.25`, `0.35`, `0.5`, `0.7`, `1`, `1.4` or
  `2`; the Drawing Settings window's Line group row.
- **Don't use:** line weight, pen, line thickness.
- **Elsewhere:** line group, line width group.
- **For translators:** a set of widths named by one number; not a group of lines on the sheet.

### Linked design

A way of working where parts, assemblies and drawings are files of their own that link each other:
a part file (`.scprt`), an assembly file (`.scasm`) that links part files, and a drawing file
(`.scdwg`) that draws a part or an assembly file. It mixes freely with a *Unified design*.

- **In SolidCraft:** the file types in Save As and in the file managers; the extension is only a
  label and a starting template. A `.scprt` and a `.scasm` hold the same design file as a `.sc`,
  and renaming between them loses nothing. `drawing.save_file` and `drawing.open_file` keep a
  drawing in a `.scdwg` file. `component.save_part` and `component.split_all` move a Unified
  design's components to part files; `file.package` makes one Unified design again.
- **Don't use:** distributed design, split files, hybrid design.
- **Elsewhere:** part and assembly files.
- **For translators:** "linked" as a component link is linked: the files point to each other.

### linked subassembly

A linked component whose link keeps the components of the linked design as components inside it.

Each occurrence of a linked subassembly is a *rigid occurrence* or a *flexible occurrence*.

- **In SolidCraft:** `structure` on `component.insert_design`, `component.relink` and
  `component.link_mode`; `subcomponents` in their replies; **Keep Its Components** in a linked
  component's menu; the `tree` key of a link in the design file.
- **Don't use:** nested assembly, child assembly, linked assembly.
- **Elsewhere:** sub-assembly, nested assembly.
- **For translators:** see *subassembly*; this entry is the linked kind.

### Make circular

A Form edit that pairs the control points through the cage layout, from one sector to the next
around an axis, and makes every sector a turned copy of the kept one, then keeps the Form's
*circular symmetry* about that axis.

- **In SolidCraft:** `form.prototype.make_circular` with `axis` or `line`, `sectors`, `keep`,
  `sector_point` and `tolerance`; `form.prototype.inspect` reports the axis as `symmetry_axis`;
  a Form's saved `symmetry` carries `circular`.
- **Don't use:** Circular Pattern (it copies bodies or features), revolve, radial mirror.
- **Elsewhere:** radial symmetry, circular symmetry.
- **For translators:** not Circular Pattern, which makes copies; this changes one Form so that
  its sectors match.

### manipulator

The on-screen arrows and rings for moving and rotating selected geometry.

- **In SolidCraft:** the **3D manipulator** option in **Move/Copy Sketch Entities**
  (`sketch.move`) uses world axes.
- **For translators:** a control for geometry.

### manipulator anchor

The point where the move arrows start and the rotation rings meet. **Move anchor**
changes this point without changing the selected geometry or its preview.

- **In SolidCraft:** `spatial.center` is the rotation centre in world coordinates
  before applying the translation.
- **For translators:** a control location. It does not add a sketch constraint.
### Make symmetric

A Form edit that pairs the control points through the cage layout and mirrors one side onto the
other about a plane, then keeps the Form symmetric about that plane.

- **In SolidCraft:** `form.prototype.make_symmetric` with `axis` or `plane`, `keep` and
  `tolerance`; `form.prototype.inspect` reports the plane as `symmetry_plane`; a Form's saved
  `symmetry` carries `normal` for a tilted plane.
- **Don't use:** mirror (Mirror copies bodies or features), symmetrize.
- **Elsewhere:** symmetrize, make symmetric.
- **For translators:** not Mirror, which makes a mirrored copy; this changes one Form so that its
  two halves match.

### master spline

One tooth left out, or one space filled, in a shaft spline, so that the hub goes on in one position only.

- **In SolidCraft:** the `master_spline` parameter of `shaft_spline.insert` (`none`, `tooth_out`,
  `wide_tooth`) and its `master_angle`.
- **Don't use:** key, keyway (for the odd tooth).
- **Elsewhere:** master spline, indexing spline.
- **For translators:** not a sketch spline, which is a curve through points.

### material

The physical substance of a body, which sets its density and mechanical properties.

A material sets mass, centre of gravity and strength values. How the body looks is its
*appearance*.

- **In SolidCraft:** `material.assign` ("Physical Material"), `material.list`, `material.create`,
  and the other `material.*` commands; the `materials` and `user_materials` design-file keys.
- **Don't use:** material for a render or visual material.
- **Elsewhere:** material, physical material.
- **For translators:** not an appearance.

### material card

A record of a *material*'s engineering values, each with its source and the conditions it was
measured under.

A card is checked when it is read and never changes the density used for mass. Schema 2 adds a
*value basis*, a direction and a test method to each value, and more kinds of value. Schema 3
adds the design values of wrought metal: grain directions across the rolling direction,
compressive yield and bearing strength, compression and shear modulus, and the product form and thickness
range a value holds for. Schema 4 adds the diameter, cross-section area and temperature ranges and the
place in a casting a value holds for, and reduction of area.

- **In SolidCraft:** `solidcraft_doc::physical_material::MaterialCard`; the `physical_card` key of
  `material.create`, `material.edit` and `user_materials`; `material.properties.validate`.
- **Don't use:** datasheet (that is a supplier's document), material data sheet.
- **Elsewhere:** material card, material record, engineering data.
- **For translators:** a record of values; not a playing card or a card in the user interface.

### material library

A named collection of *materials* and *appearances* kept outside any design, which designs copy
from.

A design keeps its own copy of what it uses, so a change to a library never changes a design by
itself. A library folder is marked by its `<Library name>.sclibrary.json` file; the built-in
library can't be changed.

- **In SolidCraft:** `solidcraft_io::library::Library` and `Set`; `library.inspect`, `library.export`
  and `library.apply`; the `solidcraft-library/2` file and the `solidcraft-library-folder/1`
  manifest.
- **Don't use:** catalogue for the library itself (the single-file format is the catalog), pack.
- **Elsewhere:** material library, material database, appearance library.
- **For translators:** a collection of materials; not a code library or a book library.

### Merge Edge

A Form edit that makes two open rims of a cage one: the points pair one to one along the rims,
and each pair becomes one point.

A rim is a whole opening or a stretch of one. Both rims are on the edited Form, or the second is
on another Form, which then joins the edited one.

- **In SolidCraft:** `form.prototype.merge_edge` with `first`, `second`, `other` and `keep`;
  **Merge Edge** in the Forms panel's topology section; the reply's `merge_edge` reports `merged`,
  `gap`, `flipped`, `second` and `copies`.
- **Don't use:** zip, join edges, sew (for this command).
- **Elsewhere:** merge edges, weld edges.
- **For translators:** not Weld, which joins two Forms at whole openings; not Bridge, which builds
  new faces between two rims; not Collapse, which merges two points.

### mirror plane (of an edge)

Plane that contains an edge of a surface and that the surface leaves at a right angle, so that the
surface's mirror image in the plane carries on from the edge smoothly.

A curved edge lies in one plane, which is found from it. A straight edge lies in many, so its plane
is picked.

- **In SolidCraft:** the **Mirror Plane** choice beside the continuity levels of Patch, Boundary
  Surface and Match Surface, and the input its plane is picked in; `mirror` with `plane` in
  `surface.patch`, `surface.boundary` and `surface.match`.
- **Don't use:** symmetry continuity, normal to plane.
- **Elsewhere:** symmetry plane, normal to a plane.
- **For translators:** the same words as the plane a Mirror copies bodies in; here nothing is copied.

### modeling track

The part of the 2D Timeline that lists a design's features in timeline order, with a row for each
component.

- **In SolidCraft:** the "Modeling Features" heading of the 2D Timeline.
- **Don't use:** feature track, feature lane.
- **Elsewhere:** feature track.
- **For translators:** not the Model workspace or its toolbar tab.

### model note

A short text pinned to a point of the model, drawn in the view as a callout that always faces
the screen. It is for the people working on the design (a reminder, a review comment) and is saved
with it; it is not printed on a drawing. A model note can be marked as part of the requirements: it
is then an instruction for whoever makes or checks the part, a requirement note. Every other model
note is a personal note.

- **In SolidCraft:** Inspect › Add Note, with its Part of the requirements switch, and Add Note
  Here in the view's right-click menu;
  `note.add`, `note.update`, `note.delete` and `note.list`; a design's `notes`.
- **Don't use:** annotation (the wider kind of thing that includes dimensions and symbols);
  drawing note (see note).
- **Elsewhere:** comment, markup, sticky note.
- **For translators:** a remark to a colleague on the model, not text printed on a drawing.

### moment of inertia

How a body's mass resists turning about an axis: the mass times the square of its distance from
that axis, summed over the body.

SolidCraft reports the whole inertia tensor about the centre of mass in world axes, with its
*principal moments* and *principal axes*: the three axes with no products of inertia between
them. The *first moments* are the mass times the centre of mass. About one axis it is a single
number, and the *radius of gyration* is how far from that axis the whole mass would sit for it.

- **In SolidCraft:** `inertia_g_mm2`, `principal_moments_g_mm2`, `principal_axes`,
  `first_moment_g_mm` and `about` in `component.properties` and `occurrence.properties`; the
  Properties window's Moment of inertia section.
- **Don't use:** rotational inertia, second moment of mass, mass moment.
- **Elsewhere:** moment of inertia, inertia tensor, mass moment of inertia.
- **For translators:** not the second moment of area of a cross-section, a different quantity.

### motion model

What a 3D mouse's cap moves: the model, or a camera that looks at the point the view turns about.

With **Object** the model goes the way the cap is pushed, tilted or twisted. With **Target camera**
the camera goes that way, so the model goes the other way along every axis.

- **In SolidCraft:** the `space_mouse_motion` preference (`object`, `target_camera`);
  Preferences › Input › 3D mouse › Motion model.
- **Don't use:** navigation mode (the mouse mappings), camera mode.
- **Elsewhere:** object mode, camera mode, target camera mode, navigation mode.
- **For translators:** how the 3D mouse moves the view, not a 3D model and not a motion study.

### movable corridor

The range of timeline steps where the selected feature can move without coming before a feature
it depends on or after a feature that depends on it.

- **In SolidCraft:** the green `[ ... ]` brackets of the 2D Timeline; a feature dropped on a step
  outside its movable corridor stays where it was, and the target cell turns red while the pointer
  is over such a step. A pointer past either end of the grid counts as the first or last step, so a
  drop there moves the feature to that step when it is inside the corridor.
- **Don't use:** safe range, drop range, corridor on its own in labels.
- **Elsewhere:** reorder range.
- **For translators:** not a path, a sweep or a hallway.

### multi-trim

Cutting a frame member by the shapes of the other members it meets, so that it fits against them.

A frame's corner cuts, copes, fitted ends, the pieces where members cross and the notches where they
overlap are all multi-trims; `frame.multi_trim` sets how one corner of a frame is finished.

- **In SolidCraft:** `frame.multi_trim` ("Multi-Trim Corner"); the Frame Member's `corners`
  parameter and design-file key.
- **Don't use:** cope (one kind of cut it makes), trim on its own.
- **Elsewhere:** member trim, coping, end fitting.
- **For translators:** not a sketch's trim of a curve and not a surface trim.

### named selection

A selection kept in the design under a name, so its items can be selected again in one click and
then hidden, coloured or moved together. It can hold components, bodies, faces, edges and features
from anywhere in the design. It does not change how the Browser lists them, as a group does.

- **In SolidCraft:** `named_selection.save`, `named_selection.apply`, `named_selection.update`,
  `named_selection.rename`, `named_selection.delete`, `named_selection.list`; the Named Selections
  folder in the Browser; the `named_selections` design-file key.
- **Don't use:** group (that only changes how items are listed), set on its own.
- **Elsewhere:** saved selection, selection set.
- **For translators:** a saved choice of items, not the act of selecting.

### note

Text on a sheet or a view of a drawing, in its fields and its words, that may point at the model
with a leader. A note on a view moves with the view. Its alignment (left, centre or right, as a title block's) says which end of its text sits at its place, each line standing that way. A note saved before alignments has none: its block is centred and its lines start at the block's left edge, as they always did.

- **In SolidCraft:** `drawing.note.add`, `drawing.note.edit` and `drawing.note.inspect`; a drawing's
  `notes`.
- **Don't use:** comment (that is for people working on a design); annotation (the wider kind of
  thing that includes dimensions and symbols).
- **Elsewhere:** note, general note, text.
- **For translators:** text printed on the drawing; not a remark to a colleague.

### occurrence

One placed copy of a component inside its parent component.

A component can have several occurrences. Moving an occurrence moves only that copy; editing the
component changes every copy. The browser names occurrences with a number, such as `Bolt M20:3`.

- **In SolidCraft:** `occurrence.copy`, `occurrence.move`, `occurrence.drag`, `occurrence.ground`,
  `occurrence.properties`, `occurrence.bom_type`; the `occurrences` design-file key; the `path` of
  occurrence ids.
- **Don't use:** instance, placement.
- **Elsewhere:** occurrence, instance, component instance.
- **For translators:** not a *pattern instance*.

### opaque path lighting

Indirect diffuse and specular illumination computed by tracing finite light paths between opaque surfaces. Shown as **Indirect lighting (opaque surfaces)** in Sampling.

- **In SolidCraft:** optional CPU `job.options.path` / runtime `raytrace.path`, enabled explicitly in Sampling.
- **Don't use:** ambient occlusion, glass, full optical parity.
- **For translators:** this describes light transport; it is unrelated to a modelling path or physical material density.

### operations panel

The panel in the view's bottom-right corner that lists each long operation under way, with its
progress and a button that cancels it.

An operation is work that takes long enough to run beside the window: opening or inserting a file,
a feature dialog's OK computing, an undo or a history marker move recomputing the timeline, an
agent's command. A new one goes on top; one that ends fades out.

- **In SolidCraft:** the `ui.operations` control method; the `operations_panel` preference.
- **Don't use:** job, task, activity.
- **Elsewhere:** progress panel, background tasks.
- **For translators:** an operation is work under way, not a feature's *operation* (join, cut,
  intersect).

### Overhang Analysis

A view that highlights the parts of downward-facing surfaces that are steeper than a chosen
angle from vertical before 3D printing.

- **In SolidCraft:** Inspect › Check › Overhang; `inspect.overhang` takes the build direction as
  `direction` and the angle limit as `angle`. The build plate is at the lowest point along
  the build direction. Contact with that plate is excluded.
- **For translators:** the tilt of a surface relative to the direction in which the printed part
  grows. A vertical wall is at 0° and a horizontal underside is at 90°.

### parameter namespace

A user parameter group whose name becomes a dot-separated prefix of its members' expression names.

An ordinary parameter group only organizes rows in the Parameters table without changing how expressions refer to them; a parameter namespace opts in so its members are named by full dot path (for example `servo.width` or `servo.mounting.hole`), and child groups inherit the setting.

- **In SolidCraft:** `parameters.group.create` (`namespace: true`), `parameters.group.rename`, `parameters.group.delete`, `parameters.group.assign`; the `user_parameter_groups` design-file key; **Use group name in expressions** in the Parameters dialog.
- **Don't use:** parameter prefix group, dot folder, scoped parameter folder.
- **Elsewhere:** parameter namespace, hierarchical parameters, scoped parameters.
- **For translators:** a parameter group whose name is part of each member's formula identifier, distinct from an ordinary parameter group that only folds rows visually.

### part number

A design property that holds the identifier an organisation gives a design.

- **In SolidCraft:** the `part_number` design property, shown in Design Properties and set with
  `document.metadata.set`.
- **Don't use:** part number for a standard part's size.
- **For translators:** see *Words with more than one meaning*, "part".

### path depth

The maximum number of shaded surfaces in a rendering path, starting with the first visible surface. A depth of 1 uses direct lighting only; higher values allow more light bounces. This does not count CAD mesh vertices.

- **In SolidCraft:** CPU `path.max_depth` is 1–16; longer paths are truncated.
- **For translators:** a count, not a geometric depth in millimetres or timeline depth.

### pattern extent

The distance from the first pattern instance to the last along one direction of a rectangular
pattern. With Quantity and Extent the spacing is worked out from it; with Spacing and Extent
the quantity is.

- **In SolidCraft:** `solid.pattern.rectangular`'s `extent1` and `extent2`, chosen by the
  direction's Distance Type (`distance1`, `distance2`).
- **Don't use:** span, length (for the setting); total length is fine in a sentence.
- **For translators:** a length along the row, not an extrude's Extent (how far it reaches).

### pattern instance

One copy that a pattern makes of its features, bodies or sketch entities.

The first instance is the original.

- **In SolidCraft:** `solid.pattern.rectangular`, `solid.pattern.circular`, `solid.pattern.path`,
  `sketch.pattern.rectangular`, `sketch.pattern.circular`; the `count` and `spacing` parameters
  ("between instances").
- **Don't use:** instance for an occurrence; element, item.
- **Elsewhere:** instance, element, occurrence.
- **For translators:** not an occurrence of a component.

### Perpendicular Arc

An arc of the Line tool's chain that starts at a right angle to the line before it.

With **Arc start follows the pointer** on and **Draw** set to **Arc**, the pointer leaving the
chain's last point to one side starts one, and leaving it straight ahead starts a *Tangent Arc*.

- **In SolidCraft:** `direction` (`left`, `right`) in `sketch.arc.tangent`,
  `sketch.line.segment_kind` ("Switch Line and Arc"), the `line_arc_by_direction` setting.
- **Don't use:** normal arc, square arc (in the interface).
- **Elsewhere:** line/arc toggle, polyline arc segment.
- **For translators:** "perpendicular" is said of how the arc starts, not of the whole arc.

### personal sheet metal rule

A sheet metal rule kept in the user's preferences instead of a design, ready to add to any design.

Picking one in Sheet Metal Rules fills the rule manager, and its OK copies the rule into the
design, which then keeps a copy of its own. It is an app setting, not part of a design.

- **In SolidCraft:** Sheet Metal Rules › Personal rules (`sheet.manage_rules`); the
  `personal_sheet_rules` key of the stored preferences.
- **Don't use:** preset, template, library rule.
- **Elsewhere:** rule library, sheet metal style library.
- **For translators:** "personal" as in the user's own, not private or confidential.

### pitch circle diameter (PCD)

The diameter of a drawing's pitch circle: the circle through the centres of three or more holes,
drawn as a centre line.

A pitch circle dimension names its circle, not the holes, so it follows the holes as the model
moves them, and is lost while the circle is deleted. Its text starts as the drawing's text for new
ones, `{value} PCD` unless the drawing sets its own, and is the dimension's own to edit after that.

- **In SolidCraft:** `drawing.dimension.add` with `kind: {pitch: {circle}}`; the drawing's
  `pitch_text`, set by `drawing.center_style.set`.
- **Don't use:** bolt circle diameter, BCD (for the dimension itself).
- **Elsewhere:** bolt circle, pitch circle diameter, PCD.
- **For translators:** "pitch" as the spacing of holes round a circle, not a thread's pitch or a
  view's tilt.

### pole (of a Form Revolve)

A point where the profile of a Form Revolve meets its axis.

The rings of quads around the axis stop short of a pole, and a grid of quads closes the Form over
it. The Form is round there, as on a ball, or has a sharp tip, as on a cone, when the profile
leaves the axis at more than half the corner angle from square to it: it then turns into its
mirror image across the axis by more than the corner angle.

- **In SolidCraft:** the ends of the profile of `form.revolve` that lie on the axis; `around` is
  raised to a multiple of 8 for a full turn with a pole.
- **Don't use:** apex, singularity, cap (a cap closes the end of a part of a turn).
- **Elsewhere:** pole, apex.
- **For translators:** not a magnetic pole and not a pole of a spline's control net.

### pose (of a flexible occurrence)

The arrangement of the components inside one flexible occurrence of a linked subassembly.

Two flexible occurrences of one linked subassembly can have different poses. A rigid occurrence
shows the *saved pose*: the arrangement that the linked design was saved with.

- **In SolidCraft:** the `assembly.poses` key of the design file.
- **Don't use:** position, configuration, state.
- **Elsewhere:** position, positional representation.
- **For translators:** not the position of the occurrence itself.

### press-in hardware

A nut, stud or standoff that is pressed into a punched hole in sheet metal and holds there without welding or a loose nut.

- **In SolidCraft:** `sheet.hardware` cuts its mounting hole and records it in a Hole's `hardware` (`kind`: `nut`, `flush_nut`, `stud`, `standoff`; `thread`; `length`; `part`); sizes in `docs/hardware-catalogue.md`.
- **Don't use:** insert, and a maker's product names.
- **For translators:** a fastener fixed in the sheet itself, not a loose screw or a standard part inserted as a component (`parts.fastener`).
### print face

The flat face of a body that lies on the print bed when the body is sent to a slicer.

A body has one print face at most. The export turns a copy of the body so this face points down
at Z = 0, with the centre of mass over the origin; the design itself does not move.

- **In SolidCraft:** `body.print_face`; the `print_faces` of a design; the `print_faces` and
  `warnings` of a `file.send_to_slicer` reply.
- **Don't use:** bottom face, base face (both say where a face is now, not where it is printed).
- **Elsewhere:** place on face, lay flat, bed face.
- **For translators:** the face the part stands on while it prints, not the printer's bed.

### Pull

A Form edit that moves points of a Form onto a body, or to a set distance from it, and tells
whether the Form between the points keeps that distance.

- **In SolidCraft:** `form.prototype.pull` with `body`, `faces`, `vertices`, `points`, `offset`,
  `direction`, `max_distance` and `clearance`; the `pull` of its reply and of a
  `form.prototype.tool.preview` reply, whose `clearance` gives the `verdict`.
- **Don't use:** snap, wrap, project (Flatten and Straighten project points onto a plane or a
  line).
- **Elsewhere:** pull, conform, shrink wrap, snap to surface.
- **For translators:** not Press Pull, which moves faces of a body; this moves the points of one
  Form onto another body.

### quantity

What one placement of a component means in a bill of materials: a number of pieces or a length.

Without one, a placement is one piece and its row's count says it all. With one, a row adds up its
placements: a 2.5 m cable placed three times is 7.5 m. It is an expression, so it can follow the
design's parameters.

- **In SolidCraft:** the `bom_quantity` part property, which `component.metadata.set` and
  `component.create` set; each `assembly.bom` row's `quantity` and `quantity_unit`.
- **Don't use:** amount, count (for a quantity).
- **Elsewhere:** quantity, BOM quantity, base quantity.
- **For translators:** not a count of placements (`count`).

### cable branch

A cable route that starts at an anchor of another route, its trunk, as a wire that leaves a harness.

It takes that anchor as its own first one, so the two stay joined as the design moves. The *split*
is the place where they part. Each route's length is its own cable only; the conductor length
runs from the start of the harness, along every trunk before the branch, to the branch's end.

- **In SolidCraft:** `from` of `route.create` and `route.edit`; `branch` in the reply of
  `route.check`; `conductor_length_mm` in `route.list`.
- **Don't use:** child route (for a branch), fork.
- **Elsewhere:** breakout, branch, harness leg.
- **For translators:** not a branch of a design's version history.

### reference edge

A straight edge of a flat face that a Single hole's centre, or a cylinder's or cone's base
centre, keeps a set distance from, measured in that face's plane.

Up to two reference edges place one hole, cylinder or cone. Each distance is a parameter, and
the feature follows its edges when the part changes.

- **In SolidCraft:** the `references` parameter of `solid.hole`, `solid.cylinder` and
  `solid.cone` (each `{edge, distance}`); the windows' Reference 1, Reference 2 and Distance 1,
  Distance 2 rows; the "Reference distance" input (`ui.reference_1`, `ui.reference_2`,
  `ui.reference_distance`).
- **Don't use:** datum edge, anchor edge.
- **Elsewhere:** reference edge, edge offset, distance from edge.
- **For translators:** an edge of a body, not a construction axis or a reference plane; the
  distance is a length, not a reference value for light or material.

### removed section

The cut face of a cutting line drawn alone, at a place of its own on the drawing sheet.

It keeps the letter of its cutting line and may have a scale of its own. Nothing of the part behind
the cut is drawn.

- **In SolidCraft:** `drawing.view.section` with `cut_only: "removed"`; the Section View panel's Removed;
  the drawing's `cut_only_sections` file key.
- **Don't use:** detached section, moved section.
- **Elsewhere:** removed section, removed cross-section.
- **For translators:** "removed" is moved out of the view, not deleted.

### restore state

The unsuppress mode in which unsuppressing a feature in the 2D Timeline leaves suppressed the
dependents that were suppressed separately there in the same session.

- **In SolidCraft:** `timeline_2d_unsuppress_mode: "restore_state"` (the default); **Unsuppress:
  Restore State** behind the 2D Timeline's settings button. The other mode is `unsuppress_all`.
- **Don't use:** restore, undo suppression.
- **Elsewhere:** keep suppression state.
- **For translators:** not Undo and not opening a saved version of a design.

### revision tag

A small triangle on a drawing sheet, placed at or near a change, that shows the revision the change
belongs to.

A tag is bound to one row of the drawing's revision table and shows that row's revision, unless
text is typed over it. It sits on the sheet in paper millimetres. A tag whose row is deleted keeps
showing the text it showed: the row's revision, or the text typed over it.

- **In SolidCraft:** Revision Tag on the Review tab (`drawing.revision.tag.add.planned`),
  `drawing.revision.tag.add`, `drawing.revision.tag.edit`, `drawing.revision.tag.delete`, and the
  drawing's `revisions.tags` records.
- **Don't use:** revision symbol, revision flag, delta (for this drawing annotation).
- **Elsewhere:** revision triangle, revision balloon.
- **For translators:** not a version of the design and not a label in the Browser.

### revolved section

The cut face of a cutting line drawn alone, turned about that line into the view it cuts.

It has a thin outline and no letter, and stays at its cutting line as the view moves and the part
changes. Nothing of the part behind the cut is drawn.

- **In SolidCraft:** `drawing.view.section` with `cut_only: "revolved"`; the Section View panel's Revolved;
  the drawing's `cut_only_sections` file key.
- **Don't use:** rotated section, turned section.
- **Elsewhere:** revolved section, rotated cross-section.
- **For translators:** not a section of a Revolve feature, and not a view turned on its sheet.

### rigid occurrence

An occurrence of a linked subassembly that moves as one body and shows the saved pose.

A new occurrence is rigid. The joints of the linked design are not joints of the design that
uses a rigid occurrence. See *flexible occurrence*.

- **In SolidCraft:** `flexible: false` on `component.link_mode` (with `occurrence`); **Make
  Rigid** in the occurrence's menu.
- **Don't use:** fixed (`joint.list` gives the occurrences that are held still as `fixed`),
  locked.
- **Elsewhere:** rigid sub-assembly.
- **For translators:** see *Words with more than one meaning*, "rigid".

### rollback marker

The marker in the timeline after which no feature is computed.

Moving the rollback marker back shows the design as it was at that step. Features after the marker
are kept, not deleted.

- **In SolidCraft:** `timeline.rollback`, `timeline.roll_to`; the `marker` design-file key.
- **Don't use:** timeline marker, history marker, rollback bar.
- **Elsewhere:** rollback bar, rollback marker, end-of-part marker.
- **For translators:** "history" is the undo history, not the timeline. French had three names
  for this marker while English did.

### section plane

A plane of a Section Analysis; the view hides what lies beyond any section plane.

One section plane hides its normal's side, and the view keeps what every plane keeps: two square
to each other keep a quarter, three an eighth. A section has at most six. A saved plane can stay
fixed in the world or follow a reference on a specific part or occurrence.

- **In SolidCraft:** `inspect.section` (`plane`, `box`, `add`, `replace`, `remove`, `hide`, `show`, `folder`, `clear`); the
  `section_plane` of a `view.pick` hit on a cut face; the viewport menu's Section View, Edit Section View
  and Turn Off Section View; the Analysis folder's Section 1, Section 2 rows.
- **Don't use:** cutting plane, clip plane, section view (for the plane).
- **Elsewhere:** section plane, cutting plane, clipping plane.
- **For translators:** a view-only cut that changes no geometry, not a Split Body or a Plane
  feature.

### section stack

A row of parallel planes through a mesh body, each with a sketch of the curves fitted to the
mesh's section there, and optionally the slabs extruded between them.

The planes run along one plane's normal at a set spacing; a plane that misses the mesh gets no
sketch. The sketches and slabs are ordinary features in one timeline folder.

- **In SolidCraft:** `mesh.section_stack` (`body`, `plane`, `from`, `to`, `spacing`,
  `max_sections`, `extrude`, `name`); the Section Stack button under SURFACE › Convert.
- **Don't use:** slice stack, X-ray (for the command), section sketch.
- **Elsewhere:** mesh slicing, cross-section stack.
- **For translators:** "section" is a cut through a mesh body that makes sketch geometry, not
  a section plane of Section Analysis, which only changes the view; "slabs" are the solid layers
  extruded between the planes.

### sector

One of the equal turns of a Form with circular symmetry: the part between one partner and the
next around the axis.

- **In SolidCraft:** `form.prototype.make_circular` `sectors` (2 to 64), keep `sector` with
  `sector_point`; the symmetry row's **Circular** choice shows the sector count.
- **Don't use:** segment (a Form's spans), slice, wedge.
- **Elsewhere:** circular sector, repeat.
- **For translators:** a geometric sector of a turn, not a business sector.

### settings profile

A named set of input and interface preferences that can be switched, exported and imported as
one.

A settings profile holds the Interface, Navigation and Sketch preferences, the interface
language, keyboard shortcuts, the toolbar, the S box favourites and the personal weld presets.
Settings that belong to one
computer (the 3D mouse, graphics, units) stay out. It is an app setting, not part of a design.

- **In SolidCraft:** `settings.profile.list`, `settings.profile.save`, `settings.profile.apply`,
  `settings.profile.rename`, `settings.profile.delete`, `settings.profile.export`,
  `settings.profile.import`; the `settings_profiles` key of the stored preferences; the
  `solidcraft-profile/1` file format.
- **Don't use:** preset, configuration, workspace (for the set of settings).
- **Elsewhere:** settings profile, user profile, preferences set.
- **For translators:** not a sketch profile and not a frame profile (see *Words with more than
  one meaning*, "Profile"), and not a design configuration.

### shaft spline

A ring of teeth along a round shaft that fits spaces in a hub, so that the hub turns with the shaft.

A shaft spline is one feature that cuts the teeth into a picked shaft or bore, or makes a new
splined shaft and hub.

- **In SolidCraft:** `shaft_spline.insert` ("Shaft Spline"); the `shaft_spline` feature kind.
- **Don't use:** gear (for a spline), keyed shaft.
- **Elsewhere:** spline shaft, splined shaft, spline.
- **For translators:** not a sketch spline, which is a curve through points, and not a gear that
  transmits motion between two shafts.

### sketch

A set of points and curves, with their constraints, on one plane, that features use as profiles,
paths and guides.

- **In SolidCraft:** `sketch.create`, `sketch.finish`, and the other `sketch.*` commands; the
  `sketches` browser folder.
- **Don't use:** drawing, profile (for the whole sketch).
- **Elsewhere:** sketch, 2D sketch.
- **For translators:** not a drawing (a sheet with views and dimensions).

### sketch entity

A point or a curve in a sketch.

- **In SolidCraft:** the `entities` parameter of the sketch commands (it takes point and curve
  ids); the sketch's `points` and `curves` design-file keys.
- **Don't use:** geometry (for sketch content), element, object.
- **Elsewhere:** sketch entity, sketch geometry, sketch element.
- **For translators:** "entity" names both points and curves.

### sketch group

A set of sketch curves that keeps its shape while the set as a whole moves and turns.

A sketch group has its own construction line, its axis, whose start is the group's origin. With
scale *free*, one length dimension also sets its size and its proportions stay. The constraints
wholly inside a group are held: kept, but not solved, while the group is closed. *Edit Group
Contents* and *Ungroup* let those that still hold drive again. A group is picked whole; *Edit Group
Contents* opens it to change its curves in place, and *Close Group* keeps the new shape in the same
group.

- **In SolidCraft:** `sketch.group.make` ("Make Group"), `sketch.group.properties` ("Group
  Properties"), `sketch.group.open` ("Edit Group Contents"), `sketch.group.close` ("Close Group"),
  `sketch.group.ungroup` ("Ungroup"); the sketch's `groups` design-file key, and each group's
  `axis`, `scale`, `held` and `open`.
- **Don't use:** block, rigid set.
- **Elsewhere:** block, sketch block, group.
- **For translators:** "group", as for the Browser and timeline *group*, but of sketch
  curves; not a body, a component or a Rigid Group joint. A sketch group is not a shared
  definition with instances: copies are independent.

### Slide edge

A Form edit that moves the points of selected cage edges along the cage edges beside them, toward
the next edges on one side. The cage keeps its faces, points and creases; only the place of the
edge changes.

- **In SolidCraft:** `form.prototype.slide_edge` with `edges`, `fraction` or `distance`, `path`
  (`curved`, `straight`) and `points`.
- **Don't use:** move edge (a move goes any way; a slide stays on the cage), offset edge, shift.
- **Elsewhere:** edge slide, slide loop.
- **For translators:** the edge travels across the faces next to it and stays on the cage; not
  Even out, which other programs also call slide, and not a slider control.

### small icons

Toolbar commands shown as unlabelled icon cells, up to three rows high, beside a panel's large
buttons.

- **In SolidCraft:** Preferences › Layout › Ribbon › Small icons (`ribbon_small_icons`) adds
  them to the Sketch tab's panels; a command's Show Small and Show Large menu items and the Small
  column of Customize Toolbar choose them per command, kept as `small` in the toolbar settings
  (`DESIGN/<tab>/<command>`). The constraint gallery of the Constrain panel is shown this way by
  default.
- **Don't use:** compact (that is the docked workspace layout), gallery (except for the constraint
  gallery), grid on its own.
- **Elsewhere:** small buttons, small icons.
- **For translators:** not the Toolbar › Icons only setting, which hides the labels of the large
  buttons, not Menus › Large icons (`ribbon_icon_grid`), which lays out a panel's drop-down,
  and not the interface scale.

### Smooth, Even out

Two Form edits that step points toward the average of their neighbours along the cage edges:
Smooth takes the whole step, Even out only the part of it that lies along the cage.

- **In SolidCraft:** `form.prototype.smooth` with `mode` (`smooth`, `even_out`), `strength`,
  `iterations`, `weights` and `points`.
- **Don't use:** relax; fair (Fair Surface smooths a CAD surface).
- **Elsewhere:** relax, Laplacian smoothing; tangential smoothing, slide (Even out).
- **For translators:** Smooth is the action here, not the soft selection falloff of the same
  name; Even out spreads the points evenly and is not "flatten".

### snap (while drawing)

The place near the cursor that a drawing tool puts the next point on: a sketch point, the crossing
of two curves, the midpoint of a line, or the nearest place on a curve.

The tool takes one by itself. Next Snap and Previous Snap choose another, which is then *held*: the
point stays on it while the cursor moves. Hold Snap does the same to the one taken,
until its key comes up or you click.

- **In SolidCraft:** `sketch.snap`, `sketch.snap.next`, `sketch.snap.previous`, `sketch.snap.hold`.
- **Don't use:** magnet, osnap.
- **Elsewhere:** object snap, inference, quick snap.
- **For translators:** not a snap fit, which is a plastic part's catch.

### spin edge

A Form edit that turns the edge between two four-sided cage faces to the next pair of their corners.
The faces run another way afterwards, and no point moves.

- **In SolidCraft:** `form.prototype.topology` with `tool: "spin_edge"` and `edges`; Edit Form ›
  Topology tools › Spin edge.
- **Don't use:** rotate for this: Rotate moves points about an axis.
- **Elsewhere:** rotate edge, edge spin, turn edge.
- **For translators:** the edge changes the corners it joins. The part does not rotate, and no point
  changes place.

### standard part

A ready-made component, such as a screw, nut, washer, pin or bearing, that SolidCraft builds from
a standard size.

- **In SolidCraft:** `parts.library` ("Standard Parts"), `parts.insert`, `parts.fastener`,
  `parts.resize`; the `parts` design-file key.
- **Don't use:** library part, part (on its own), content.
- **Elsewhere:** standard part, library part, fastener, catalogue part.
- **For translators:** see *Words with more than one meaning*, "part".

### standard steel size

A named steel section from a published standard, such as the channel `RSC 203x89`, the beam
`IPE 200` or the hollow section `SHS 100x100x5`, that a frame member can be made of without typing
its dimensions.

Its frame profile carries the standard's dimensions; a taper flange channel's flanges slope by its
flange slope.

- **In SolidCraft:** `frame.profile.list` (`sizes`), `profile: {"size": …}` in `frame.member`,
  `frame.profile.properties` and `frame.profile.insert`; a channel's `flange_slope`.
- **Don't use:** catalogue profile, library profile (for the size).
- **Elsewhere:** standard section, section size, section designation.
- **For translators:** a steel section's size by name, not a dimension and not a standard part.

### star point

A point of a Form where more or fewer than four patches meet, or more than three on its open
boundary.

- **In SolidCraft:** Check Form CAD (`form.prototype.validate`) sorts the fitted patches' seams by
  whether they run beside or end at one (`beside_star_point`, `ending_at_star_point`); Check Form
  Cage (`form.prototype.cage_check`) lists them (`star_points`, with each one's `valence`). On a
  T-spline Surface, an inner cage point where 3, or 5 and more, charts meet: `surface.tspline`
  with `sides` makes one, `surface.tspline.net` lists them (`stars`), and the cage editor's Split
  Round Star Point and Merge Round Star Point act on the rings round one.
- **Don't use:** pole, singular point.
- **Elsewhere:** extraordinary vertex, irregular vertex.
- **For translators:** not a star shape or a rating star.

### stroke

A freehand curve in a sketch with its own color and diameter.

- **In SolidCraft:** **Edit Stroke**, the `strokes` command input, and the saved `ink_color` and `ink_diameter` fields.

### subassembly

A component that holds components.

The bill of materials counts the parts of a subassembly through it. A *linked subassembly* is
a subassembly whose components come from a linked design.

- **In SolidCraft:** `assembly.bom` (`levels: "top"` lists a subassembly as one row).
- **Don't use:** sub-assembly, nested assembly.
- **Elsewhere:** sub-assembly.
- **For translators:** one word, without a hyphen.
### surface texture indication

A drawing requirement for the small-scale shape of a manufactured surface, expressed by
parameters and a production-process symbol.

- **In SolidCraft:** `solidcraft_geom::surface_texture::Indication`; the record retains its
  standard, parameter limits, lay, process note and all-round intent.
- **Don't use:** appearance, render material.
- **For translators:** describes manufactured geometry and acceptance requirements.

### T-point

A point of a refined Form that lies on the side of a face, where an edge of a finer neighboring
face ends.

- **In SolidCraft:** Check Form Cage (`form.prototype.cage_check`) lists them (`t_points`).
- **Don't use:** hanging node (for the Form's point).
- **Elsewhere:** T-junction, T-vertex, hanging vertex.
- **For translators:** the letter T, for the shape the edges make there; not a T-spline.

### tab and slot

A joint between two flat plates that meet at a right angle, made of tongues on one plate's edge
(tabs) that pass through matching openings in the other plate's face (slots), with a clearance on
each side of every tab.

The tab plate gets the tabs, the slot plate gets the slots; a plate joint is one place where a tab
plate's end meets a slot plate's face, and one feature can make several.

- **In SolidCraft:** the `solid.tab_slot` command ("Tab and Slot") and its `tab_slot` feature
  type; its `tab_plates`, `slot_plates`, `count`, `spacing`, `tab_width`, `end_distance`,
  `clearance` (on each side) and `protrusion` parameters and design-file keys.
- **Don't use:** slot and tab, tabbed joint, finger joint (a corner joint), mortise and tenon.
- **Elsewhere:** tab and slot, slot and tab joint, tab-and-slot construction.
- **For translators:** a tab is a tongue of a plate, not a tab of the window or the ribbon; see
  *Words with more than one meaning*, "Tab" and "Clearance".
### thin-film interference

Interference between coherent optical waves reflected at the interfaces of a thin layer.

- **In SolidCraft:** Glass `model.thin_film`, with `ior` and `thickness_nm`; this differs from an incoherent ideal Glass sheet.

### timeline

The ordered list of a design's features, which SolidCraft computes from first to last.

- **In SolidCraft:** the `timeline.*` commands; the `features` design-file key, in timeline
  order.
- **Don't use:** feature history, history (for the timeline).
- **Elsewhere:** timeline, history, feature tree.
- **For translators:** not the undo history.

### tip (of a loft)

How a loft closes at a sketch point that ends it: in a point, its walls straight from the
profile, or in a dome that reaches the sketch point tangent to the plane through it parallel to
the profile's sketch plane.

- **In SolidCraft:** the `tip` key of a point section of `solid.loft` (`{sketch, point, tip}`)
  and of the design file: `pointed` (the default, and a loft saved without the key) or
  `tangent`; the Loft dialog's Tip row, shown when a sketch point is among the profiles.
- **Don't use:** end condition (that is how a loft leaves a profile or a face), cap, apex (for
  the choice; the apex is the sketch point itself).
- **Elsewhere:** point end condition, sharp or tangent point, domed end.
- **For translators:** the end of the solid, not a hint or a piece of advice; "Tangent" is the
  geometric relation, as in a tangent constraint.

### triangle edges (of a mesh body)

The sides of a mesh body's triangles, drawn as faint lines on that body to show how it is
triangulated.

- **In SolidCraft:** `body.triangle_edges {body | bodies, show}`, the mesh body menu's Show
  Triangle Edges and Hide Triangle Edges, and the design file's `triangle_edge_bodies` (by body
  name). Off unless set on the body.
- **Don't use:** wireframe (that is a visual style for every body), mesh lines, facet lines.
- **Elsewhere:** facet edges, mesh edges, show mesh.
- **For translators:** not the body's edge lines (its outlines), and not a solid's edges.

### turn (of two rounds)

How two rounds of a fillet continue where they turn round a sharp corner edge between them, such
as the rounds along a boss's base at its upright edges: in a mitre, or swept round the corner
edge as a torus, where the rolling ball can pass the edge and the rounds are one radius round a
straight edge square to them.

- **In SolidCraft:** the `turn` parameter of `solid.fillet` and its design-file key: `auto` (the
  default for a new fillet, "Auto": mitred, swept only where the mitre is not built), `mitre` (a
  fillet saved without the key, as older designs are) or `swept` ("Swept": swept where the
  swept turn is built, mitred elsewhere; what `auto` was before, and what older designs' `auto`
  fillets open as); the Fillet dialog's Turns row. A fillet at per-edge radii (`radii`) is
  mitred when it names no turn or `auto`, since a swept turn takes one radius.
- **Don't use:** corner (that is what fills a corner where three rounded edges meet, `corner`).
- **Elsewhere:** mitred corner, swept corner, corner sweep.
- **For translators:** "Mitre" and "Swept" name the two shapes, not a direction of travel;
  "Auto" names the choice between them, made at each corner.

### Unified design

A way of working where one `.sc` file holds everything: its parts, its assemblies and its drawings.
The default. It mixes freely with a *Linked design*: a `.sc` may link part and assembly files too.

- **In SolidCraft:** a `.sc` design; its drawings are in its own file (`drawings/` in the container).
- **Don't use:** hybrid design, single-file mode.
- **Elsewhere:** multi-body part file.
- **For translators:** one file holds all of the design.

### value basis

What kind of number a value on a *material card* is: a least, greatest, typical, stated or
statistical value.

A value with no basis is reported as unspecified; nothing is assumed. The A and B bases are the
statistical lower bounds that 99% and 90% of a population meet with 95% confidence.

- **In SolidCraft:** the `basis` key of a card property (`minimum`, `typical`, `nominal`,
  `characteristic`, `a_basis`, `b_basis`, `maximum`); the report's `unspecified_basis` list.
- **Don't use:** value type, quality (both mean other things).
- **Elsewhere:** basis, design allowable basis, value type.
- **For translators:** the basis of a number; not a base plane or a base feature.

### view angles

The yaw, pitch and roll, in degrees, that give the direction a view looks along and how its
picture is turned.

Yaw is the heading of the line of sight about the up axis (Front view 0°, Left 90°, Right −90°,
Back 180°); pitch is how far the eye is above the ground plane (Top view 90°, Bottom −90°); a
positive roll turns the picture clockwise. They are the camera's own angles, which `view.apply`
and the MCP camera take in radians.

- **In SolidCraft:** `view.angle_readout` and the View angles readout under the orientation
  gizmo; the `yaw`, `pitch` and `roll` of `view.apply`'s `camera`.
- **Don't use:** camera angles, view rotation.
- **Elsewhere:** view orientation, azimuth and elevation.
- **For translators:** the view's pitch is a tilt, not a thread's or a pattern's pitch.

### virtual component

A component with no geometry, listed in bills of materials with its quantity: grease, paint, a
label, packaging.

It holds no bodies, sketches or components and can't be the active component.

- **In SolidCraft:** the `virtual` part property; `component.create {virtual: true}`.
- **Don't use:** phantom (a phantom has no row), reference, empty component.
- **Elsewhere:** virtual component, virtual part, non-geometric part.
- **For translators:** not a *bill of materials type*.

### web browser

A program that shows web pages, such as the one that runs SolidCraft's web build.

- **In SolidCraft:** the web build; the `home.in_this_browser` catalogue entry.
- **Don't use:** browser on its own.
- **For translators:** not the *browser* panel. Where a language uses one word for both, use the
  CAD word for the panel.

### weld gap

The space left between frame members where they meet, for a weld to fill.

- **In SolidCraft:** the `gap` parameter of `frame.member` and `frame.multi_trim` and of each
  `corners` entry, and the same design-file keys; the Frame Member dialog's Gap rows.
- **Don't use:** clearance; gap on its own where it could mean a hem gap.
- **Elsewhere:** weld gap, root gap, root opening.
- **For translators:** not a sheet metal hem gap and not a clearance.

### weld-on part

A stud, weld nut, weld screw, earthing part or pin that is placed on a flat face together with its weld.

- **In SolidCraft:** `weld.part.place`, `weld.part.edit` and `weld.part.library`; the design-file key `weld_parts`.
- **Don't use:** fastener, which is a part put in without a weld; stud for the whole group.
- **For translators:** the part, not the weld. The panel's title names the tool that places it.

### weld symbol

A mark identifying the type of weld required at a joint.

- **In SolidCraft:** `solidcraft_geom::weld::Kind` and the elementary strokes drawn by
  `Weld::draw`.
- **For translators:** ISO calls this an elementary symbol; it forms part of a *welding symbol*.

### welding symbol

A drawing annotation giving the location and requirements for joining parts by welding.

The arrow side and other side describe joint requirements; the selected convention controls
their placement. The backend record needs no modelled weld bead. A leader and sheet/view
placement complete the annotation later.

- **In SolidCraft:** `solidcraft_geom::weld::Weld` backend records; see the
  [supported subset and limits](../../../weld-symbols.md).
- **For translators:** the whole annotation, including its reference line and any elementary marks.

## Words with more than one meaning

An English word that means two things can be translated correctly for only one of them while both
share a catalogue entry. Each meaning below gets its own term and, in time, its own entry.

| Word | Meaning | Use | Where |
|---|---|---|---|
| Construction | a sketch entity that isn't part of a profile | *construction entity* | sketch drawing commands, `ui.construction` |
| | the browser folder of construction planes, axes and points | *construction plane, axis, point* | the Construction folder, `construct.*` |
| Instance | one copy a pattern makes | *pattern instance* | pattern commands |
| | one placed copy of a component | *occurrence* | "Paste (Instance)" on `occurrence.copy` |
| History | the undo and redo history | history | Undo, Redo |
| | the list of features | *timeline* | "Feature history" (`ui.feature_history`), "Roll History Marker", "Remove History" (`body.remove_history`) |
| Part | a standard part | *standard part* | `parts.*` |
| | a body, an occurrence or the design | *body*, *occurrence*, *design* | catalogue texts that say "part" |
| | a design property | *part number* | Design Properties |
| Profile | a closed region of a sketch that a feature uses | profile | `solid.extrude`, `solid.revolve` |
| | the cross-section a frame member follows | frame profile | `frame.profile.*` |
| | a named set of preferences | *settings profile* | `settings.profile.*`, Preferences › General |
| Grid | the grid drawn in the viewport and sketches | grid | "Grid follows the view" (`grid_follows_view`) |
| | icon cells beside a panel's large buttons | *small icons* | Preferences › Layout › Ribbon |
| | another CAD tool's keys on SolidCraft's commands | *keyboard profile* | `keyboard_profile`, Preferences › Shortcuts |
| Gap | the space a hem leaves | hem gap | the Hem dialog's Gap row |
| | the clearance between two flanges at a sheet corner | *corner gap* | the Gap row in a Flange corner card or the Corner Join dialog |
| | an open end in the sketch continuity legend | open end | the sketch continuity legend |
| | the space left between welded frame members | *weld gap* | the Frame Member dialog's Gap rows, `gap` |
| Allowance | the flat length a bend takes in a flat pattern | *bend allowance* | Sheet Metal Rules › Unfold › Bend Allowance |
| | how much wider (or narrower) a hole is drilled than its standard size, so a printed part fits | allowance (hole) | the Hole dialog's Allowance row, `ui.hole_allowance`, `solid.hole`'s `allowance` |
| Clearance | the Clearance command | clearance check | `inspect.clearance` |
| | a minimum distance field | clearance | the Interference and plastic rules dialogs; `solid.finger_joint` |
| | a hole sized for a bolt to pass through | clearance (hole) | the Hole dialog's Hole Tap Type, `ui.hole_clearance` |
| | the room a Combine cut leaves round its tools | offset (Combine) | the Combine dialog's Offset, `ui.combine_offset` |
| | the room between a tab and its slot, on each side | clearance (joint) | the Tab and Slot dialog's Clearance row, `ui.tab_slot.clearance` |
| | the radial room a modelled thread's profile is moved by, so printed parts fit | clearance (thread) | the Thread dialog's Clearance row, `ui.thread_clearance` |
| Finish | end a mode or a sketch | finish | the green check mark of Assemble and Annotate mode, `Finish` |
| | how a surface is treated: brushed, powder coated | surface finish | Design Properties, the bill of materials, `ui.design_properties.finish` |
| Fit | fit the view to the model | fit (view) | the view's Fit action, `ui.fit` |
| | how much room a clearance hole leaves around the bolt | clearance fit | the Hole dialog's Fit, `ui.clearance_fit` |
| Flat | a hole's flat bottom | flat bottom | the Hole dialog's tip |
| | a hem that lies flat on the sheet | flat hem | the Hem dialog's type |
| Tab | flat material a sheet metal Tab adds to a panel | tab (sheet metal) | `sheet.tab`, `cmd.sheet_tab` |
| | a page of the ribbon or of a document strip | tab (ribbon, document) | the ribbon tabs, the document tabs |
| | a tongue on a plate's edge that goes through a slot | tab (joint) | `solid.tab_slot`, `ui.tab_slot.*` |
| Round | a round relief or corner shape | round (shape) | relief shapes, plastic rests, ruled surface corners |
| | a fillet | *fillet* | `solid.fillet` |
| Normal | a sketch entity that isn't a construction entity | normal (line type) | the sketch palette's line type |
| | the direction perpendicular to a surface | normal (direction) | the ruled surface's Normal mode |
| | the middle display quality | normal (quality) | `ui.display_quality_normal` |
| | a component with a row of its own in a bill of materials | normal (bill of materials type) | `bom_type` |
| Quantity | the number of pattern instances | count | the pattern dialogs' Quantity rows, `ui.quantity` |
| | what the motion plot shows: value, velocity or acceleration | plotted quantity | the motion study's Quantity row, `motion.plot_quantity` |
| Reference | an edge a hole, cylinder or cone keeps its distance from | *reference edge* | `references` of `solid.hole`, `solid.cylinder` and `solid.cone`, `ui.reference_1` |
| | the measured values a material is checked against | reference (material) | `material.editor.reference` |
| | the distance a light's intensity is given for | reference distance (light) | `render.cpu_light_reference` |

Some translations show the clash today: Japanese and Chinese show a hole's flat bottom with the
word for "unfold" or "plane", Chinese shows "Round" as "fillet", and Chinese and Russian show the
Normal line type as "normal vector".

## Weld graphic

A saved weld: its settings, its picks and its symbol. It is separate from timeline features and bodies.
Where its picks place it, its bead is built and drawn; the bead is not a body and does not change mass
properties until it is converted to one. See [Welds](../guide/welds.md).

## Mounting plate

A separate, constant-thickness plate attached to a structural member's planar face,
used as a base plate or bolted end plate. A bolt pattern describes the through holes
in the plate; creating one does not drill or join the supporting member.

**rigid** is used for four things:

- a *rigid joint*, which holds two occurrences together;
- a *rigid group*, the Rigid Group command, which joins several occurrences with rigid joints;
- an imported assembly, whose components are held together by rigid joints until Unlock
  Contents;
- a *rigid occurrence* of a linked subassembly, which has no joints at all and moves as one
  body because the linked design places its components.

## Two commands, one label

A label names one command. Today two pairs share one:

- "Edit Feature": `timeline.redefine` and `timeline.edit`.
- "Break Link": `component.break_link` (an occurrence's link to another design) and
  `sketch.break_link` (a projected sketch entity's link to its source).

Search lists both under the same name, and the label lookup gives both the same translation.

## A feature's type

A feature type has one name: its design-file key, such as `sheet_flange`. The label (Flange) is
its display name. Replies and scripts use the design-file key (`timeline.inspect` reports both
`type: "sheet_flange"` and `type_name: "EdgeFlangeFeature"`).

## Open questions for the maintainer

- **British or American spelling** in the docs. The labels are settled: `en.json` is American
  English, and English (UK) (`en-GB.json`, #2501) holds the British spelling. The docs still use
  both (colour and color, centre and center); ids and keys use American spelling.

## Gusset

A reinforcing plate fitted between two structural support faces. SolidCraft keeps it as a separate fabrication body with its own dimensions and persistent attachments.
