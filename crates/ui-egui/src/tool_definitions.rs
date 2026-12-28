//! Feature-specific field declarations. Draft bindings are disjoint, including across mode changes.
use super::{Dialog, Kind, offset_through_point};
use crate::tool_form::Field;
use solidcraft_ui_intent::form::Quantity;

pub(super) fn fields(d: &mut Dialog) -> Option<Vec<Field<'_>>> {
    let through_point = offset_through_point(d).is_some();
    let editing = d.editing.is_some();
    // An Image Relief's sketch line gives the image's place and width.
    let by_line = matches!(d.kind, Kind::ImageRelief { .. }) && d.inputs.get(1).is_some_and(|line| !line.items.is_empty());
    Some(match &mut d.kind {
        Kind::ImageRelief {
            image,
            choose,
            mesh,
            width,
            height,
            angle,
            project,
            tile,
            engrave,
            invert,
            resolution,
            base,
            blur,
            two_tones,
            black,
            white,
            threshold,
        } => {
            let image: &String = image;
            // The file's name; an edit that picks none keeps the image saved in the feature.
            let file = match image.rsplit(['/', '\\']).next().filter(|name| !name.trim().is_empty()) {
                Some(name) => name,
                None if editing => tr!("ui.image_relief.saved_image"),
                None => tr!("ui.image_relief.no_image"),
            };
            let cut = *two_tones;
            let mut adjust = vec![
                Field::binary("tones", "ui.image_relief.tones", two_tones, ["ui.image_relief.grays", "ui.image_relief.two_tones"])
                    .with_help(tr!("ui.image_relief.tones_help")),
            ];
            if cut {
                adjust.push(Field::expr("threshold", "ui.image_relief.threshold", threshold, "").with_quantity(Quantity::Unitless));
            } else {
                adjust.push(Field::expr("black", "ui.image_relief.black", black, "").with_quantity(Quantity::Unitless));
                adjust.push(Field::expr("white", "ui.image_relief.white", white, "").with_quantity(Quantity::Unitless));
            }
            adjust.push(
                Field::expr("blur", "ui.image_relief.blur", blur, "").with_quantity(Quantity::Length).with_help(tr!("ui.image_relief.blur_help")),
            );
            let as_mesh = *mesh;
            let tiled = as_mesh && *tile;
            let mut fields = vec![
                Field::value("image", "Image", file),
                Field::action("image_choose", "ui.image_relief.choose", true, choose),
                Field::binary("mode", "ui.image_relief.mode", mesh, ["ui.image_relief.spline", "ui.image_relief.mesh"])
                    .with_help(tr!("ui.image_relief.mode_help")),
                Field::positive("width", "Width", width, "").with_quantity(Quantity::Length).enabled(!by_line),
                Field::positive("height", "Height", height, "").with_quantity(Quantity::Length),
                Field::expr("angle", "ui.angle", angle, "").with_quantity(Quantity::Angle),
            ];
            // A spline lies along a flat or cylindrical face, once.
            if as_mesh {
                fields.push(Field::binary("mapping", "ui.image_relief.mapping", project, ["ui.image_relief.wrap", "ui.image_relief.project"]));
                fields.push(Field::toggle("tile", "ui.image_relief.tile", tile));
            }
            let resolution_help = if as_mesh { tr!("ui.image_relief.resolution_help") } else { tr!("ui.image_relief.spline_resolution_help") };
            fields.extend([
                Field::section(
                    "feature_options",
                    "Options",
                    true,
                    vec![
                        Field::toggle("engrave", "ui.image_relief.engrave", engrave),
                        Field::toggle("invert", "Invert", invert),
                        Field::expr("base", "ui.image_relief.base", base, "")
                            .with_quantity(Quantity::Length)
                            .with_help(tr!("ui.image_relief.base_help"))
                            .enabled(!tiled),
                        Field::positive("resolution", "ui.image_relief.resolution", resolution, "")
                            .with_quantity(Quantity::Length)
                            .with_help(resolution_help),
                    ],
                ),
                Field::section("image_adjust", "ui.image_relief.adjust", true, adjust),
                Field::hint("image_relief_note", if by_line { tr!("ui.image_relief.line_note") } else { tr!("ui.image_relief.note") }),
            ]);
            fields
        }
        Kind::Dome { height, spherical, reverse } => vec![
            Field::positive("height", "Height", height, "").with_quantity(Quantity::Length),
            Field::binary("shape", "Shape", spherical, ["ui.dome_elliptical", "ui.dome_spherical"]),
            Field::options("feature_options", vec![Field::toggle("reverse", "ui.dome_reverse", reverse)]),
        ],
        Kind::VertexChamfer { distance, distance2, distance3 } => vec![
            Field::expr("distance", "Distance", distance, "").with_quantity(Quantity::Length),
            Field::expr("distance2", "Distance 2", distance2, "").with_quantity(Quantity::Length),
            Field::expr("distance3", "Distance 3", distance3, "").with_quantity(Quantity::Length),
        ],
        Kind::Pipe { diameter, wall, hollow, operation } => {
            let tube = *hollow == 1;
            vec![
                Field::expr("diameter", "Diameter", diameter, "").with_quantity(Quantity::Length),
                Field::choice("pipe_type", "Type", hollow, &super::PIPE_TYPES),
                Field::expr("wall", "Wall", wall, "").with_quantity(Quantity::Length).enabled(tube),
                Field::choice("pp_op", "Operation", operation, &crate::dialogs_new_component::LABELS).reveals(&[super::targets::TARGETS]),
            ]
        }
        Kind::Scale { factor, per_axis, factor_x, factor_y, factor_z } => {
            let separate = *per_axis;
            let mut fields = vec![Field::binary("scale_type", "Type", per_axis, ["scale.uniform", "scale.per_axis"])];
            if separate {
                fields.extend([
                    Field::positive("x", "X", factor_x, "").with_quantity(Quantity::Unitless),
                    Field::positive("y", "Y", factor_y, "").with_quantity(Quantity::Unitless),
                    Field::positive("z", "Z", factor_z, "").with_quantity(Quantity::Unitless),
                ]);
            } else {
                fields.push(Field::positive("uniform", "Scale factor", factor, "").with_quantity(Quantity::Unitless));
            }
            fields
        }
        Kind::Rib { new_body, thickness, depth, fillet, draft, pull, flip, direction, vector, extend, symmetric, .. } => {
            let has_draft = !draft.trim().is_empty();
            let joined = !*new_body;
            let mut options = vec![Field::toggle("flip", "Flip", flip)];
            if *direction < 2 {
                options.push(Field::toggle("symmetric", "ui.symmetric", symmetric));
            }
            if *direction == 0 {
                options.push(Field::toggle("extend", "ui.rib_extend_ends", extend));
            }
            let by_vector = *direction == 3;
            let mut fields = vec![
                Field::choice("direction", "Direction", direction, &["In plane", "Normal", "ui.rib_direction_axis", "ui.rib_direction_vector"])
                    .reveals(&["Axis"]),
            ];
            if by_vector {
                let [x, y, z] = vector;
                fields.extend([
                    Field::expr("growth_x", "X", x, "").with_quantity(Quantity::Unitless),
                    Field::expr("growth_y", "Y", y, "").with_quantity(Quantity::Unitless),
                    Field::expr("growth_z", "Z", z, "").with_quantity(Quantity::Unitless),
                ]);
            }
            fields.extend([
                Field::positive("thickness", "Thickness", thickness, ""),
                Field::positive("depth", "Depth", depth, solidcraft_ui_text::tr_label("to the next face")),
                Field::binary("operation", "Operation", new_body, ["ui.join", "ui.new_body"]),
                Field::expr("fillet", "ui.rib_root_fillet", fillet, solidcraft_ui_text::tr_label("none"))
                    .with_quantity(Quantity::Length)
                    .enabled(joined),
                Field::expr("draft", "ui.rib.draft_angle", draft, solidcraft_ui_text::tr_label("none")).with_quantity(Quantity::Angle),
                Field::text("pull", "ui.pull_direction", pull, tr!("ui.rib.auto_pull")).enabled(has_draft),
                Field::section("feature_options", "Options", true, options),
            ]);
            fields
        }
        Kind::Emboss { depth, deboss, offset_x, offset_y, angle } => vec![
            Field::expr("depth", "Depth", depth, ""),
            Field::binary("type", "Type", deboss, ["Emboss", "Deboss"]),
            Field::expr("offset_x", "Offset X", offset_x, solidcraft_ui_text::tr_label("none")),
            Field::expr("offset_y", "Offset Y", offset_y, solidcraft_ui_text::tr_label("none")),
            Field::expr("angle", "Angle", angle, solidcraft_ui_text::tr_label("none")),
            Field::hint("wrap_note", tr!("ui.emboss_wrap_note")),
        ],
        Kind::Draft { angle, tangent } => {
            // A tangent draft measures the angle from the pull direction, not from the wall.
            let field = Field::expr("angle", "Angle", angle, "");
            let field = if *tangent { field } else { field.with_help(tr!("ui.draft.angle_tip")) };
            vec![field, Field::toggle("tangent", "ui.continuity_tangent", tangent).with_help(tr!("ui.draft_tangent_tip"))]
        }
        Kind::OffsetPlane { offset } if !through_point => vec![Field::expr("offset", "Distance", offset, "")],
        Kind::TangentPlane { angle } if d.inputs.get(1).is_some_and(|i| !i.items.is_empty()) => vec![Field::expr("angle", "Angle", angle, "")],
        Kind::PathPlane { t, chain, lie_along, .. } => vec![
            Field::expr("position", "Position (0 to 1)", t, ""),
            Field::binary("orientation", "ui.orientation", lie_along, ["ui.path_plane_across", "ui.path_plane_along"]),
            Field::toggle("chain", "Tangent chain", chain),
        ],
        Kind::Construct { t: Some(t), chain, .. } => {
            let mut fields = vec![Field::expr("position", "Position (0 to 1)", t, "")];
            if let Some(chain) = chain {
                fields.push(Field::toggle("chain", "Tangent chain", chain));
            }
            fields
        }
        Kind::MeshConvert { tolerance, method, repair, replace_source } => vec![
            Field::choice("mesh_convert_method", tr!("ui.mesh_convert.method"), method, &super::MESH_CONVERT_METHOD_LABELS)
                .with_help(tr!("ui.mesh_convert.method_tip")),
            Field::expr("tolerance", "Tolerance", tolerance, ""),
            Field::section(
                "mesh_convert_options",
                "Options",
                true,
                vec![Field::toggle("repair", "Repair mesh first", repair), Field::toggle("replace_source", "Replace source mesh", replace_source)],
            ),
        ],
        Kind::MeshReduce { mode, count, percentage, replace_source } => {
            let target = if *mode == 0 {
                Field::expr("percentage", "Retained percentage", percentage, "")
            } else {
                Field::expr("count", "Triangle count", count, "")
            };
            vec![
                Field::segments("target", "Target", mode, &["Retained percentage", "Triangle count"], &[]),
                target,
                Field::section("mesh_reduce_options", "Options", true, vec![Field::toggle("replace_source", "Replace source mesh", replace_source)]),
            ]
        }
        Kind::MeshSectionStack { from, to, spacing, extrude } => vec![
            Field::expr("spacing", "Spacing", spacing, ""),
            Field::expr("from", "From", from, ""),
            Field::expr("to", "To", to, ""),
            Field::section("section_stack_options", "Options", true, vec![Field::toggle("extrude", "Extrude slabs", extrude)]),
        ],
        Kind::DeleteFaces { heal } => {
            vec![Field::section("delete_face_options", "Options", true, vec![Field::toggle("heal", "ui.delete_face_heal", heal)])]
        }
        Kind::Stock { margin } => vec![Field::expr("margin", "Margin", margin, "")],
        Kind::OffsetFaces { distance } => vec![Field::expr("distance", "Distance", distance, "")],
        Kind::TransformFace { translate, axis, custom_axis, angle, explicit_pivot, origin } => {
            let custom = *axis == 3;
            let mut fields = Vec::new();
            for ((id, label), value) in [("dx", "X Distance"), ("dy", "Y Distance"), ("dz", "Z Distance")].into_iter().zip(translate) {
                fields.push(Field::expr(id, label, value, ""));
            }
            fields.push(Field::segments("axis", "Axis", axis, &["X", "Y", "Z", "Custom"], &[]));
            if custom {
                for ((id, label), value) in [("axis_x", "X"), ("axis_y", "Y"), ("axis_z", "Z")].into_iter().zip(custom_axis) {
                    fields.push(Field::text(id, label, value, ""));
                }
            }
            fields.push(Field::expr("angle", "Angle", angle, ""));
            if *explicit_pivot {
                for ((id, label), value) in
                    [("pivot_x", "ui.transform_face.pivot_x"), ("pivot_y", "ui.transform_face.pivot_y"), ("pivot_z", "ui.transform_face.pivot_z")]
                        .into_iter()
                        .zip(origin)
                {
                    fields.push(Field::expr(id, label, value, ""));
                }
            }
            fields
        }
        Kind::Midplane { other_bisector } => vec![Field::toggle("other_bisector", "ui.midplane_other_bisector", other_bisector)],
        Kind::OffsetPlane { .. }
        | Kind::TangentPlane { .. }
        | Kind::ReplaceFace
        | Kind::Remove
        | Kind::ChatContext
        | Kind::PluginPick { .. }
        | Kind::Construct { t: None, .. } => Vec::new(),
        // Each controller listed here supplies its fields through its family module.
        // Classify new dialog kinds explicitly so they cannot inherit an empty form.
        Kind::Shell { .. }
        | Kind::AnglePlane { .. }
        | Kind::Sketch
        | Kind::ScaleInk { .. }
        | Kind::EditInk { .. }
        | Kind::Extrude { .. }
        | Kind::Revolve { .. }
        | Kind::Fillet { .. }
        | Kind::Mirror
        | Kind::PatternRect { .. }
        | Kind::PatternCirc { .. }
        | Kind::Loft { .. }
        | Kind::Sweep { .. }
        | Kind::ConstructAuto { .. }
        | Kind::Split { .. }
        | Kind::Thread { .. }
        | Kind::BoundaryFill { .. }
        | Kind::Align { .. }
        | Kind::ScanAlign { .. }
        | Kind::PathPattern { .. }
        | Kind::PartingDraft { .. }
        | Kind::Material { .. }
        | Kind::Section { .. }
        | Kind::Measure { .. }
        | Kind::Move { .. }
        | Kind::Hole { .. }
        | Kind::Primitive { .. }
        | Kind::Combine { .. }
        | Kind::FingerJoint { .. }
        | Kind::EditParam { .. }
        | Kind::Rename { .. }
        | Kind::RenameGroup { .. }
        | Kind::ConfirmDelete { .. }
        | Kind::Assembly { .. }
        | Kind::Sheet { .. }
        | Kind::Surface { .. }
        | Kind::SaveMesh { .. }
        | Kind::ViewNavigator { .. }
        | Kind::UrdfExport { .. }
        | Kind::SdfExport(_)
        | Kind::StepExport { .. }
        | Kind::IgesExport { .. }
        | Kind::ViewDxf { .. }
        | Kind::InsertDrawing { .. }
        | Kind::InsertAirfoil { .. }
        | Kind::ShaftSpline { .. }
        | Kind::InsertDesign { .. }
        | Kind::Plastic { .. }
        | Kind::Frame { .. }
        | Kind::EndCap { .. }
        | Kind::EndPlate { .. }
        | Kind::Weld { .. }
        | Kind::Dogbone { .. }
        | Kind::TabSlot { .. }
        | Kind::CellGrid { .. }
        | Kind::LivingHinge { .. }
        | Kind::RotateMember { .. }
        | Kind::FrameTrim { .. }
        | Kind::Gusset { .. }
        | Kind::FramePlate { .. }
        | Kind::CapturePosition { .. }
        | Kind::Appearance { .. }
        | Kind::Motion { .. }
        | Kind::Package(_)
        | Kind::Part { .. }
        | Kind::PartSize { .. }
        | Kind::Pulley { .. }
        | Kind::Tspline { .. }
        | Kind::TsplineEdit { .. }
        | Kind::Gear(_)
        | Kind::Generator(_)
        | Kind::Note(_)
        | Kind::ModelGdt(_)
        | Kind::Text { .. }
        | Kind::TextMove { .. }
        | Kind::SketchModify { .. }
        | Kind::SketchIntersect { .. }
        | Kind::SketchProject { .. } => return None,
    })
}
