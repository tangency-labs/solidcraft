//! Feature-specific field declarations. Draft bindings are disjoint, including across mode changes.
use super::{Dialog, Kind, offset_through_point};
use crate::tool_form::Field;
use solidcraft_panel_layout::form::Quantity;

pub(super) fn fields(d: &mut Dialog) -> Option<Vec<Field<'_>>> {
    let through_point = offset_through_point(d).is_some();
    Some(match &mut d.kind {
        Kind::Dome { height, spherical, reverse } => vec![
            Field::positive("height", "Height", height, "").with_quantity(Quantity::Length),
            Field::binary("shape", "Shape", spherical, ["ui.dome_elliptical", "ui.dome_spherical"]),
            Field::section("feature_options", "Options", true, vec![Field::toggle("reverse", "ui.dome_reverse", reverse)]),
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
        Kind::Rib { thickness, depth, flip, normal, extend, symmetric, .. } => {
            let mut options = vec![Field::toggle("flip", "Flip", flip), Field::toggle("symmetric", "ui.symmetric", symmetric)];
            if !*normal {
                options.push(Field::toggle("extend", "ui.rib_extend_ends", extend));
            }
            vec![
                Field::binary("direction", "Direction", normal, ["In plane", "Normal"]),
                Field::positive("thickness", "Thickness", thickness, ""),
                Field::positive("depth", "Depth", depth, solidcraft_ui_text::tr_label("to the next face")),
                Field::section("feature_options", "Options", true, options),
            ]
        }
        Kind::Emboss { depth, deboss, offset_x, offset_y, angle, direction, stop_at_edge } => {
            // Until a card is chosen (a new Emboss, or one saved before Direction, #21423) neither
            // is selected and the Emboss builds as it always did.
            let help = if *direction > 1 { tr!("ui.emboss_direction_unset") } else { tr!("ui.emboss_direction_help") };
            // The wrap the note tells of is Normal to face's, or that of an Emboss from before Direction.
            let wraps = *direction != 0;
            let mut fields = vec![
                Field::expr("depth", "Depth", depth, ""),
                Field::binary("type", "Type", deboss, ["Emboss", "Deboss"]),
                Field::control(
                    "direction",
                    crate::tool_form::Control::PictureChoices {
                        label: "ui.emboss_direction",
                        choices: emboss_direction_pictures(),
                        selected: direction,
                    },
                )
                .with_help(help),
                Field::section("feature_options", "Options", true, vec![Field::toggle("stop_at_edge", "ui.emboss_stop_at_edge", stop_at_edge)]),
                Field::expr("offset_x", "Offset X", offset_x, solidcraft_ui_text::tr_label("none")),
                Field::expr("offset_y", "Offset Y", offset_y, solidcraft_ui_text::tr_label("none")),
                Field::expr("angle", "Angle", angle, solidcraft_ui_text::tr_label("none")),
            ];
            if wraps {
                fields.push(Field::hint("wrap_note", tr!("ui.emboss_wrap_note")));
            }
            fields
        }
        Kind::Draft { angle } => vec![Field::expr("angle", "Angle", angle, "")],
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
        Kind::MeshConvert { tolerance, method, repair } => vec![
            Field::choice("mesh_convert_method", tr!("ui.mesh_convert.method"), method, &super::MESH_CONVERT_METHOD_LABELS)
                .with_help(tr!("ui.mesh_convert.method_tip")),
            Field::expr("tolerance", "Tolerance", tolerance, ""),
            Field::section("mesh_convert_options", "Options", true, vec![Field::toggle("repair", "Repair mesh first", repair)]),
        ],
        Kind::MeshReduce { mode, count, percentage } => {
            let target = if *mode == 0 {
                Field::expr("percentage", "Retained percentage", percentage, "")
            } else {
                Field::expr("count", "Triangle count", count, "")
            };
            vec![Field::segments("target", "Target", mode, &["Retained percentage", "Triangle count"], &[]), target]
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
        Kind::OffsetPlane { .. }
        | Kind::TangentPlane { .. }
        | Kind::ReplaceFace
        | Kind::Remove
        | Kind::Midplane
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

/// The Emboss Direction cards (#25634), in the order of the dialog's index: Normal to sketch, the
/// sketch's line over a cylinder's section with the profile pushed straight down from it; Normal
/// to face, the section with lines out of its centre and the profile standing on them.
fn emboss_direction_pictures() -> Vec<solidcraft_panel_layout::form::PictureOption> {
    use solidcraft_panel_layout::form::{FigureMark, PictureOption};
    // The section: centre (0, -0.35), radius 0.5; the emboss reaches radius 0.68.
    let section = FigureMark::Circle { centre: [0.0, -0.35], radius: 0.5 };
    let sketch = PictureOption {
        key: "emboss-direction:normal_to_sketch".into(),
        label: solidcraft_ui_text::tr_label("ui.emboss_normal_to_sketch").into(),
        help: tr!("ui.emboss_normal_to_sketch_help").into(),
        figure: vec![
            FigureMark::Line(vec![[-0.85, 0.75], [0.85, 0.75]]),
            FigureMark::Guide(vec![[-0.15, 0.75], [-0.15, 0.127]]),
            FigureMark::Guide(vec![[0.15, 0.75], [0.15, 0.127]]),
            FigureMark::Fill(vec![[-0.15, 0.72], [0.15, 0.72], [0.15, 0.78], [-0.15, 0.78]]),
            FigureMark::Fill(vec![[-0.15, 0.127], [0.15, 0.127], [0.15, 0.313], [0.0, 0.33], [-0.15, 0.313]]),
            section.clone(),
        ],
    };
    let face = PictureOption {
        key: "emboss-direction:normal_to_face".into(),
        label: solidcraft_ui_text::tr_label("ui.emboss_normal_to_face").into(),
        help: tr!("ui.emboss_normal_to_face_help").into(),
        figure: vec![
            FigureMark::Guide(vec![[0.0, -0.35], [0.262, 0.563]]),
            FigureMark::Guide(vec![[0.0, -0.35], [-0.262, 0.563]]),
            FigureMark::Guide(vec![[0.0, -0.35], [0.0, 0.6]]),
            FigureMark::Fill(vec![[0.132, 0.111], [0.187, 0.304], [0.095, 0.323], [0.0, 0.33], [-0.095, 0.323], [-0.187, 0.304], [-0.132, 0.111]]),
            FigureMark::Circle { centre: [0.0, -0.35], radius: 0.03 },
            section,
        ],
    };
    vec![sketch, face]
}
