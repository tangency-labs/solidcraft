# Command illustration coverage

The six covered contexts use original SolidCraft captures in both themes. A command keeps text-only help when a picture would obscure its workflow.

| Context | Illustrated | Text-only |
| --- | ---: | ---: |
| Assemble | 16 | 15 |
| Inspect | 15 | 11 |
| Model | 65 | 27 |
| Sheet Metal | 10 | 11 |
| Sketch | 74 | 33 |
| Surface | 17 | 18 |

The catalog contains **193 unique illustrated commands**. Shared commands reuse their existing artwork.

## Illustration choices

Sketch pictures include creators, constraints, modifications, construction guides and reference curves. Twenty-two native construction animations show the defining picks for lines, circles, rectangles, arcs, slots and splines. Break highlights one resulting split segment; Dimension shows a genuine driving dimension changing the length. The circumscribed polygon retains one tangent incircle. Surface pictures use real open surfaces. Assembly pictures use native placements and checked joint values. Inspect pictures retain meaningful native measurement and analysis annotations. Sheet Metal pictures include the actual flat preview; Perforate is never depicted as a perforated formed B-rep.

Native As-Built joints keep the components in place. Motion couplings are demonstrated by a subsequent test drive. Unstitch uses native separated bodies in an exploded layout for clarity.

## Text-only decisions

### Assemble

