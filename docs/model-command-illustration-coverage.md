# Model command illustration coverage

The Model tab is covered: **65 illustrated commands** and **27 text-only hints**.
The contextual Two-point Rectangle illustration is retained separately from this Model inventory.

Images are original captures from SolidCraft, in both themes. Construction markers and
input selections come from its viewport; a small editorial ring identifies tiny construction points.
All solid recipes are checked for closedness, expected dimensions/volumes and clean feature status.

## Illustrated commands

### Sketch (4)

| Command | Source |
| --- | --- |
| `sketch.arc3d` | `assets/command-hints/source/sketch-menu.json` |
| `sketch.create` | `assets/command-hints/source/sketch-menu.json` |
| `sketch.line3d` | `assets/command-hints/source/sketch-menu.json` |
| `sketch.spline3d` | `assets/command-hints/source/sketch-menu.json` |

### Create (22)

| Command | Source |
| --- | --- |
| `plastic.boss` | `assets/command-hints/source/create-menu.json` |
| `plastic.lip` | `assets/command-hints/source/create-menu.json` |
| `plastic.rest` | `assets/command-hints/source/create-menu.json` |
| `plastic.snap_fit` | `assets/command-hints/source/create-menu.json` |
| `solid.boundary_fill` | `assets/command-hints/source/create-menu.json` |
| `solid.bounding_solid` | `assets/command-hints/source/create-menu.json` |
| `solid.box` | `assets/command-hints/source/create-menu.json` |
| `solid.coil` | `assets/command-hints/source/create-menu.json` |
| `solid.cone` | `assets/command-hints/source/create-menu.json` |
| `solid.cylinder` | `assets/command-hints/source/create-menu.json` |
| `solid.emboss` | `assets/command-hints/source/create-menu.json` |
| `solid.extrude` | `assets/command-hints/source/model.json` |
| `solid.hole` | `assets/command-hints/source/model.json` |
| `solid.loft` | `assets/command-hints/source/create-menu.json` |
| `solid.pipe` | `assets/command-hints/source/create-menu.json` |
| `solid.revolve` | `assets/command-hints/source/create-menu.json` |
| `solid.rib` | `assets/command-hints/source/create-menu.json` |
| `solid.sphere` | `assets/command-hints/source/create-menu.json` |
| `solid.sweep` | `assets/command-hints/source/create-menu.json` |
| `solid.thread` | `assets/command-hints/source/create-menu.json` |
| `solid.torus` | `assets/command-hints/source/create-menu.json` |
| `solid.web` | `assets/command-hints/source/create-menu.json` |

### Modify (13)

| Command | Source |
| --- | --- |
| `face.delete` | `assets/command-hints/source/modify-arrange-menu.json` |
| `sheet.convert` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.chamfer` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.combine` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.draft` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.fillet` | `assets/command-hints/source/model.json` |
| `solid.offset_face` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.press_pull` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.replace_face` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.scale` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.shell` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.split_body` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.split_face` | `assets/command-hints/source/modify-arrange-menu.json` |

### Arrange (6)

| Command | Source |
| --- | --- |
| `solid.align` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.mirror` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.move` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.pattern.circular` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.pattern.path` | `assets/command-hints/source/modify-arrange-menu.json` |
| `solid.pattern.rectangular` | `assets/command-hints/source/modify-arrange-menu.json` |

### Construct (20)

| Command | Source |
| --- | --- |
| `construct.axis.edge` | `assets/command-hints/source/construct-menu.json` |
| `construct.axis.normal_to_face` | `assets/command-hints/source/construct-menu.json` |
| `construct.axis.through_cylinder` | `assets/command-hints/source/construct-menu.json` |
| `construct.axis.two_planes` | `assets/command-hints/source/construct-menu.json` |
| `construct.axis.two_points` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.along_path` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.at_angle` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.axis_point` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.midplane` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.offset` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.perpendicular` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.tangent` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.three_points` | `assets/command-hints/source/construct-menu.json` |
| `construct.plane.two_edges` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.along_path` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.center` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.edge_plane` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.three_planes` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.two_edges` | `assets/command-hints/source/construct-menu.json` |
| `construct.point.vertex` | `assets/command-hints/source/construct-menu.json` |

## Text-only decisions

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

## Maintenance

`every_covered_menu_command_has_an_explicit_illustration_decision` compares this decision
set with the real Model ribbon registry. Adding a Model command requires a picture or
an explicit text-only decision. Source and capture specifications are in
[the media README](../assets/command-hints/README.md).

Animated Extrude retains the agreed three-second pause on its result before replay.
Other commands use readable stills. The app decodes requested media lazily and retains
at most eight cached images or animations; visiting the entire menu does not retain them all.

Coverage for Sketch, Surface, Assemble, Inspect and Sheet Metal is recorded in [the combined coverage list](command-illustration-coverage.md).
