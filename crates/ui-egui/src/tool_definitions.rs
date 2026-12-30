//! Feature-specific field declarations. Draft bindings are disjoint, including across mode changes.
use super::{Dialog, Kind, offset_through_point};
use crate::tool_form::Field;
use solidcraft_ui_intent::form::Quantity;

pub(super) fn fields(d: &mut Dialog) -> Option<Vec<Field<'_>>> {
    let through_point = offset_through_point(d).is_some();
    Some(match &mut d.kind {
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

/// The Emboss Direction icons (#25634), in the order of the dialog's index. Both show a quarter
/// arc, the curved face seen in section, with the emboss's profile standing on its crown. Normal
/// to sketch: the sketch's line above, and parallel guides straight down from it to the profile.
/// Normal to face: guides along the arc's radii from its centre to the profile's two edges.
pub(super) fn emboss_direction_pictures() -> Vec<solidcraft_ui_intent::form::PictureOption> {
    use solidcraft_ui_intent::form::{FigureMark, PictureOption};
    // The arc is centred on (0, -0.7), radius 0.9, from 45 to 135 degrees. The figure keeps within
    // +-0.75 of the tile's centre so its strokes are not clipped by the tile.
    const CENTRE: [f32; 2] = [0.0, -0.7];
    const RADIUS: f32 = 0.9;
    const RISE: f32 = 0.12;
    const HALF_WIDTH: f32 = 0.33;
    // The arc's unit direction at horizontal offset `x` from its crown, and the point `r` out along it.
    let along = |x: f32, r: f32| {
        let up = (RADIUS * RADIUS - x * x).sqrt();
        [CENTRE[0] + x / RADIUS * r, CENTRE[1] + up / RADIUS * r]
    };
    // The 45 and 135 degree ends are at x = +-RADIUS / sqrt(2).
    let end = RADIUS * std::f32::consts::FRAC_1_SQRT_2;
    let arc = FigureMark::Line((0..=24).map(|i| along(end * (i as f32 / 12.0 - 1.0), RADIUS)).collect());
    // Thin quads, each convex, so the curved patch fills exactly.
    let patch = |point: &dyn Fn(f32, f32) -> [f32; 2]| -> Vec<FigureMark> {
        (0..6)
            .map(|i| {
                let (a, b) = (-1.0 + i as f32 / 3.0, -1.0 + (i + 1) as f32 / 3.0);
                FigureMark::Fill(vec![point(a, 0.0), point(b, 0.0), point(b, RISE), point(a, RISE)])
            })
            .collect()
    };
    let sketch_top = 0.7;
    let mut sketch_figure = vec![
        FigureMark::Line(vec![[-0.75, sketch_top], [0.75, sketch_top]]),
        FigureMark::Guide(vec![[-HALF_WIDTH, sketch_top], [-HALF_WIDTH, along(HALF_WIDTH, RADIUS)[1] + RISE]]),
        FigureMark::Guide(vec![[HALF_WIDTH, sketch_top], [HALF_WIDTH, along(HALF_WIDTH, RADIUS)[1] + RISE]]),
    ];
    // The profile is pushed straight down: its crown is the arc raised by RISE.
    sketch_figure.extend(patch(&|t, rise| [t * HALF_WIDTH, along(t * HALF_WIDTH, RADIUS)[1] + rise]));
    sketch_figure.push(arc.clone());
    let mut face_figure =
        vec![FigureMark::Guide(vec![CENTRE, along(-HALF_WIDTH, RADIUS + RISE)]), FigureMark::Guide(vec![CENTRE, along(HALF_WIDTH, RADIUS + RISE)])];
    face_figure.extend(patch(&|t, rise| along(t * HALF_WIDTH, RADIUS + rise)));
    face_figure.push(arc);
    // Each figure is moved straight up or down so that the middle of its extent is the tile's
    // centre. The figures are built about the arc, which puts the sketch's high and the face's low.
    let centred = |figure: Vec<FigureMark>| {
        let ys = figure.iter().flat_map(|m| match m {
            FigureMark::Line(points) | FigureMark::Guide(points) | FigureMark::Fill(points) => points.iter().map(|q| q[1]).collect::<Vec<_>>(),
            FigureMark::Circle { centre, radius } => vec![centre[1] - radius, centre[1] + radius],
        });
        let (low, high) = ys.fold((f32::MAX, f32::MIN), |(low, high), y| (low.min(y), high.max(y)));
        let shift = -(low + high) / 2.0;
        let lifted = |points: Vec<[f32; 2]>| points.into_iter().map(|[x, y]| [x, y + shift]).collect::<Vec<_>>();
        figure
            .into_iter()
            .map(|mark| match mark {
                FigureMark::Line(points) => FigureMark::Line(lifted(points)),
                FigureMark::Guide(points) => FigureMark::Guide(lifted(points)),
                FigureMark::Fill(points) => FigureMark::Fill(lifted(points)),
                FigureMark::Circle { centre: [x, y], radius } => FigureMark::Circle { centre: [x, y + shift], radius },
            })
            .collect::<Vec<_>>()
    };
    vec![
        PictureOption {
            key: "emboss-direction:normal_to_sketch".into(),
            label: solidcraft_ui_text::tr_label("ui.emboss_normal_to_sketch").into(),
            help: tr!("ui.emboss_normal_to_sketch_help").into(),
            figure: centred(sketch_figure),
        },
        PictureOption {
            key: "emboss-direction:normal_to_face".into(),
            label: solidcraft_ui_text::tr_label("ui.emboss_normal_to_face").into(),
            help: tr!("ui.emboss_normal_to_face_help").into(),
            figure: centred(face_figure),
        },
    ]
}