| Command | Reason |
| --- | --- |
| `assembly.constraint.create` | Chooses a mating relation and references; each relation depends on the selected assembly geometry. |
| `component.capture_position` | Records placement state; no model geometry changes. |
| `component.create` | Creates an empty hierarchy entry rather than visible geometry. |
| `component.from_bodies` | Changes component ownership while preserving visible geometry. |
| `component.insert_design` | A design-file insertion workflow whose result depends on the selected file. |
| `component.revert_position` | Restores saved placement state; the written hint explains which state returns. |
| `contact.check` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.create` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.disable_all` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.edit` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.enable_all` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.enable_sets` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `contact.list` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `occurrence.ground` | Locks placement without changing geometry; the lock icon and text explain it. |
| `parts.library` | A library browsing and insertion workflow with no single representative result. |

### Inspect

| Command | Reason |
| --- | --- |
| `assembly.bom` | A parts-list report rather than a geometric operation. |
| `component.properties` | A property report; a model-only picture would omit the actual information. |
| `contact.check` | Contact-set membership, enablement, or reports are state workflows best explained with text. |
| `document.inspect` | A design report rather than a geometric operation. |
| `inspect.control_net` | Explains which spline face or curve displays its control points and knots. |
| `inspect.overhang` | Explains the print direction and angle that determine the highlighted faces. |
| `inspect.socket_reach` | The selected fastener and socket dimensions define the clearance check. |
| `inspect.thickness` | Explains the threshold and colours used to identify thin regions. |
| `note.add` | Adds a written annotation, whose content depends on the note. |
| `timeline.dependents` | A dependency report rather than a geometric operation. |
| `timeline.play` | A history playback workflow; a still model would omit the sequence. |

### Model

| Command | Reason |
| --- | --- |
| `component.activate.parent` | Leaves the active component and returns to the parent editing context. |
| `component.finish_edit` | Explains leaving the active linked-component editing context. |
| `config.configure` | Chooses named configuration values; an isolated model picture would obscure the choice. |
| `config.table` | A configuration table workflow, best explained with text. |
| `construct.axis` | Chooses the axis construction method from the picked references. Each explicit method has its own illustration. |
| `construct.plane` | Chooses the plane construction method from the picked references. Each explicit method has its own illustration. |
| `construct.plane.square_to_line` | The written hint identifies the line and reference point that locate the plane. |
| `construct.point` | Chooses the point construction method from the picked references. Each explicit method has its own illustration. |
| `construct.point.average` | Explains how the selected points determine the position of the new point. |
| `parameters.change` | A parameter editor workflow; a model-only picture would hide named expressions. |
| `scan.align` | Explains the scan references that define the alignment frame. |
| `shaft_spline.insert` | The configuration inputs determine the shaft spline dimensions. |
| `sketch.blend_curve3d` | Explains which endpoints and continuity conditions define a spatial blend. |
| `sketch.brush_3d` | Explains how the brush follows the visible surface as a 3D stroke. |
| `sketch.create3d` | Starts a spatial sketch editing context before any curves are drawn. |
| `sketch.edit` | Opens an existing sketch; text explains selecting and entering that context. |
| `sketch.point3d` | The point icon and text explain placement; extra editing controls would add noise. |
| `sketch.spline3d.control_point` | Explains how the control points shape a spline in three dimensions. |
| `solid.cell_grid` | Explains the cell shape, spacing and clipping choices that determine the grid. |
| `solid.dogbone` | Explains the inside corner, cutter radius and side used for the relief. |
| `solid.dome` | Explains the selected face and height used to shape the dome. |
| `solid.finger_joint` | Explains which bodies meet and how the finger dimensions set the joint. |
| `solid.remove` | Direct removal consequences belong in text and confirmation. |
| `solid.tab_slot` | Explains which plates provide the tabs and which receive the matching slots. |
| `solid.transform_face` | Explains the selected faces and which translation or rotation is applied. |
| `solid.vertex_chamfer` | Explains picking the vertex and setting the distances along its incident edges. |
| `timeline.delete` | Deletion and dependent features need written explanation and confirmation. |

### Sheet Metal

| Command | Reason |
| --- | --- |
| `config.configure` | Chooses named configuration values; an isolated model picture would obscure the choice. |
| `config.table` | A configuration table workflow, best explained with text. |
| `parameters.change` | A parameter editor workflow; a model-only picture would hide named expressions. |
| `sheet.corner_join` | Explains the two flange edges and the corner join settings. |
| `sheet.export_bend_table` | Explains exporting the bend data. |
| `sheet.export_dxf` | Explains an export and its file contents. |
| `sheet.hardware` | Explains the hardware selection and placement choices. |
| `sheet.jog` | Explains the line and offset that determine the jog. |
| `sheet.manage_rules` | A rules editor; thickness and bend settings belong in its written guidance. |
| `sheet.recognize` | Explains selecting the solid and identifying its sheet-metal thickness and bends. |
| `sheet.tab` | Explains the sheet edge and the tab dimensions. |

### Sketch

| Command | Reason |
| --- | --- |
| `canvas.insert` | Import and positioning depend on the chosen image; the hint explains that workflow. |
| `config.configure` | Chooses named configuration values; an isolated model picture would obscure the choice. |
| `config.table` | A configuration table workflow, best explained with text. |
| `parameters.change` | A parameter editor workflow; a model-only picture would hide named expressions. |
| `sketch.auto_constrain` | Infers multiple relations and dimensions; a clean model-only still would hide that work. |
| `sketch.auto_constrain_from_datum` | Explains which datum drives inferred dimensions. |
| `sketch.brush_3d` | Explains how the brush follows the visible surface as a 3D stroke. |
| `sketch.cancel` | Discarding edits needs explicit text about what is restored. |
| `sketch.constrainer` | Chooses a relation from the selected geometry; no single still explains every choice. |
| `sketch.constraint.curvature` | Continuity needs a detailed comb and endpoint discussion, rather than a generic smooth curve. |
| `sketch.constraint.fix` | Locks selected geometry without changing its visible shape. |
| `sketch.constraint.horizontal` | The written hint explains which line or points align with the horizontal sketch axis. |
| `sketch.constraint.polygon` | Equal sides and the common circumcircle are better specified by the written relation. |
| `sketch.constraint.vertical` | The written hint explains which line or points align with the vertical sketch axis. |
| `sketch.copy` | Clipboard selection behavior needs text rather than a geometry change. |
| `sketch.crosshairs` | Explains how to place the coordinate guide and how it relates to the sketch axes. |
| `sketch.cut` | Clipboard selection behavior and removal need text. |
| `sketch.equation_curve` | The formulas and parameter range define the workflow; a generic curve would not explain them. |
| `sketch.finish` | Ends the current editing context without a characteristic geometry operation. |
| `sketch.finish_auto_constrain` | Combines constraint inference and leaving the editor; the text explains both. |
| `sketch.group.make` | Groups the selected curves so they can be handled together. |
| `sketch.infinite` | A line-type toggle whose picked-line behavior is explained by text. |
| `sketch.insert_airfoil` | Imports a profile from a chosen airfoil data file; the source file determines its shape. |
| `sketch.insert_dxf` | A file-import workflow whose result depends on the file. |
| `sketch.insert_svg` | A file-import workflow whose result depends on the file. |
| `sketch.inspect` | A sketch analysis report; the report is the useful content. |
| `sketch.merge_lines` | Explains when two connected lines can merge into one segment. |
| `sketch.paste` | Placement of clipboard content depends on the copied selection. |
| `sketch.point` | The existing point icon and placement instruction explain this direct action. |
| `sketch.point.divide` | The selected curve and segment count determine the point spacing. The written hint explains the input and curve-length constraint. |
| `sketch.rectangle.edge_center` | The written hint distinguishes the edge midpoint from the centre of the rectangle. |
| `sketch.spline.control_knots` | Explains how the control points and specified knots define the spline. |
| `sketch.spline.fit_tolerance` | Explains the fit tolerance and the points the curve must approximate. |

### Surface

| Command | Reason |
| --- | --- |
| `file.insert_mesh` | The selected mesh file determines the imported geometry. |
| `file.save_mesh` | Explains the export format and which geometry is written. |
| `form.blend.export` | Explains the form file written for use in Blender. |
| `form.blend.import` | The selected file determines the imported form. |
| `form.pipe` | Explains the source path and section choices that define a form pipe. |
| `form.prototype.create` | The choice of starting form is the important part of the workflow. |
| `form.refined_weld` | Explains the source forms to join and the refinement controls. |
| `form.surface` | Explains which boundary and controls define the form surface. |
| `mesh.convert` | Conversion and body-type choices are better explained in the written hint. |
| `mesh.reduce` | Explains the reduction target and the expected tradeoff in detail. |
| `mesh.section_stack` | The slicing direction and spacing define the resulting sections. |
| `surface.chamfer` | Explains the adjoining surfaces and distances that determine the chamfer. |
| `surface.fair` | Small curvature changes need native diagnostic inspection rather than a generic shape comparison. |
| `surface.fillet` | Registered as planned and not implemented; do not imply a working surface fillet. |
| `surface.match` | Continuity at the seam needs a detailed diagnostic view; retain the written selection guidance. |
| `surface.midsurface` | Explains the source faces and thickness information used to find the middle surface. |
| `surface.morph` | Explains the source and target references used to reshape the surface. |
| `surface.reverse_normal` | A direction property; a plain shaded still would conceal its meaning. |

## Maintenance

Apply the [visual guidelines](command-illustration-guide.md) when adding or
reconsidering an illustration. A simple final outline or unchanged silhouette
is not enough to decide whether a command deserves media: first consider its
defining picks, reference context, native annotations or independently selectable
result.

`assets/command-hints/source/coverage.json` is the explicit per-context decision
list. The media test compares it against the real ribbon registry, including
Sketch family variants, and checks every referenced poster. Native still recipes
stay beside it in `*-menu.json`; `sketch-construction.json` owns the Sketch
animations and their posters. Keep those decisions and sources consistent when
applying new feedback.
