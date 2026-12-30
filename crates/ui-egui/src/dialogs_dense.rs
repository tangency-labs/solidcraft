//! Dense ports of the common feature forms. Commands and parameter construction stay in dialogs.
use super::tool_body::{PickLayout, ToolBody, picks_range, render};
use super::*;
use crate::tool_form::Field;
#[cfg(test)]
use crate::ui_kit;
use crate::ui_kit::parse_number;
use solidcraft_engine::kernel::Continuity;

/// The command whose icon and label head a dialog of `kind`, when it has one.
pub(super) fn command(kind: &Kind) -> Option<&'static str> {
    match kind {
        Kind::Material { .. } => Some("material.assign"),
        Kind::Appearance(_) => Some("appearance.assign"),
        Kind::Motion(k) => Some(match k {
            crate::dialogs_motion::Mo::ContactSet { edit: true, .. } => "contact.edit",
            crate::dialogs_motion::Mo::ContactSet { .. } => "contact.create",
            crate::dialogs_motion::Mo::MotionStudy { .. } => "motion.study",
            crate::dialogs_motion::Mo::Explode { .. } => "explode.create",
            crate::dialogs_motion::Mo::Configurations { .. } => "config.table",
        }),
        Kind::Part(_) => Some("parts.insert"),
        Kind::PartSize(_) => Some("parts.resize"),
        Kind::SaveMesh(k) => Some(crate::dialogs_save_mesh::command_id(k)),
        Kind::UrdfExport(_) => Some("file.export"),
        Kind::SdfExport(_) => Some("file.export"),
        Kind::StepExport { .. } => Some("file.export_step"),
        Kind::IgesExport { .. } => Some("file.export"),
        Kind::Package(_) => Some("file.package"),
        Kind::ViewDxf { .. } => Some("file.export_view_dxf"),
        Kind::ViewNavigator(_) => Some("view.navigator"),
        Kind::InsertDrawing(p) => Some(if p.command.ends_with("dxf") { "sketch.insert_dxf" } else { "sketch.insert_svg" }),
        Kind::InsertAirfoil(_) => Some("sketch.insert_airfoil"),
        Kind::Gear(g) => Some(crate::dialogs_gear::command_id(g)),
        Kind::ShaftSpline(_) => Some(crate::dialogs_shaft_spline::COMMAND),
        Kind::InsertDesign(_) => Some("component.insert_design"),
        Kind::Sketch => Some("sketch.create"),
        Kind::ScaleInk { .. } => Some(crate::brush_3d::SCALE),
        Kind::PartingDraft { .. } => Some("solid.parting_draft"),
        Kind::EditInk(_) => Some(crate::brush_3d::EDIT),
        Kind::SketchIntersect { .. } => Some("sketch.intersect"),
        Kind::SketchProject { .. } => Some("sketch.project"),
        Kind::SketchModify(k) => Some(crate::sketch_modify_ui::command(k)),
        Kind::Text(_) => Some("sketch.edit_text"),
        Kind::TextMove(_) => Some("sketch.move"),
        Kind::EditParam { .. } => Some("parameters.change"),
        Kind::Measure { .. } => Some("inspect.measure"),
        Kind::Section { .. } => Some("inspect.section"),
        Kind::Rename { .. } => Some("timeline.rename"),
        Kind::RenameGroup { .. } => Some("timeline.rename_group"),
        Kind::ConfirmDelete { .. } => Some("timeline.delete"),
        Kind::Extrude { .. } => Some("solid.extrude"),
        Kind::Fillet { chamfer, .. } => Some(if *chamfer { "solid.chamfer" } else { "solid.fillet" }),
        Kind::Hole { .. } => Some("solid.hole"),
        Kind::PatternRect { .. } => Some("solid.pattern.rectangular"),
        Kind::PatternCirc { .. } => Some("solid.pattern.circular"),
        Kind::Revolve { .. } => Some("solid.revolve"),
        Kind::Mirror => Some("solid.mirror"),
        Kind::Loft { .. } => Some("solid.loft"),
        Kind::Sweep { .. } => Some("solid.sweep"),
        Kind::Midplane { .. } => Some("construct.plane.midplane"),
        Kind::MeshConvert { .. } => Some("mesh.convert"),
        Kind::MeshReduce { .. } => Some("mesh.reduce"),
        Kind::MeshSectionStack { .. } => Some("mesh.section_stack"),
        Kind::Construct { command, .. } => Some(command),
        Kind::ConstructAuto { command, .. } => Some(command),
        Kind::PathPlane { .. } => Some("construct.plane.along_path"),
        Kind::Split { .. } => Some("solid.split_body"),
        Kind::DeleteFaces { .. } => Some("face.delete"),
        Kind::Move { .. } => Some("solid.move"),
        Kind::TransformFace { .. } => Some("solid.transform_face"),
        Kind::Thread { .. } => Some("solid.thread"),
        Kind::ReplaceFace => Some("solid.replace_face"),
        Kind::BoundaryFill { .. } => Some("solid.boundary_fill"),
        // Components align through `occurrence.align`, which Assemble mode allows.
        Kind::Align { components, .. } => Some(if *components { "occurrence.align" } else { "solid.align" }),
        Kind::ScanAlign(_) => Some("scan.align"),
        Kind::Remove => Some("solid.remove"),
        Kind::PathPattern { .. } => Some("solid.pattern.path"),
        Kind::Combine { .. } => Some("solid.combine"),
        Kind::FingerJoint { .. } => Some("solid.finger_joint"),
        Kind::Rib { web, .. } => Some(if *web { "solid.web" } else { "solid.rib" }),
        Kind::Primitive { cmd, .. } => Some(cmd),
        Kind::Surface(k) => Some(match k {
            crate::dialogs_surface::Surf::Extrude { .. } => "surface.extrude",
            crate::dialogs_surface::Surf::Revolve { .. } => "surface.revolve",
            crate::dialogs_surface::Surf::Sweep(_) => "surface.sweep",
            crate::dialogs_surface::Surf::OffsetCurve(_) => "surface.offset_curve",
            crate::dialogs_surface::Surf::Helix(_) => "sketch.helix",
            crate::dialogs_surface::Surf::Midsurface(_) => "surface.midsurface",
            crate::dialogs_surface::Surf::Loft { .. } => "surface.loft",
            crate::dialogs_surface::Surf::Blend { .. } => "surface.blend",
            crate::dialogs_surface::Surf::Boundary { .. } => "surface.boundary",
            crate::dialogs_surface::Surf::Patch { .. } => "surface.patch",
            crate::dialogs_surface::Surf::RefinedWeld => "form.refined_weld",
            crate::dialogs_surface::Surf::Unstitch => "surface.unstitch",
            crate::dialogs_surface::Surf::ReverseNormal => "surface.reverse_normal",
            crate::dialogs_surface::Surf::Ruled { .. } => "surface.ruled",
            crate::dialogs_surface::Surf::Trim { .. } => "surface.trim",
            crate::dialogs_surface::Surf::Untrim { .. } => "surface.untrim",
            crate::dialogs_surface::Surf::SplitFace { .. } => "solid.split_face",
            _ => k.simple_metadata().map_or("", |(command, _)| command),
        }),
        Kind::Sheet(k) => match k {
            crate::dialogs_sheet::Sm::Flange { .. } => Some("sheet.flange"),
            crate::dialogs_sheet::Sm::CornerJoin { .. } => Some("sheet.corner_join"),
            crate::dialogs_sheet::Sm::Unfold { refold } => Some(if *refold { "sheet.refold" } else { "sheet.unfold" }),
            crate::dialogs_sheet::Sm::Convert { .. } => Some("sheet.convert"),
            crate::dialogs_sheet::Sm::Recognize { .. } => Some("sheet.recognize"),
            crate::dialogs_sheet::Sm::Rules { .. } => Some("sheet.manage_rules"),
            crate::dialogs_sheet::Sm::FlatPattern { .. } => Some("sheet.flat_pattern"),
            crate::dialogs_sheet::Sm::ExportDxf { .. } => Some("sheet.export_dxf"),
            crate::dialogs_sheet::Sm::Hardware { .. } => Some("sheet.hardware"),
            _ => k.simple_metadata().map(|(command, _)| command),
        },
        Kind::Frame(_) => Some("frame.member"),
        Kind::EndCap(_) => Some("frame.end_cap"),
        Kind::EndPlate(_) => Some("frame.end_plate"),
        Kind::Dogbone(_) => Some("solid.dogbone"),
        Kind::TabSlot(_) => Some("solid.tab_slot"),
        Kind::CellGrid(_) => Some("solid.cell_grid"),
        Kind::LivingHinge(_) => Some("solid.living_hinge"),
        Kind::Weld(_) => Some("weld.create"),
        Kind::RotateMember(_) => Some("frame.rotate_member"),
        Kind::FrameTrim(_) => Some("frame.trim"),
        Kind::Gusset(_) => Some("frame.gusset"),
        Kind::FramePlate(_) => Some("frame.plate"),
        Kind::CapturePosition(_) => Some("component.capture_position"),
        Kind::Pulley(_) => Some("pulley.insert"),
        Kind::Tspline(_) => Some("surface.tspline"),
        Kind::TsplineEdit(_) => Some("surface.tspline"),
        Kind::Generator(_) => Some("generator.insert"),
        Kind::Note(_) => Some(crate::model_notes::ADD),
        Kind::ModelGdt(k) => k.dialog_command(),
        Kind::Plastic(k) => match k {
            crate::dialogs_plastic::Pl::SnapFit { .. } => Some("plastic.snap_fit"),
            crate::dialogs_plastic::Pl::Assign { .. } => Some("plastic.assign_rule"),
            crate::dialogs_plastic::Pl::Rules { .. } => Some("plastic.manage_rules"),
            _ => k.simple_metadata().map(|(command, _)| command),
        },
        Kind::Assembly(k) => match k {
            crate::dialogs_assembly::Asm::FromBodies => Some("component.from_bodies"),
            crate::dialogs_assembly::Asm::NewComponent { .. } => Some("component.create"),
            crate::dialogs_assembly::Asm::Joint(f) => Some(if f.as_built { "joint.as_built" } else { "joint.create" }),
            crate::dialogs_assembly::Asm::JointOrigin { .. } => Some("joint.origin"),
            crate::dialogs_assembly::Asm::RigidGroup { .. } => Some("joint.rigid_group"),
            crate::dialogs_assembly::Asm::MotionLink { .. } => Some("joint.motion_link"),
            crate::dialogs_assembly::Asm::Coupling(f) => Some(f.command),
            crate::dialogs_assembly::Asm::Cam(_) => Some("joint.cam"),
            crate::dialogs_assembly::Asm::Constrain(_) => Some("assembly.constraint.create"),
            crate::dialogs_assembly::Asm::Trace(_) => Some("motion.trace"),
            crate::dialogs_assembly::Asm::Drive { .. } => Some("joint.drive"),
            crate::dialogs_assembly::Asm::Interference { .. } => Some("inspect.interference"),
            crate::dialogs_assembly::Asm::SocketReach { .. } => Some("inspect.socket_reach"),
        },
        _ => kind.simple_metadata().map(|(command, _)| command),
    }
}

/// Sections sized by hand on one or more edges.
const FILLET_TYPES: [(&str, &str); 6] = [
    ("Constant radius", "constant"),
    ("Chord length", "chord"),
    ("Variable radius", "variable"),
    ("ui.fillet_type_curvature", "curvature"),
    ("Spline", "spline"),
    ("ui.fillet_two_distance", "two_distance"),
];

/// The additional three-face type has no size input or edge options.
const FULL_ROUND: usize = FILLET_TYPES.len();
fn fillet_choices() -> impl Iterator<Item = (&'static str, &'static str)> {
    FILLET_TYPES.into_iter().chain([("ui.fillet_full_round", "full_round")])
}

pub(super) fn fillet_input(inputs: &mut [SelInput], picked: &mut Vec<Sel>, full: bool) {
    let Some(input) = inputs.first_mut() else { return };
    if full {
        input.label = "Faces";
        input.accept = FACES;
        input.tip = Some("ui.fillet_full_round_tip");
        input.items.retain(|p| matches!(p, Sel::Face { .. }));
        picked.retain(|p| matches!(p, Sel::Face { .. }));
    } else {
        input.label = "Edges";
        input.accept = EDGES | FACES;
        input.tip = None;
    }
}

/// The index in [`FILLET_TYPES`] of the constant (circular) round and of the curvature continuous
/// one: the same round at Tangent (G1) and at Curvature (G2) in the Continuity row.
const FILLET_CONSTANT: usize = 0;
const FILLET_CURVATURE: usize = 3;

/// The types the Type row lists, as indices into [`fillet_choices`]: every section type but the
/// curvature continuous round, which is Constant radius at Curvature (G2).
const FILLET_SHOWN_TYPES: [usize; 6] = [0, 1, 2, 4, 5, FULL_ROUND];

/// The continuity levels of a constant round, as the active kernel builds them
/// (`Construction::Fillet`): Tangent (G1), the circular round (the default, not sent), and
/// Curvature (G2), `type: curvature`, in solidcore. `saved` stays shown.
fn fillet_levels(saved: usize) -> solidcraft_ui_intent::continuity::Levels {
    crate::dialogs_surface::offered_keeping(solidcraft_engine::kernel::Construction::Fillet, Some(saved))
}

/// The type `rtype` as the Type row lists it: the curvature continuous round as Constant radius.
fn shown_type_index(rtype: usize) -> usize {
    if rtype == FILLET_CURVATURE { FILLET_CONSTANT } else { rtype }
}

/// The Type row's option for `rtype`.
fn shown_fillet_type(rtype: usize) -> usize {
    let shown = shown_type_index(rtype);
    FILLET_SHOWN_TYPES.iter().position(|k| *k == shown).unwrap_or(0)
}

/// How a fillet's corners where three or more rounded edges meet continue the rounds, with the
/// hover line that says what each builds: tangent (a rolling ball, the `corner` default) or
/// curvature continuous (`corner: g2`, a smooth patch set back along each edge).
const FILLET_CORNERS: [(Continuity, &str); 2] =
    [(Continuity::G1, "ui.fillet_corner_tangent_tip"), (Continuity::G2, "ui.fillet_corner_curvature_tip")];

/// The default setback of a smooth-patch corner, as a multiple of the radius (the kernel's), as
/// the messages show it.
fn setback_factor() -> String {
    solidcraft_engine::doc::kernel::DEFAULT_SETBACK_FACTOR.to_string()
}

/// The Corners row's levels, as the active kernel builds a fillet's corners
/// (`Construction::FilletCorner`): Tangent (G1) and Curvature (G2) in solidcore. `saved` stays
/// shown.
fn fillet_corner_levels(saved: usize) -> solidcraft_ui_intent::continuity::Levels {
    crate::dialogs_surface::offered_keeping(solidcraft_engine::kernel::Construction::FilletCorner, Some(saved))
}

/// The Corners row's hover text: a line for each choice `levels` offers.
fn fillet_corner_tip(levels: solidcraft_ui_intent::continuity::Levels) -> String {
    let factor = setback_factor();
    let lines: Vec<String> = FILLET_CORNERS
        .iter()
        .filter(|(g, _)| levels.contains(g.order()))
        .map(|(_, tip)| solidcraft_ui_text::format(tip, &[("factor", &factor)]))
        .collect();
    lines.join("\n")
}

/// What `solid.fillet` does with a radius too large for the faces beside an edge (`fit`): stop
/// and say so (the default), round every edge with the largest radius that fits, or keep the
/// radius and narrow it only where the faces run out.
const FILLET_FITS: [(&str, &str); 3] = [("ui.fillet_fit_exact", "exact"), ("ui.fillet_fit_reduce", "reduce"), ("ui.fillet_fit_taper", "taper")];

/// A chamfer's Corners choices, the default first: (label, `solid.chamfer`'s `corner`).
const CHAMFER_CORNERS: [(&str, &str); 2] = [("ui.chamfer_corner_mitre", "mitre"), ("ui.chamfer_corner_chamfer", "chamfer")];

/// How two rounds turn where they meet at a sharp corner edge (`turn`): mitred, swept round the
/// edge only where the mitre is not built (the default, `auto`, not sent), in a mitre, or swept
/// round the edge where the rolling ball can pass it and mitred elsewhere.
/// How the rolling-ball (tangent) corners close (`corner`): as each corner's kind builds it
/// (the default, `auto`, not sent), set back with one smooth patch, or the rolling ball's surface.
const FILLET_CORNER_STYLES: [(&str, &str); 3] =
    [("ui.fillet_corner_style_auto", "auto"), ("ui.fillet_corner_style_setback", "setback"), ("ui.fillet_corner_style_rolling_ball", "rolling_ball")];

/// A corner style refused at one corner (decision 93) in the dialog's words: the style by its
/// label in the Corner style row, the corner, the refusal's name, and why where the name is one
/// the dialog knows. A refusal named otherwise (another style's, added later) reads the same
/// without the why; its kernel words stay in the hover text and Copy Details.
pub(crate) fn corner_refusal_words(doc: &solidcraft_engine::doc::Document, c: &solidcraft_engine::kernel::CornerStyleRefusal) -> String {
    use solidcraft_engine::kernel::CornerStyle;
    let style = match c.style {
        CornerStyle::Auto => "ui.fillet_corner_style_auto",
        CornerStyle::Setback => "ui.fillet_corner_style_setback",
        CornerStyle::RollingBall => "ui.fillet_corner_style_rolling_ball",
    };
    let [x, y, z] = c.vertex.map(|v| crate::length_input::shown(doc, v));
    let at = format!("({x}, {y}, {z})");
    let named = tr!("ui.fillet_error_corner_style", style = solidcraft_ui_text::tr_by_id(style), at = &at, name = &c.name);
    let why = match c.name.as_str() {
        "rolling_ball_unequal_radii" => Some(tr!("ui.fillet_corner_refusal_unequal_radii")),
        "rolling_ball_sharp_edge" => Some(tr!("ui.fillet_corner_refusal_sharp_edge")),
        "rolling_ball_shape" => Some(tr!("ui.fillet_corner_refusal_shape")),
        "mixed" => Some(tr!("ui.fillet_corner_refusal_mixed")),
        "explicit_turn" => Some(tr!("ui.fillet_corner_refusal_explicit_turn")),
        "end" => Some(tr!("ui.fillet_corner_refusal_end")),
        "bridge" => Some(tr!("ui.fillet_corner_refusal_bridge")),
        "crossed_cliff" => Some(tr!("ui.fillet_corner_refusal_crossed_cliff")),
        "blend_corner_pick_inapplicable" => Some(tr!("ui.fillet_corner_refusal_inapplicable_pick")),
        "blend_corner_pick_disputed" => Some(tr!("ui.fillet_corner_refusal_disputed_pick")),
        _ => None,
    };
    match why {
        Some(why) => format!("{named} {why}"),
        None => named.to_string(),
    }
}

/// Sets the refused corner at `vertex` to Auto (decision 93, Brett D90). `picks` are the corner's
/// own picks, by their indices in the fillet's corner styles ([`CornerStyleRefusal::picks`]):
/// the kernel matched them to the vertex within its pick tolerance, so a pick off the vertex is
/// one of them, and indices need no frame (a pick on a moved part is shown in the world). Where
/// the fillet's own style is Auto they are cleared, so the corner takes it again; else the first
/// becomes Auto where it stands and the rest are cleared, so the rest of the fillet keeps its
/// style. With no pick there (the fillet's own style was refused), the corner gets Auto as its
/// own pick at `vertex`, in the frame the dialog shows the corner in.
///
/// [`CornerStyleRefusal::picks`]: solidcraft_engine::kernel::CornerStyleRefusal::picks
pub(crate) fn corner_set_auto(extra: &mut serde_json::Map<String, Value>, vertex: [f64; 3], picks: &[usize]) {
    let styled = matches!(extra.get("corner").and_then(Value::as_str), Some("setback" | "rolling_ball"));
    let listed: Vec<Value> = extra.get("corner_styles").and_then(Value::as_array).cloned().unwrap_or_default();
    let first = picks.iter().copied().filter(|i| *i < listed.len()).min();
    let mut styles: Vec<Value> = Vec::with_capacity(listed.len() + 1);
    for (i, mut v) in listed.into_iter().enumerate() {
        if !picks.contains(&i) {
            styles.push(v);
        } else if styled && Some(i) == first {
            if let Some(o) = v.as_object_mut() {
                o.insert("corner".into(), json!("auto"));
            }
            styles.push(v);
        }
    }
    if first.is_none() && styled {
        styles.push(json!({"vertex": vertex, "corner": "auto"}));
    }
    if styles.is_empty() {
        extra.remove("corner_styles");
    } else {
        extra.insert("corner_styles".into(), Value::Array(styles));
    }
}

/// The fillet's own corner styles that styled no corner in its preview (decision 93): each named
/// by its place in the list, with its style, and offered Replace (pick the corner it is for) and
/// Remove. Read from the preview's warning place by index, never from a point: a saved point may
/// be in another frame and off the part, so none is marked in the view. While one waits for its
/// corner, a line says so; Esc gives up ([`Dialog::cancel_pending_places`]).
fn fillet_unused_corner_rows(
    app: &mut SolveApp,
    host: &mut impl ToolBody,
    extra: &mut serde_json::Map<String, Value>,
    repick: &mut Option<usize>,
    saved_unused: &mut Vec<usize>,
) {
    let count = extra.get("corner_styles").and_then(Value::as_array).map_or(0, Vec::len);
    if repick.is_some_and(|i| i >= count) {
        *repick = None;
    }
    if let Some(i) = *repick {
        let text = tr!("ui.fillet_unused_corner_pick", n = &(i + 1).to_string());
        render(host, [Field::hint("fi_corner_repick", &text)]);
    }
    // The settled preview's own list (empty when every style found its corner), else the edited
    // fillet's as last built until a preview settles. A preview that settles without an error
    // replaces the saved list for good, so a style the edit made apply is not listed again.
    if app.preview.error.is_none() && app.preview.unused_corner_picks.is_some() {
        saved_unused.clear();
    }
    let named = app.preview.unused_corner_picks.as_deref().unwrap_or(&saved_unused[..]);
    let unused: Vec<usize> = named.iter().copied().filter(|i| *i < count && Some(*i) != *repick).collect();
    if unused.is_empty() || app.preview.error.is_some() {
        return;
    }
    let style = |i: usize| {
        let named = extra.get("corner_styles").and_then(|l| l.get(i)).and_then(|c| c.get("corner")).and_then(Value::as_str).unwrap_or("auto");
        let id = match named {
            "setback" => "ui.fillet_corner_style_setback",
            "rolling_ball" => "ui.fillet_corner_style_rolling_ball",
            _ => "ui.fillet_corner_style_auto",
        };
        solidcraft_ui_text::tr_by_id(id).to_string()
    };
    let rows: Vec<(usize, String, [String; 3])> = unused
        .iter()
        .map(|&i| {
            let text = tr!("ui.fillet_unused_corner", n = &(i + 1).to_string(), count = &count.to_string(), style = &style(i)).to_string();
            (i, text, [format!("fi_unused_corner_{i}"), format!("dialog:fi_replace_corner_{i}"), format!("dialog:fi_remove_corner_{i}")])
        })
        .collect();
    let tip = tr!("ui.fillet_unused_corner_tip");
    let (replace_label, remove_label) = (tr!("ui.fillet_unused_corner_replace"), tr!("ui.fillet_unused_corner_remove"));
    let mut chosen: Option<(usize, bool)> = None;
    for (i, text, [line, replace, remove]) in &rows {
        let (mut replace_now, mut remove_now) = (false, false);
        render(
            host,
            [
                Field::warning(line, text).with_help(tip),
                Field::action(&replace[7..], replace_label, true, &mut replace_now).target(replace),
                Field::action(&remove[7..], remove_label, true, &mut remove_now).target(remove),
            ],
        );
        if replace_now {
            chosen = Some((*i, true));
        } else if remove_now {
            chosen = Some((*i, false));
        }
    }
    match chosen {
        Some((i, true)) => *repick = Some(i),
        Some((i, false)) => {
            corner_style_remove(extra, i);
            // The lists count the styles after it one place on until the preview runs again.
            let shift = |l: &[usize]| -> Vec<usize> { l.iter().filter(|j| **j != i).map(|j| if *j > i { j - 1 } else { *j }).collect() };
            if let Some(l) = app.preview.unused_corner_picks.as_mut() {
                *l = shift(l);
            }
            *saved_unused = shift(saved_unused);
            // A Replace waiting on another style follows it; one on the removed style ends.
            *repick = repick.filter(|j| *j != i).map(|j| if j > i { j - 1 } else { j });
        }
        None => {}
    }
}

/// Removes the fillet's corner style at `i` from `extra`, and the list where none is left.
pub(crate) fn corner_style_remove(extra: &mut serde_json::Map<String, Value>, i: usize) {
    let Some(list) = extra.get_mut("corner_styles").and_then(Value::as_array_mut) else { return };
    if i < list.len() {
        list.remove(i);
    }
    if list.is_empty() {
        extra.remove("corner_styles");
    }
}

/// Whether the fillet `extra` asks a corner style other than Auto for its tangent corners, or
/// keeps corners with a style of their own (saved and reopened).
fn fillet_corner_styled(extra: &serde_json::Map<String, Value>) -> bool {
    matches!(extra.get("corner").and_then(Value::as_str), Some("setback" | "rolling_ball"))
        || extra.get("corner_styles").and_then(Value::as_array).is_some_and(|l| !l.is_empty())
}

const FILLET_TURNS: [(&str, &str); 3] = [("ui.fillet_turn_auto", "auto"), ("ui.fillet_turn_mitre", "mitre"), ("ui.fillet_turn_swept", "swept")];

/// Which fillet options apply together, exactly as `solid.fillet` takes them (`fillet` in
/// crates/engine/src/cmd/features.rs):
///
/// | Type          | Face limits (`fit`)     | Corners (`corner`)                  | Setback (`setbacks`) | Turns (`turn`)                                  |
/// |---------------|-------------------------|-------------------------------------|----------------------|-------------------------------------------------|
/// | Constant      | exact, reduce or taper  | tangent; curvature with exact only  | with exact only      | auto (not sent), mitre; swept without taper, g2 |
/// | any other     | exact (not sent)        | tangent (not sent)                  | none                 | auto (not sent)                                 |
///
/// Fit controls whether the optional corner treatment applies. The active corner treatment
/// and fit control whether turns apply. Inactive choices remain in the editor draft and are
/// omitted at the command boundary.
pub(super) fn fillet_option_applies(extra: &serde_json::Map<String, Value>, key: &str) -> bool {
    let constant = extra.get("type").and_then(Value::as_str).is_none_or(|t| t == "constant");
    let exact = extra.get("fit").and_then(Value::as_str).is_none_or(|fit| fit == "exact");
    let between = extra.contains_key("between_faces");
    let curvature_corner = !between && exact && extra.get("corner").and_then(Value::as_str) == Some("g2");
    if between && matches!(key, "corner" | "setbacks" | "tangent_chain") {
        return false;
    }
    match key {
        "radius2" | "mid" | "smooth" => extra.get("type").and_then(Value::as_str) == Some("variable"),
        "radii" | "knots" => extra.get("type").and_then(Value::as_str) == Some("spline"),
        "swap_ends" => matches!(extra.get("type").and_then(Value::as_str), Some("variable" | "spline")),
        "tangent_chain" | "overflow" | CURVED_END => extra.get("type").and_then(Value::as_str) != Some("full_round"),
        // A full round and a round in a chamfer's place take their edges from faces.
        BLEND_ENDS | BLEND_END_STYLES => !between && extra.get("type").and_then(Value::as_str) != Some("full_round"),
        "fit" => constant,
        "corner" => constant && exact,
        // Saved distances go with every corner style the command sets back (Auto, Setback, G2),
        // so an edit keeps them; the Setback field itself is the G2 patch's (`fillet_corner_rows`).
        "setbacks" => constant && exact,
        // Corners with a style of their own take the tangent corners' styles, not the G2 patch.
        "corner_styles" => constant && exact && extra.get("corner").and_then(Value::as_str) != Some("g2"),
        // A swept turn takes an exact or reduced radius and rolling-ball corners.
        "turn" => constant && extra.get("fit").and_then(Value::as_str) != Some("taper") && !curvature_corner,
        _ => true,
    }
}

/// Whether Keep Edges changes what the fillet `extra` asks for builds today (#30466): a constant
/// round of the radius asked, whichever way it turns (convex, or concave once a concave round
/// keeps its edges too). A variable, chord-width or curvature fillet, or a radius reduced or
/// tapered to fit, rolls past the edge whatever it says (#30612). The one place that decides
/// where the toggle is live: a kind of fillet that learns to keep its edges is added here.
pub(super) fn keep_edges_applies(extra: &serde_json::Map<String, Value>) -> bool {
    extra.get("type").and_then(Value::as_str).is_none_or(|t| t == "constant")
        && extra.get("fit").and_then(Value::as_str).is_none_or(|fit| fit == "exact")
}

/// Whether `kind` is a fillet from before a round of several edges could keep the far edge of a face it is
/// wider than, which keeps its shape until its Keep Edges is changed (behaviour decision 214).
pub(super) fn keeps_alone(kind: &solidcraft_engine::doc::FeatureKind) -> bool {
    matches!(kind, solidcraft_engine::doc::FeatureKind::Fillet { keeps_alone: true, .. })
}

/// A fillet's Corners row (`corner`) and, with a smooth patch, its Setback (`setbacks`, one
/// distance for every corner), for a Constant radius fillet: shown while the edges have a
/// corner where three or more rounded edges meet, or the fillet already has a smooth patch. Its
/// Corner style row (Auto, Setback, Rolling ball) is shown also where only two picked edges
/// meet (a turn about an edge left sharp, D65), or where the fillet keeps a style already.
fn fillet_corner_rows(
    host: &mut impl ToolBody,
    s: &solidcraft_engine::Session,
    extra: &mut serde_json::Map<String, Value>,
    inputs: &[selection::SelInput],
    radius: &str,
    setback: &mut Option<String>,
) -> bool {
    let items = selection::items(inputs, 0);
    let corners = fillet_corners(s, items);
    let patch = extra.get("corner").and_then(Value::as_str) == Some("g2");
    let available = fillet_option_applies(extra, "corner");
    // A style is a choice wherever two picked edges can meet: no mesh decision is needed.
    let styleable = available && items.len() >= 2;
    if !patch && !fillet_corner_styled(extra) && corners.is_empty() && !styleable {
        return false;
    }
    let mut enter = false;
    // The continuity picker over what the active kernel builds at a corner: Tangent (G1), a
    // rolling ball, and Curvature (G2), a smooth patch; where three or more rounded edges meet.
    let mut level = if patch { Continuity::G2 } else { Continuity::G1 }.order();
    if patch || !corners.is_empty() {
        let levels = fillet_corner_levels(level);
        // Its hover text says what each level builds at a corner, naming the codes as the labels do.
        solidcraft_ui_intent::continuity::field("fi_corner", "ui.corners", &mut level, levels, &fillet_corner_tip(levels), |field| {
            render(host, [field.enabled(available)])
        });
    }
    let smooth = level == Continuity::G2.order();
    if available && smooth != patch {
        if smooth {
            extra.insert("corner".into(), json!("g2"));
        } else {
            extra.remove("corner");
        }
    }
    // The tangent corners' style: Auto (as each corner's kind builds it), Setback or Rolling ball.
    if !smooth {
        fillet_choice(host, extra, "fi_corner_style", "ui.fillet_corner_style", "corner", &FILLET_CORNER_STYLES, tr!("ui.fillet_corner_style_tip"));
    }
    if smooth && fillet_option_applies(extra, "setbacks") {
        let factor = setback_factor();
        let length = |text: &str| crate::length_input::eval(&s.doc, text, solidcraft_engine::doc::expr::Kind::Length).ok().filter(|v| v.is_finite());
        let r = length(radius).filter(|r| *r > 0.0);
        // Not typed, the field shows the command's default as a length, following the radius.
        let default = r.map(|r| crate::length_input::shown(&s.doc, solidcraft_engine::doc::kernel::DEFAULT_SETBACK_FACTOR * r));
        let shown = setback.clone().or(default).unwrap_or_default();
        // A setback at or below the least the kernel takes there is flagged before OK.
        let least = r.and_then(|r| host.fillet_setback_limit(s, items, &corners, r));
        let warning = least
            .filter(|least| length(&shown).is_some_and(|v| v <= least * (1.0 + 1e-9)))
            .map(|least| tr!("ui.fillet_setback_least", least = &crate::length_input::shown(&s.doc, least)));
        let mut text = shown.clone();
        let hint = tr!("ui.fillet_setback_hint", factor = &factor);
        let tip = tr!("ui.fillet_setback_tip", factor = &factor);
        let mut focused = false;
        enter |= render(
            host,
            [Field::accessory(
                "setback",
                crate::tool_form::Accessory::ValidatedExpression {
                    label: "ui.fillet_setback",
                    value: &mut text,
                    placeholder: &hint,
                    warning: warning.as_deref(),
                    focused: &mut focused,
                },
            )
            .with_help(&tip)],
        );
        if text != shown {
            *setback = Some(text);
        }
        // Emptied and left, the field goes back to the default.
        if setback.as_deref().is_some_and(|t| t.trim().is_empty()) && !focused {
            *setback = None;
        }
    }
    enter
}

/// A Constant radius fillet's "Face limits" row (`fit`), with the radius a reduced fillet used.
fn fillet_fit_rows(app: &SolveApp, host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) {
    let fit = fillet_choice(host, extra, "fi_fit", "ui.fillet_fit", "fit", &FILLET_FITS, tr!("ui.fillet_fit_tip"));
    if fit == 1
        && let Some((lo, hi)) = app.preview.applied
    {
        let shown = if hi > lo {
            format!("{} – {}", crate::prefs::show_mm_bare(app, lo), crate::prefs::show_mm(app, hi, 1))
        } else {
            crate::prefs::show_mm(app, lo, 1)
        };
        render(host, [Field::value("applied_radius", "Applied Radius", &shown)]);
    }
}

/// An explicit choice updates exactly its command parameter. Defaults are omitted.
fn fillet_choice(
    host: &mut impl ToolBody,
    extra: &mut serde_json::Map<String, Value>,
    id: &str,
    label: &str,
    key: &str,
    options: &[(&str, &str)],
    help: &str,
) -> usize {
    let previous = extra.get(key).and_then(Value::as_str).and_then(|v| options.iter().position(|(_, k)| *k == v)).unwrap_or(0);
    let mut selected = previous;
    let labels: Vec<_> = options.iter().map(|(label, _)| *label).collect();
    render(host, [Field::choice(id, label, &mut selected, &labels).enabled(fillet_option_applies(extra, key)).with_help(help)]);
    if selected != previous {
        if let Some((_, value)) = options.get(selected).filter(|_| selected != 0) {
            extra.insert(key.into(), json!(value));
        } else {
            extra.remove(key);
        }
    }
    selected
}

/// A chamfer's Corners row (`corner`, #14244): how the chamfers close a corner where every edge
/// meeting it is chamfered, the default Mitre or a chamfered corner. Shown, as a fillet's Corners
/// row is, only while the edges have a corner where three or more chamfered edges meet, or the
/// chamfer already has a chamfered corner. Greyed for a chamfer of two distances or an angle
/// (`equal` false), which `solid.chamfer` mitres: the choice is kept in `extra` but not sent
/// ([`chamfer_corner_param`]).
fn chamfer_corner_row(
    host: &mut impl ToolBody,
    s: &solidcraft_engine::Session,
    extra: &mut serde_json::Map<String, Value>,
    inputs: &[selection::SelInput],
    equal: bool,
) {
    let previous = extra.get("corner").and_then(Value::as_str).and_then(|v| CHAMFER_CORNERS.iter().position(|(_, k)| *k == v)).unwrap_or(0);
    if previous == 0 && fillet_corners(s, selection::items(inputs, 0)).is_empty() {
        return;
    }
    let mut selected = previous;
    let labels: Vec<_> = CHAMFER_CORNERS.iter().map(|(label, _)| *label).collect();
    let help = if equal { tr!("ui.chamfer_corner_tip") } else { tr!("ui.chamfer_corner_equal_only") };
    render(host, [Field::choice("ch_corner", "ui.corners", &mut selected, &labels).enabled(equal).with_help(help)]);
    if selected != previous {
        match CHAMFER_CORNERS.get(selected).filter(|_| selected != 0) {
            Some((_, value)) => {
                extra.insert("corner".into(), json!(value));
            }
            None => {
                extra.remove("corner");
            }
        }
    }
}

/// A chamfer dialog's One Plane choice in its `extra`, sent under this name to `solid.chamfer`.
pub(super) const ONE_PLANE: &str = "one_plane";

/// A chamfer's One Plane row (scx PF8849, behaviour decision 168): whether chamfers on both edges of a flat
/// that together are wider than it leave one plane in its place, or, off, as a new chamfer has it, a
/// ridge where they meet. Shown while there are two edges to meet, or the choice is on. Greyed for a
/// chamfer of two distances or an angle (`equal` false), whose chamfers always meet in a ridge.
fn chamfer_one_plane_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>, edges: usize, equal: bool) {
    let was = extra.get(ONE_PLANE).and_then(Value::as_bool).unwrap_or(false);
    if !was && edges < 2 {
        return;
    }
    let mut on = was;
    render(host, [Field::toggle("ch_one_plane", "ui.chamfer_one_plane", &mut on).enabled(equal).with_help(tr!("ui.chamfer_one_plane_tip"))]);
    if on != was {
        extra.insert(ONE_PLANE.into(), json!(on));
    }
}

/// A fillet dialog's choice of how its rounds end on a curved face, in its `extra`, sent under this
/// name to `solid.fillet` (scx PF6136, behaviour decision 182).
pub(super) const CURVED_END: &str = "curved_end";
/// How a fillet or chamfer ends at the ends of its edges, in `extra` and as the commands' parameter
/// (behaviour decision 206), and the ends with a choice of their own.
pub(super) const BLEND_ENDS: &str = "ends";
pub(super) const BLEND_END_STYLES: &str = "end_styles";
/// The two choices with their labels (decision 216).
const BLEND_END_CHOICES: [(&str, solidcraft_engine::doc::BlendEnd); 2] =
    [("ui.blend_end_stop", solidcraft_engine::doc::BlendEnd::Square), ("ui.blend_end_run_on", solidcraft_engine::doc::BlendEnd::RunOn)];
/// What a row says where neither choice is what is built: no choice was made, and its ends differ or one
/// has a shape of its own. It is offered nowhere else.
const BLEND_END_NEITHER: &str = "ui.blend_end_automatic";
/// How near an end the place of its own choice is, in millimetres: both come from the same point.
const SAME_END: f64 = 1e-3;

/// The choice that says how `ends` are built by `rule`; `None` where they differ or neither says it.
fn blend_end_shown(rule: solidcraft_engine::doc::BlendEnd, ends: &[solidcraft_engine::kernel::OfferedEnd]) -> Option<usize> {
    use solidcraft_engine::doc::BlendEnd;
    let choice = |style| BLEND_END_CHOICES.iter().position(|(_, e)| e.kernel() == style);
    // Without an end to read it from: what a new feature does at the ends that matter.
    let unread = match rule {
        BlendEnd::AsBefore => None,
        BlendEnd::Square | BlendEnd::StopAtWall => choice(BlendEnd::Square.kernel()),
        BlendEnd::RunOn => choice(BlendEnd::RunOn.kernel()),
    };
    let mut each = ends.iter().map(|e| e.built_by(rule.kernel()).and_then(choice));
    let Some(first) = each.next() else { return unread };
    first.filter(|_| each.all(|other| other == first))
}

/// How a fillet or chamfer ends where the part goes on past a picked edge's end (decisions 206 and 216):
/// one row for all such ends and, where there are several, one for each. Shown only where the settled
/// preview, at the size typed, found an end that has the choice, or where a choice is made already.
fn blend_end_rows(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) {
    use solidcraft_engine::doc::BlendEnd;
    let picks = selection::items(&d.inputs, 0).to_vec();
    if let Some(ends) = &app.preview.blend_ends {
        d.blend_ends = (picks.clone(), ends.clone());
    }
    // While a preview runs, and where the choice made can't be built, those it found last.
    let offered = if d.blend_ends.0 == picks { d.blend_ends.1.clone() } else { Vec::new() };
    let all = d.extra.get(BLEND_ENDS).and_then(Value::as_str).and_then(BlendEnd::from_word).unwrap_or(BlendEnd::NEW);
    let mut own: Vec<Value> = d.extra.get(BLEND_END_STYLES).and_then(Value::as_array).cloned().unwrap_or_default();
    if offered.is_empty() && own.is_empty() && matches!(all, BlendEnd::AsBefore | BlendEnd::StopAtWall) {
        return;
    }
    // A row's labels, with the one for neither choice only while that is what is built.
    let labels = |shown: Option<usize>| -> Vec<&'static str> {
        BLEND_END_CHOICES.iter().map(|(label, _)| *label).chain(shown.is_none().then_some(BLEND_END_NEITHER)).collect()
    };
    // The ends without a setting of their own go by the row for all.
    let at = |v: &Value| v.get("vertex").and_then(solidcraft_engine::params::vec3);
    let own_of = |own: &[Value], p: Vec3| own.iter().position(|v| at(v).is_some_and(|q| q.dist(p) <= SAME_END));
    let common: Vec<_> = offered.iter().filter(|e| own_of(&own, e.at).is_none()).copied().collect();
    let shown = blend_end_shown(all, &common);
    let was = shown.unwrap_or(BLEND_END_CHOICES.len());
    let mut chosen = was;
    render(host, [Field::choice("blend_ends", "ui.blend_ends", &mut chosen, &labels(shown)).with_help(tr!("ui.blend_ends_tip"))]);
    if let Some((_, end)) = BLEND_END_CHOICES.get(chosen).filter(|_| chosen != was) {
        d.extra.insert(BLEND_ENDS.into(), json!(end.word()));
    }
    let place = |p: Vec3| {
        let [x, y, z] = [p.x, p.y, p.z].map(|x| crate::prefs::show_mm_bare(app, if x.abs() < 5e-7 { 0.0 } else { x }));
        format!("({x}, {y}, {z})")
    };
    let mut changed = false;
    let mut unmatched: Vec<usize> = (0..own.len()).collect();
    for (i, end) in offered.iter().enumerate() {
        let mine = own_of(&own, end.at);
        unmatched.retain(|j| Some(*j) != mine);
        if offered.len() < 2 && mine.is_none() {
            continue;
        }
        let word = mine.and_then(|j| own.get(j)?.get("end")?.as_str()).and_then(BlendEnd::from_word);
        let shown = word.map(|w| blend_end_shown(w, std::slice::from_ref(end)));
        let was = shown.map_or(0, |s| s.unwrap_or(BLEND_END_CHOICES.len()) + 1);
        let own_labels: Vec<&str> = std::iter::once("ui.blend_end_same").chain(labels(shown.unwrap_or(Some(0)))).collect();
        let mut chosen = was;
        let label = tr!("ui.blend_end_at", place = &place(end.at)).to_string();
        render(host, [Field::choice(&format!("blend_end_{i}"), &label, &mut chosen, &own_labels).with_help(tr!("ui.blend_end_at_tip"))]);
        if chosen == was {
            continue;
        }
        changed = true;
        let made = chosen.checked_sub(1).and_then(|c| BLEND_END_CHOICES.get(c)).map(|(_, e)| e.word());
        match (mine, made) {
            (Some(j), Some(word)) => {
                if let Some(v) = own.get_mut(j).and_then(Value::as_object_mut) {
                    v.insert("end".into(), json!(word));
                }
            }
            (None, Some(word)) => own.push(json!({"vertex": [end.at.x, end.at.y, end.at.z], "end": word})),
            (Some(j), None) => {
                own.remove(j);
                unmatched.iter_mut().filter(|k| **k > j).for_each(|k| *k -= 1);
            }
            (None, None) => {}
        }
        // One change a frame: the places of the others are read again in the next.
        break;
    }
    // A choice for an end that isn't there now (or has none): kept until the user takes it away.
    if !changed && d.blend_ends.0 == picks {
        for j in unmatched {
            let Some(p) = own.get(j).and_then(at) else { continue };
            let word = own.get(j).and_then(|v| v.get("end")?.as_str()).and_then(BlendEnd::from_word);
            let end =
                word.and_then(|w| blend_end_shown(w, &[])).and_then(|i| BLEND_END_CHOICES.get(i)).map_or(BLEND_END_NEITHER, |(label, _)| *label);
            let text = tr!("ui.blend_end_unused", place = &place(p), end = solidcraft_ui_text::tr_label(end)).to_string();
            let (line, target) = (format!("blend_end_unused_{j}"), format!("dialog:blend_end_remove_{j}"));
            let mut remove = false;
            render(
                host,
                [Field::warning(&line, &text), Field::action(&target[7..], tr!("ui.fillet_unused_corner_remove"), true, &mut remove).target(&target)],
            );
            if remove {
                own.remove(j);
                changed = true;
                break;
            }
        }
    }
    if changed {
        // Sent also when empty: the command keeps the feature's own where nothing is sent.
        d.extra.insert(BLEND_END_STYLES.into(), Value::Array(own));
    }
}

/// The choices of a fillet's Round's End row: each label and the word it sends.
const CURVED_ENDS: [(&str, &str); 2] = [("ui.fillet_curved_end_tangent", "tangent"), ("ui.fillet_curved_end_follow", "follow")];

/// The `corner` a chamfer dialog's `extra` sends to `solid.chamfer`: its Corners choice for an
/// equal-distance chamfer (`equal`), none for the default Mitre or a chamfer of two distances or
/// an angle.
pub(super) fn chamfer_corner_param(extra: &serde_json::Map<String, Value>, equal: bool) -> Option<&'static str> {
    let word = extra.get("corner").and_then(Value::as_str)?;
    CHAMFER_CORNERS.iter().skip(1).find(|(_, k)| *k == word).map(|(_, k)| *k).filter(|_| equal)
}

/// A Constant radius fillet's Turns row (`turn`): how two rounds turn where they meet at a sharp
/// corner edge.
fn fillet_turn_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) {
    fillet_choice(host, extra, "fi_turn", "ui.fillet_turn", "turn", &FILLET_TURNS, tr!("ui.fillet_turn_tip"));
}

/// The most instances a solid pattern makes in one direction (the document's own limit).
const MAX_PATTERN_INSTANCES: i64 = 1000;

/// A length row that refuses zero and negative values when `positive` (a spacing that sets the
/// count with an extent), else any length (a spacing may run backwards).
/// A solid pattern's quantity row, with step arrows from 1 to `MAX_PATTERN_INSTANCES`. The
/// count goes to the command as typed, so it is evaluated as the document evaluates it.
fn quantity_row(host: &mut impl ToolBody, doc: &solidcraft_engine::doc::Document, id: &str, label: &str, value: &mut String) -> bool {
    count_row_to(host, doc, id, label, value, MAX_PATTERN_INSTANCES)
}

/// The most revolutions a coil makes (the helix's own limit, a whole number of turns).
const MAX_COIL_REVOLUTIONS: i64 = solidcraft_engine::kernel::MAX_HELIX_TURNS as i64;

/// A count row with step arrows by whole numbers from 1 to `max`, evaluated as the document
/// evaluates it. A fraction still types in (a coil's revolutions); an arrow steps it to the next
/// whole number.
fn count_row_to(host: &mut impl ToolBody, doc: &solidcraft_engine::doc::Document, id: &str, label: &str, value: &mut String, max: i64) -> bool {
    let eval = |text: &str| doc.eval(text.trim(), solidcraft_engine::doc::expr::Kind::Unitless).ok();
    render(host, [Field::control(id, crate::tool_form::Control::Count { label, value, range: 1..=max, evaluate: &eval })])
}

/// A finger count is stored as an integer on the feature, so this row follows the literal-integer
/// rule used when the dialog submits it instead of accepting expressions the command cannot keep.
fn finger_joint_count_row(host: &mut impl ToolBody, app: &SolveApp, value: &mut String) -> bool {
    let literal = |text: &str| text.trim().parse::<usize>().ok();
    let eval = |text: &str| literal(text).map(|count| count as f64);
    let enter = render(
        host,
        [Field::control("fingers", crate::tool_form::Control::Count { label: "ui.finger_joint_count", value, range: 1..=64, evaluate: &eval })],
    );
    if !literal(value).is_some_and(|count| (1..=64).contains(&count)) {
        render(host, [Field::content("invalid_count", crate::tool_form::Content::Error(tr!(app, "ui.finger_joint_invalid_count")))]);
    }
    enter
}

/// One rectangular pattern direction (`index` 0 or 1) as its own titled group: the direction's
/// pick, its Distance Type, the values that type takes (Quantity, Pitch, Extent, Spacing List,
/// Copy at the end) and Alignment, in the same order for both directions, so a direction's
/// settings sit together (#9634, #8523). Alignment's Flip direction is the only way back for a
/// type that takes no negative length, whatever the pattern copies (#36068).
fn pattern_direction_group(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody, index: usize) -> bool {
    let (key, title, quantity_label, spacing_label) = if index == 0 {
        ("pattern_direction1", "Direction 1", "Quantity", "ui.pattern_pitch")
    } else {
        ("pattern_direction2", "Direction 2", "Quantity 2", "ui.pattern_pitch_2")
    };
    let (type_label, extent_label, end_label, type_key, end_key) = if index == 0 {
        ("ui.pattern_distance_type", "ui.pattern_extent", "ui.pattern_copy_at_end", "distance1", "copy_at_end1")
    } else {
        ("ui.pattern_distance_type_2", "ui.pattern_extent_2", "ui.pattern_copy_at_end_2", "distance2", "copy_at_end2")
    };
    let list_label = if index == 0 { "ui.pattern_spacing_list" } else { "ui.pattern_spacing_list_2" };
    let Some(&reference_label) = PATTERN_REFERENCE_LABELS.get(index) else { return false };
    if !host.expanded(key, title, true) {
        // A closed group keeps its reference out of sight with it.
        host.hide_picks(&[reference_label]);
        return false;
    }
    {
        let mut enter = false;
        picks_range(host, d, &app.session, index + 1..index + 2, PickLayout::Inline);
        let distance = pattern_distance(&d.extra, index);
        let references = !d.pattern_uses_components() && !d.pattern_uses_faces();
        let had_reference = d.pattern_reference_input(index).is_some();
        let reference_choice = SOLID_PATTERN_DISTANCES.len();
        let mut chosen = if references && had_reference {
            reference_choice
        } else {
            SOLID_PATTERN_DISTANCES.iter().position(|(kind, _)| *kind == distance).unwrap_or(0)
        };
        let [first, second, total, third, fourth] = SOLID_PATTERN_DISTANCES.map(|(_, label)| label);
        let labels = [first, second, total, third, fourth, "ui.pattern_up_to_reference"];
        let component_labels = [first, second, third, fourth];
        if !references && chosen >= 2 {
            chosen = chosen.saturating_sub(1);
        }
        let options = if references { &labels[..] } else { &component_labels[..] };
        render(host, [Field::choice(type_key, type_label, &mut chosen, options).reveals(&[reference_label])]);
        let to_reference = chosen == reference_choice;
        if had_reference != to_reference {
            set_pattern_reference(d, index, to_reference);
            if to_reference {
                host.clear_focus();
            }
        }
        if d.pattern_reference_input(index).is_some() {
            if let Kind::PatternRect { count, count2, .. } = &mut d.kind {
                enter |= quantity_row(
                    host,
                    &app.session.doc,
                    if index == 0 { "count1" } else { "count2" },
                    quantity_label,
                    if index == 0 { count } else { count2 },
                );
            }
            let key = PATTERN_OFFSETS[index];
            let label = if index == 0 { "ui.pattern_offset_from" } else { "ui.pattern_offset_from_2" };
            let mut offset = d.extra.get(key).and_then(Value::as_str).unwrap_or("0").to_owned();
            enter |= render(host, [Field::expr(key, label, &mut offset, "").with_quantity(solidcraft_ui_intent::form::Quantity::Length)]);
            d.extra.insert(key.into(), json!(offset));
            return enter;
        }
        let chosen = if !references && chosen >= 2 { chosen + 1 } else { chosen };
        let distance = SOLID_PATTERN_DISTANCES.get(chosen).map(|(kind, _)| *kind).unwrap_or_default();
        if distance.is_default() {
            d.extra.remove(type_key);
        } else {
            d.extra.insert(type_key.into(), json!(distance.as_str()));
        }
        if let Kind::PatternRect { count, spacing, count2, spacing2, extent, extent2, list, list2 } = &mut d.kind {
            let (count, spacing, extent, list) = if index == 0 { (count, spacing, extent, list) } else { (count2, spacing2, extent2, list2) };
            let (count_id, spacing_id) = if index == 0 { ("count1", "spacing1") } else { ("count2", "spacing2") };
            if distance.uses_count() {
                enter |= quantity_row(host, &app.session.doc, count_id, quantity_label, count);
            }
            if distance.uses_spacing() {
                let field = if distance.uses_extent() {
                    Field::positive(spacing_id, spacing_label, spacing, "")
                } else {
                    Field::expr(spacing_id, spacing_label, spacing, "")
                };
                enter |= render(host, [field]);
            }
            if distance.uses_extent() {
                let label = if distance == PatternDistance::CountTotal { "ui.pattern_total_length" } else { extent_label };
                let field = Field::positive(if index == 0 { "extent1" } else { "extent2" }, label, extent, "");
                // Both total-length rows share a label; publish separate automation targets.
                let field = if distance == PatternDistance::CountTotal {
                    field.target(if index == 0 { "dialog:extent1" } else { "dialog:extent2" })
                } else {
                    field
                };
                enter |= render(host, [field]);
            }
            if distance.uses_list() {
                enter |=
                    render(host, [Field::text(list_label, list_label, list, "10 mm; 20 mm; 30 mm").with_help(tr!("ui.pattern_spacing_list_tip"))]);
            }
        }
        if distance == PatternDistance::SpacingExtent {
            if let Some(restore) = d.rect_copy_at_end.get_mut(index).and_then(Option::take) {
                d.extra.entry(end_key).or_insert(json!(restore));
            }
            let previous = d.extra.get(end_key).and_then(Value::as_bool).unwrap_or_default();
            let mut selected = previous;
            render(host, [Field::toggle(end_key, end_label, &mut selected)]);
            if selected != previous {
                d.extra.insert(end_key.into(), json!(selected));
            }
        } else if let Some(value) = d.extra.remove(end_key)
            && let Some(slot) = d.rect_copy_at_end.get_mut(index)
        {
            *slot = value.as_bool();
        }
        solid_pattern_alignment_row(host, &mut d.extra, index);
        enter
    }
}

/// A skipped member has a stable restore target even when its visible number is shared with another group.
fn pattern_restore<T>(host: &mut impl ToolBody, id: &str, choices: impl Iterator<Item = (T, String, String, bool)>) -> Option<T> {
    let mut choices: Vec<_> = choices.map(|choice| (choice, false)).collect();
    if choices.is_empty() {
        return None;
    }
    let buttons = choices.iter_mut().map(|((_, target, label, enabled), clicked)| (target.as_str(), label.as_str(), *enabled, clicked)).collect();
    let buttons = Field::control(id, crate::tool_form::Control::Actions { buttons });
    // Many of them scroll, so the rows below and the footer stay in reach.
    let list = format!("{id}_list");
    render(host, [Field::accessory(&list, crate::tool_form::Accessory::Scroll { visible_rows: 4, children: vec![buttons] })]);
    choices.into_iter().find_map(|((value, _, _, _), clicked)| clicked.then_some(value))
}

fn pattern_skip_group(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if d.pattern_skip_command().is_none() {
        return;
    }
    let selecting = d.pattern_skip_selecting;
    render(host, [Field::toggle("pattern_skip", "ui.pattern_skip", &mut d.pattern_skip_selecting)]);
    if d.pattern_skip_selecting && !selecting {
        d.awaiting_pick = false;
        d.pick_refused = None;
        host.clear_focus();
    }
    if !d.pattern_skip_selecting && !d.has_pattern_skips() {
        return;
    }
    crate::pattern_skip::show_status(app, d, host);
    let skipped = crate::pattern_skip::skipped_choices(app, d);
    let list = format!("[{}]", skipped.iter().map(|(_, label, _)| *label).collect::<Vec<_>>().join(", "));
    render(host, [Field::value("pattern_skip_list", "ui.pattern_skip_list", &list)]);
    let choices = skipped.into_iter().map(|(number, shown, enabled)| {
        let label = solidcraft_ui_text::format("ui.pattern_skip_restore", &[("number", shown)]);
        (number, format!("pattern:restore:{shown}"), label, enabled)
    });
    if let Some(number) = pattern_restore(host, "restore_skipped_members", choices) {
        crate::pattern_skip::restore(app, d, number);
    }
    let groups = crate::pattern_skip::whole_choices(app, d).into_iter().map(|(address, number)| {
        let label = solidcraft_ui_text::format("ui.pattern_skip_restore_instance", &[("number", &number.to_string())]);
        (address, format!("pattern:restore-instance:{number}"), label, true)
    });
    if let Some(address) = pattern_restore(host, "restore_skipped_instances", groups) {
        crate::pattern_skip::restore_whole(app, d, &address);
    }
    if d.has_pattern_skips() {
        let mut clear = false;
        render(host, [Field::action("clear_skipped_instances", tr!(app, "ui.pattern_skip_clear"), true, &mut clear)]);
        if clear {
            d.set_pattern_skipped(Vec::new(), Vec::new());
        }
    }
}

fn fillet_type(extra: &serde_json::Map<String, Value>) -> usize {
    let value = extra.get("type").and_then(Value::as_str).unwrap_or("constant");
    if value == "g2" { 3 } else { fillet_choices().position(|(_, key)| key == value).unwrap_or(0) }
}

/// Switch the fillet to type `index`. The size the person typed stays in the field whatever the
/// type: Constant at Tangent (G1) or Curvature (G2), chord, variable, spline or two distances all
/// size the round from it, and a type switch never resets or converts it (owner, 2026-12-17).
/// Defaults are introduced only for an explicit new type choice, never for a no-op edit.
fn choose_fillet_type(extra: &mut serde_json::Map<String, Value>, index: usize, radius: &str) {
    let Some((_, key)) = fillet_choices().nth(index) else {
        return;
    };
    let prior = fillet_type(extra);
    if prior == index {
        return;
    }
    // Variable and Spline both end at an End Radius: one typed there goes with the switch. A
    // variable one still at its "1 mm" start, or a spline one still at the start radius, was not
    // typed and leaves the other type's own.
    let typed_end = match prior {
        2 => extra.get("radius2").and_then(Value::as_str).filter(|end| *end != "1 mm").map(str::to_owned),
        4 => extra
            .get("radii")
            .and_then(Value::as_array)
            .and_then(|r| r.last())
            .and_then(Value::as_str)
            .filter(|end| *end != radius)
            .map(str::to_owned),
        _ => None,
    };
    if index == 0 {
        extra.remove("type");
    } else {
        extra.insert("type".into(), json!(key));
    }
    // Each type retains its draft options; command assembly filters the inactive type.
    if index == 2 {
        match &typed_end {
            Some(end) => {
                extra.insert("radius2".into(), json!(end));
            }
            None => {
                extra.entry("radius2").or_insert_with(|| json!("1 mm"));
            }
        }
        extra.entry("mid").or_insert_with(|| json!([]));
    }
    if index == 4 {
        let mut radii = spline_radii(extra, radius);
        if let (Some(end), Some(last)) = (typed_end, radii.last_mut()) {
            *last = end;
        }
        extra.insert("radii".into(), json!(radii));
    }
}

/// Delete's two modes, side by side at the top of Remove and Delete Face (#22513): Bodies removes
/// whole bodies, Faces takes faces out and heals the gap. Choosing the other mode turns the dialog
/// into the other command, its picks starting again, and Repeat then repeats that command. An edit
/// of either feature keeps its command.
fn delete_mode_row(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let faces = match d.kind {
        Kind::Remove => false,
        Kind::DeleteFaces { .. } => true,
        _ => return,
    };
    if d.editing.is_some() {
        return;
    }
    let mut selected = usize::from(faces);
    render(host, [Field::segments("delete_mode", "ui.delete_mode", &mut selected, &["Bodies", "Faces"], &[])]);
    if selected == usize::from(faces) {
        return;
    }
    let command = if selected == 1 { "face.delete" } else { "solid.remove" };
    let Some(other) = Dialog::for_command(app, command) else { return };
    if let Some(spec) = solidcraft_engine::find_command(command) {
        app.last_command = Some((spec.id.to_string(), spec.label.to_string()));
    }
    d.kind = other.kind;
    d.inputs = other.inputs;
    d.active = 0;
    d.error = None;
}

/// Variable and spline radii have separate field and parameter identities.
fn variable_fillet_rows(
    host: &mut impl ToolBody,
    session: &solidcraft_engine::Session,
    extra: &mut serde_json::Map<String, Value>,
    kind: usize,
    radius: &str,
    station_ids: &mut Vec<crate::tool_form::draft_id::DraftId>,
) -> bool {
    let prior_swap = extra.get("swap_ends").and_then(Value::as_bool).unwrap_or(false);
    let mut swap = prior_swap;
    let mut fields = Vec::new();
    if kind == 4 {
        let mut radii = spline_radii(extra, radius);
        let count = radii.len();
        let ids: Vec<_> = (0..count).map(|i| format!("control_radius_{i}")).collect();
        fields.push(Field::toggle("spline_swap_ends", "Swap Ends", &mut swap));
        for (i, (value, id)) in radii.iter_mut().zip(&ids).enumerate() {
            fields.push(Field::positive(id, if i + 1 == count { "End Radius" } else { "Control Radius" }, value, ""));
        }
        let enter = render(host, [Field::section("spline_radius", "Variable Radius", true, fields)]);
        if swap != prior_swap {
            extra.insert("swap_ends".into(), json!(swap));
        }
        extra.insert("radii".into(), json!(radii));
        return enter;
    }
    let mut end = extra.get("radius2").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| length_default(session, "1"));
    fields.extend([Field::positive("end_radius", "End Radius", &mut end, ""), Field::toggle("variable_swap_ends", "Swap Ends", &mut swap)]);
    let mut mids = mid_points(extra);
    let n = mids.len();
    let mut removed = vec![false; n];
    station_ids.resize_with(n, Default::default);
    let identities: Vec<_> = station_ids
        .iter()
        .map(|id| {
            let [heading, position, radius] = ["mid_heading", "mid_position", "mid_radius"].map(|role| id.key(role));
            let target = format!("dialog:button:{heading}:Delete");
            [heading, position, radius, target]
        })
        .collect();
    for (((position, value), [heading, position_id, radius_id, target]), remove) in mids.iter_mut().zip(&identities).zip(&mut removed) {
        fields.push(Field::removable_group(
            heading,
            "Mid Radius",
            vec![
                Field::numeric(position_id, crate::tool_form::Numeric::Number("Position", position, 0.01..=0.99, 0.01, ""))
                    .with_help(solidcraft_ui_text::tr_label("Position along the edge, 0 at the start end, 1 at the other")),
                Field::positive(radius_id, "Mid Radius", value, ""),
            ],
            solidcraft_ui_intent::form::CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove this point"), target, clicked: remove },
        ));
    }
    let mut add = false;
    let previous_smooth = extra.get("smooth").and_then(Value::as_bool).unwrap_or(false);
    let mut smooth = previous_smooth;
    fields.extend([
        Field::action("add_mid_radius", "Add Mid Radius", n < 20, &mut add),
        Field::toggle("smooth", "ui.fillet_smooth_radius", &mut smooth),
    ]);
    let enter = render(host, [Field::section("variable_radius", "Variable Radius", true, fields)]);
    if let Some(i) = removed.iter().position(|remove| *remove) {
        mids.remove(i);
        station_ids.remove(i);
    }
    if add && mids.len() < 20 {
        let last = mids.iter().map(|m| m.0).fold(0.0, f64::max);
        mids.push((((last + 1.0) * 0.5).min(0.99), radius.to_string()));
        station_ids.push(Default::default());
    }
    if swap != prior_swap {
        extra.insert("swap_ends".into(), json!(swap));
    }
    if smooth != previous_smooth {
        extra.insert("smooth".into(), json!(smooth));
    }
    extra.insert("radius2".into(), json!(end));
    extra.insert("mid".into(), json!(mids));
    enter
}

/// Native resources and independent manager windows stay at the presentation boundary.
pub(super) fn rows(app: &mut SolveApp, ctx: &egui::Context, d: &mut Dialog, ui: &mut egui::Ui) -> bool {
    let manager_hint = match &d.kind {
        Kind::Material { .. } => Some("manage.material_hint"),
        Kind::Motion(crate::dialogs_motion::Mo::Configurations { .. }) => Some("manage.config_hint"),
        _ => None,
    };
    if let Some(hint) = manager_hint {
        let mut host =
            super::tool_body::DesktopToolBody::new(ui, app.preferences.origin_plane_names.facing(&app.cam), app.issue_report.draft.is_none());
        host.show([Field::hint("manage", solidcraft_ui_text::tr_by_id(hint))]);
        let range = 0..d.inputs.len();
        if !range.is_empty() {
            picks_range(&mut host, d, &app.session, range, PickLayout::Group);
        }
        host.advance_focus(d);
    }
    match &mut d.kind {
        Kind::Part(part) => crate::dialogs_parts::prepare_preview(ctx, app, part),
        Kind::SaveMesh(mesh) => crate::dialogs_save_mesh::prepare_images(ctx, app, mesh),
        Kind::Sheet(sheet @ crate::dialogs_sheet::Sm::Flange { .. }) => crate::dialogs_sheet::remember_profile_sketch(app, ctx, sheet, false),
        Kind::Motion(motion @ crate::dialogs_motion::Mo::Configurations { .. }) => {
            crate::dialogs_motion::window_rows(app, ui, motion);
            error_rows(app, ctx, d, ui);
            return false;
        }
        Kind::Material { .. } => {
            d.sync_material(&app.session);
            if let Kind::Material { index, editor } = &mut d.kind {
                crate::material_editor::rows(app, ui, index, editor);
            }
            error_rows(app, ctx, d, ui);
            return false;
        }
        _ => {}
    }
    let mut enter = false;
    let weld = matches!(d.kind, Kind::Weld(_));
    let mut body = |ui: &mut egui::Ui| {
        let mut host =
            super::tool_body::DesktopToolBody::new(ui, app.preferences.origin_plane_names.facing(&app.cam), app.issue_report.draft.is_none());
        enter = super::tool_body::describe(app, d, &mut host) | host.enter;
    };
    if weld {
        crate::tool_form::groups::stack(ui, body);
    } else {
        body(ui);
    }
    if let Kind::Sheet(sheet) = &mut d.kind {
        crate::dialogs_sheet::remember_profile_sketch(app, ctx, sheet, true);
    }
    error_rows(app, ctx, d, ui);
    enter
}

/// The **Sketch curves** tick of the STEP and IGES options, with what it does under it.
fn sketch_curves_fields<'a>(app: &SolveApp, on: &'a mut bool) -> [Field<'a>; 2] {
    [
        Field::toggle("sketch_curves", tr!(app, "Sketch curves"), on).target("dialog:export:sketch_curves"),
        Field::content("sketch_curves_help", crate::tool_form::Content::Note(tr!(app, "step_export.sketch_curves_help"))),
    ]
}

/// Build the common tool body in the order its values and picks depend on each other.
pub(super) fn describe(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let mut enter = false;
    if matches!(d.kind, Kind::Sketch | Kind::SketchModify(_) | Kind::Text(_) | Kind::TextMove(_) | Kind::EditParam { .. }) {
        let prompt = if let Some(input) = d.active_input() {
            tr(hint(input)).to_owned()
        } else {
            let key = match d.kind {
                Kind::Text(_) => "sketch_panel.text_hint",
                Kind::TextMove(_) => "sketch_panel.move_hint",
                Kind::EditParam { .. } => "sketch_panel.dimension_hint",
                _ => "dialog.selection_guidance",
            };
            tr(key).to_owned()
        };
        render(host, [Field::hint("tool", &prompt).with_help(&prompt)]);
        if matches!(&d.kind, Kind::SketchModify(k) if k.previews()) {
            let label = d.active_input().map(|input| tr(input.label)).unwrap_or_else(|| tr("Objects"));
            let step = tr!("dialog.selection_step", step = &(d.active + 1).to_string(), total = &d.inputs.len().to_string(), input = label);
            render(host, [Field::hint("step", &step).with_help(tr!("dialog.selection_guidance"))]);
        }
    }
    // Trim explains incomplete picks before OK can be pressed, including a whole cutting sheet.
    if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::Trim { .. }))
        && d.error.is_none()
        && app.preview.error.is_none()
        && let Err(reason) = apply_commands(app, d)
    {
        render(host, [Field::hint("trim_missing_input", &reason).target("dialog:trim_missing_input")]);
    }
    // Split Face says why OK cannot take what is picked (a direction with a plane or face tool,
    // curves of two sketches, a curve since deleted) while it is disabled, not only once OK or
    // Enter is pressed. What is still to pick ("select the faces to split first") the waiting
    // pick field and the disabled OK already say, as before.
    if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. }))
        && d.error.is_none()
        && app.preview.error.is_none()
        && let Err(reason) = apply_commands(app, d)
        && !crate::dialogs::awaiting_selection(&reason)
    {
        render(host, [Field::hint("split_face_refusal", &reason).target("dialog:split_face_refusal")]);
    }
    let manage_hint = match &d.kind {
        Kind::Appearance(_) => Some("manage.appearance_hint"),
        Kind::Sheet(crate::dialogs_sheet::Sm::Rules { .. }) | Kind::Plastic(crate::dialogs_plastic::Pl::Rules { .. }) => Some("manage.rules_hint"),
        Kind::Plastic(crate::dialogs_plastic::Pl::Assign { .. }) => Some("manage.assign_hint"),
        _ => None,
    };
    if let Some(key) = manage_hint {
        render(host, [crate::tool_form::Field::hint("manage", tr(key))]);
    }
    // Plane, Axis or Point: which method the window stands in for, and the Type row to change it
    // here rather than cancelling the window and running another command (#17274).
    if let Some(hint) = d.auto.as_ref().map(super::auto::hint) {
        render(host, [crate::tool_form::Field::hint("auto", &hint)]);
        super::auto::type_row(app, d, host);
    }
    placement_row(d, host, app);
    delete_mode_row(app, d, host);
    split_trim::mode(host, d);
    crate::dialogs_sweep::grow_loft_rails(d);
    if crate::hole_refs::takes(d) {
        // Each reference edge with its distance (#37, #6380).
        enter |= crate::hole_refs::input_rows(d, host, &app.session, app.preferences.length_decimals);
    } else if matches!(d.kind, Kind::PatternRect { .. }) {
        // Each direction's pick shows in its own group, with its quantity and spacing (#9634).
        picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
    } else if matches!(d.kind, Kind::Align { .. }) {
        enter |= align_rows(app, d, host);
    } else if matches!(d.kind, Kind::Move { .. }) {
        // Object (above), Selection, then the Move Type and its own picks.
        picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
        crate::dialogs_move::type_row(app, d, host);
        let n = d.inputs.len();
        picks_range(host, d, &app.session, 1..n, PickLayout::Inline);
    } else if matches!(d.kind, Kind::TransformFace { .. }) {
        picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
        let mode = if transform_face::pivot_input(d).is_some() {
            2
        } else {
            usize::from(matches!(d.kind, Kind::TransformFace { explicit_pivot: true, .. }))
        };
        let mut selected = mode;
        render(host, [Field::choice("transform_face_pivot", "Pivot", &mut selected, &["Picked point", "Custom", transform_face::PICK_ON_FACE])]);
        if selected != mode {
            transform_face::set_pivot_mode(d, selected);
            if selected == 2 {
                host.clear_focus();
                app.preview.clear();
            }
        }
        if selected == 2 && !sels(d, 0).is_empty() {
            picks_range(host, d, &app.session, 1..2, PickLayout::Inline);
        }
        transform_face::at_plate_row(host, &app.session, d);
    } else if matches!(d.kind, Kind::ShaftSpline(_)) {
        // The face a part's teeth start from shows once the part's round face is picked (#17693).
        for rows in crate::dialogs_shaft_spline::shown_picks(&d.inputs) {
            picks_range(host, d, &app.session, rows, PickLayout::Inline);
        }
    } else if let Kind::CellGrid(c) = &d.kind {
        // The cell's profile shows with the Sketch shape only.
        let shown = crate::dialogs_cell_grid::shown_picks(c);
        picks_range(host, d, &app.session, shown, PickLayout::Inline);
    } else if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::Boundary { .. })) {
        // A list of a network's curves names each curve, with its own continuity and strength (#24168).
        enter |= crate::boundary_curves::input_rows(app, d, host);
    } else if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::SplitFace { .. })) {
        // The faces and the splitting tool, the tool's curves one card each, then the direction.
        crate::dialogs_surface::sync_split_tool(&app.session, &mut d.inputs);
        picks_range(host, d, &app.session, 0..crate::dialogs_surface::SPLIT_TOOL + 1, PickLayout::Group);
        crate::dialogs_surface::split_curve_cards(app, d, host);
        let n = d.inputs.len();
        picks_range(host, d, &app.session, crate::dialogs_surface::SPLIT_TOOL + 1..n, PickLayout::Group);
        crate::command_sketch::offer_row(app, d, host);
    } else if matches!(d.kind, Kind::Frame(_)) {
        // The group switcher determines which path the pick row edits.
        crate::dialogs_frame::group_rows(host, d);
        picks_range(host, d, &app.session, 0..2, PickLayout::Inline);
    } else if matches!(d.kind, Kind::Loft { .. } | Kind::Surface(crate::dialogs_surface::Surf::Loft { .. }))
        && super::targets::own_inputs_end(&d.inputs) > 5
    {
        let n = super::targets::own_inputs_end(&d.inputs);
        picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
        picks_range(host, d, &app.session, 1..n, PickLayout::Scroll { visible_rows: 4.5 });
    } else if matches!(d.kind, Kind::Assembly(crate::dialogs_assembly::Asm::JointOrigin { .. })) {
        // The Mode first: the picks below are the ones it chooses.
        crate::dialogs_assembly::joint_origin_mode_row(app, host, d);
        let range = 0..d.inputs.len();
        picks_range(host, d, &app.session, range, PickLayout::Group);
    } else {
        let range = 0..d.visible_input_count();
        if !range.is_empty() {
            picks_range(host, d, &app.session, range, PickLayout::Group);
        }
        crate::command_sketch::offer_row(app, d, host);
    }
    // A loft's sections, as its picks make them, to move about or reverse (#34781).
    crate::loft_sections::rows(app, d, host);
    host.advance_focus(d);
    split_trim::piece_row(app, d, host);
    d.sync_material(&app.session);
    // The pick boxes a control shows, each presented right under the field that reveals it.
    let picks = crate::dialogs::PickSlots::new(d, &app.session, app.preferences.origin_plane_names.facing(&app.cam), host.keyboard_elsewhere());
    let mut picks = host.hold_picks(picks);
    // The Hole dialog's dropdowns preview each choice on a copy of the form as it stands.
    let hole_form = matches!(d.kind, Kind::Hole { .. }).then(|| (d.kind.clone(), to_object_on(&d.inputs)));
    let project_tool = matches!(d.kind, Kind::SketchProject { .. });
    match &mut d.kind {
        Kind::Appearance(k) => enter |= crate::dialogs_appearance::rows(app, host, k, &d.inputs),
        Kind::Motion(k) => enter |= crate::dialogs_motion::rows(app, host, k, &mut d.inputs),
        Kind::PartSize(k) => enter |= crate::dialogs_part_size::rows(app, host, k),
        Kind::SaveMesh(k) => enter |= crate::dialogs_save_mesh::rows(app, host, k, &mut d.inputs),
        Kind::UrdfExport(f) => enter |= crate::dialogs_urdf::rows(host, f),
        Kind::SdfExport(f) => crate::dialogs_sdf::rows(host, f),
        Kind::StepExport { named_selections, pmi, edition, sketch_curves } => {
            let mut fields = Vec::new();
            if app.session.named_face_selections().next().is_some() {
                fields.push(
                    Field::toggle("named_selections", tr!(app, "step_export.named_selections"), named_selections)
                        .target("dialog:step:named_selections"),
                );
                fields.push(Field::content("step_names_help", crate::tool_form::Content::Note(tr!(app, "step_export.named_selections_help"))));
            }
            let has = app.session.doc.has_pmi();
            *pmi &= has;
            let help = if !has {
                tr!(app, "step_export.pmi_none")
            } else if app.session.doc.occurrences.is_empty() {
                tr!(app, "step_export.pmi_help")
            } else {
                tr!(app, "step_export.pmi_components")
            };
            fields.push(Field::toggle("pmi", tr!(app, "step_export.pmi"), pmi).enabled(has).target("dialog:step:pmi"));
            fields.push(Field::content("step_pmi_help", crate::tool_form::Content::Note(help)));
            let editions = ["step_export.edition_1", "step_export.edition_3", "step_export.edition_4"];
            fields.push(Field::choice("step_edition", tr!(app, "step_export.edition"), edition, &editions).target("dialog:step:edition"));
            fields.push(Field::content("step_edition_help", crate::tool_form::Content::Note(tr!(app, "step_export.edition_help"))));
            fields.extend(sketch_curves_fields(app, sketch_curves));
            enter |= render(host, fields)
        }
        Kind::IgesExport { sketch_curves } => enter |= render(host, sketch_curves_fields(app, sketch_curves)),
        Kind::Package(f) => crate::dialogs_package::rows(host, f),
        Kind::ViewDxf { dashed, tolerance, zero_origin, omit_tangent } => {
            crate::dialogs_view_dxf::rows(app, host, dashed, tolerance, zero_origin, omit_tangent)
        }
        Kind::ViewNavigator(form) => crate::view_gizmo::rows(app, host, form, &d.inputs),
        Kind::InsertDrawing(p) => crate::dialogs_insert_drawing::rows(app, host, p),
        Kind::InsertAirfoil(a) => crate::dialogs_insert_airfoil::rows(host, a),
        Kind::Gear(g) => crate::dialogs_gear::rows(host, g),
        Kind::ShaftSpline(k) => {
            // A face taken by a row it does not belong in goes to its own row (a bore out of Shaft, a shaft out
            // of Bore, a start face out of a round face's row). After any change of the picks the row that
            // waits next takes the next click: the face a picked part's teeth start from, before any other
            // free row.
            if crate::dialogs_shaft_spline::sort_picks(app, k, &mut d.inputs).is_some()
                && let Some(next) = crate::dialogs_shaft_spline::next_pick(&d.inputs)
            {
                d.active = next;
            }
            enter |= crate::dialogs_shaft_spline::rows(app, host, k, &d.inputs)
        }
        Kind::InsertDesign(f) => crate::dialogs_insert_design::rows(host, f),
        Kind::Sketch => {
            let edge_on = edge_on_origin_planes(&app.cam);
            if !edge_on.is_empty() {
                let text = tr!("sketch_panel.edge_on_hint", planes = &edge_on.join(", "));
                render(host, [crate::tool_form::Field::hint("edge_on", &text)]);
            }
            if d.error.is_some() && matches!(d.inputs.first().and_then(|i| i.items.first()), Some(Sel::Face { .. })) {
                // What the button does, said plainly: the sketch is made on the face's plane as it is
                // now, and does not follow later edits of the face (#16523).
                if fixed_plane_offer(host, tr!("ui.sketch_use_fixed_plane_explained")) {
                    d.extra.insert("fixed_plane".into(), json!(true));
                }
            }
        }
        Kind::SketchIntersect { bodies, projection_link, construction } | Kind::SketchProject { bodies, projection_link, construction } => {
            let Some(input) = d.inputs.first_mut() else { return enter };
            let project = project_tool;
            let mut selected = usize::from(*bodies);
            let mut fields = Vec::new();
            fields.extend([
                Field::segments("filter", tr!("ui.sketch_intersect_selection_filter"), &mut selected, &["Geometry", "Bodies"], &[]),
                Field::toggle("projection_link", tr!("ui.sketch_intersect_projection_link"), projection_link),
                Field::toggle("construction", tr!("ui.construction"), construction),
            ]);
            render(host, fields);
            if *bodies != (selected == 1) {
                *bodies = selected == 1;
                // Swap the complete role, including chain history. Only the visible role feeds the command.
                let alternate = d.projection_alternate.get_or_insert_with(|| {
                    let accept = if *bodies {
                        BODIES
                    } else if project {
                        super::PROJECT_GEOMETRY
                    } else {
                        super::INTERSECT_GEOMETRY
                    };
                    let slot = SelInput::new(input.label, accept, true);
                    Box::new(if project && !*bodies { slot.chains() } else { slot })
                });
                std::mem::swap(input, alternate);
            }
        }
        Kind::SketchModify(k) => {
            let two_parallel_lines = crate::sketch_modify_ui::picks_two_parallel_lines(app, &d.inputs);
            let allow_spatial = !app.session.sheet_sketching();
            enter |= crate::sketch_modify_ui::rows(host, k, &app.session.doc, two_parallel_lines, allow_spatial, &mut d.extra);
            if matches!(k, crate::sketch_modify_ui::Mod::Move { .. }) && crate::sketch_move_ui::enabled(&d.extra) && d.active > 1 {
                d.active = 0;
                d.awaiting_pick = false;
            }
        }
        Kind::Text(k) => enter |= crate::sketch_text::rows(host, k, &app.session.doc, &mut d.inputs, &mut d.active),
        Kind::TextMove(k) => enter |= crate::sketch_text_move::rows(host, k),
        Kind::EditParam { name, expr } => {
            enter |= render(
                host,
                [Field::accessory("edit_parameter", crate::tool_form::Accessory::InitialFocus { label: name, text: expr, expression: true })],
            );
        }
        Kind::Extrude { distance, direction, operation, auto_op, smart, distance2, to_offset, all, all2, to_offset2, .. } => {
            let mut name = d.extra.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let old_name = name.clone();
            let reversed = matches!(*direction, 1 | TWO_SIDES_REVERSED);
            let mode = if two_sided(*direction) { 1 } else { usize::from(*direction == 2) * 2 };
            let mut new_mode = mode;
            let to_next = d.extra.get("to_next").and_then(Value::as_bool).unwrap_or(false);
            let old_extent = if to_object_on(&d.inputs) {
                1
            } else if to_next {
                3
            } else {
                usize::from(*all) * 2
            };
            let mut extent = old_extent;
            let mut picked_extent = false;
            enter |= render(
                host,
                [
                    Field::text("name", "Name", &mut name, ""),
                    Field::choice("ex_dir", "Direction", &mut new_mode, &["One Side", "Two Sides", "Symmetric"]),
                    Field::pick_choice("ex_ext", "Extent Type", &mut extent, &["Distance", "To Object", "All", "To Next"], &mut picked_extent)
                        .with_help(&extrude_tip("Extent Type", tr!("ui.extrude_extent_tip")))
                        .reveals(&[TO_OBJECT]),
                ],
            );
            if name != old_name {
                d.extra.insert("name".into(), json!(name));
            }
            if mode != new_mode {
                *direction = match new_mode {
                    1 if reversed => TWO_SIDES_REVERSED,
                    1 => TWO_SIDES,
                    2 => 2,
                    _ => usize::from(reversed),
                };
                d.extra.insert("convention".into(), json!(solidcraft_engine::doc::ExtrudeConvention::TotalDistance));
                smart.manual_dir = true;
                *auto_op = false;
            }
            *all = extent == 2;
            // To Next: each part of the profile runs on to the first face of a body in its way.
            if extent == 3 {
                d.extra.insert("to_next".into(), json!(true));
            } else {
                d.extra.remove("to_next");
            }
            d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT, extent == 1);
            if picked_extent
                && extent == 1
                && let Some(at) = d.inputs.iter().position(|i| i.label == TO_OBJECT)
            {
                d.active = at;
            }
            match extent {
                0 => enter |= render(host, [Field::expr("distance", "Distance", distance, "")]),
                1 => {
                    let before = d.extra.get("extend_to_face").and_then(Value::as_bool).unwrap_or(false);
                    let mut extend = before;
                    enter |= render(
                        host,
                        [
                            Field::expr("to_offset", "To Offset", to_offset, ""),
                            Field::toggle("extend_to_face", "ui.extend_to_face", &mut extend).with_help(tr!("ui.extrude_extend_to_face_tip")),
                        ],
                    );
                    if before != extend {
                        d.extra.insert("extend_to_face".into(), json!(extend));
                    }
                }
                _ => {}
            }
            if old_extent == 1 && extent != 1 {
                d.mode_drafts.extend_to_face = d.extra.remove("extend_to_face");
            } else if old_extent != 1
                && extent == 1
                && let Some(extend) = d.mode_drafts.extend_to_face.take()
            {
                d.extra.insert("extend_to_face".into(), extend);
            }
            if mode != new_mode && mode == 1 {
                d.mode_drafts.second_to_object = object_on(&d.inputs, TO_OBJECT2);
            }
            if two_sided(*direction) {
                if mode != new_mode && d.mode_drafts.second_to_object {
                    d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT2, true);
                }
                let mut extent2 = if object_on(&d.inputs, TO_OBJECT2) { 1 } else { usize::from(*all2) * 2 };
                render(
                    host,
                    [Field::choice("ex_ext2", "ui.extrude_extent_type_2", &mut extent2, &["Distance", "To Object", "All"]).reveals(&[TO_OBJECT2])],
                );
                *all2 = extent2 == 2;
                d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT2, extent2 == 1);
                match extent2 {
                    0 => enter |= render(host, [Field::expr("distance2", "Distance 2", distance2, "")]),
                    1 => enter |= render(host, [Field::expr("to_offset2", "ui.extrude_to_offset_2", to_offset2, "")]),
                    _ => {}
                }
            } else {
                d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT2, false);
            }
            if crate::op_auto::component_op_row(host, "ex_op", operation, &mut d.op_auto) {
                *auto_op = false;
                smart.point_cut = OPS.get(*operation) == Some(&"cut") && !smart.manual_dir;
            }
            // Join, Cut and Intersect take their bodies in Target Bodies. A body picked there is a
            // choice by hand, so Extrude's automatic operation stops changing it.
            super::targets::set_input(&mut d.inputs, &mut d.active, &mut d.extra, *operation);
            if super::targets::picked_by_hand(&d.inputs, &d.auto_targets) {
                *auto_op = false;
            }
            if let Some(note) = super::targets::hidden_joined_note(app, *operation) {
                render(host, [Field::warning("targets_hidden_joined", &note)]);
            }
            enter |= crate::dialogs_new_component::name_row(d, host);
            let cuts = crate::dialogs::keep_removed_offered(&d.kind);
            // Reborrow the draft after the host has presented the pick role. The shared
            // Field renderer keys Options and Advanced independently of conditional picks.
            let Kind::Extrude {
                direction,
                auto_op,
                smart,
                taper,
                taper_present,
                taper2,
                all2,
                start,
                offset_start,
                symmetric_offset,
                thin,
                wall,
                wall_side,
                wall2,
                ..
            } = &mut d.kind
            else {
                return enter;
            };

            let was_thin = *thin;
            let was_reversed = matches!(*direction, 1 | TWO_SIDES_REVERSED);
            let mut reverse = was_reversed;
            let second_wall = *wall_side == 3;
            let kept = keep_removed_value(&d.extra);
            let mut keep = kept;
            let thin_tip = extrude_tip("Thin Extrude", tr!("ui.extrude_thin_tip"));
            let reverse_tip = extrude_tip("Reverse Direction", tr!("ui.extrude_reverse_tip"));
            let location_tip = extrude_tip("Wall Location", tr!("ui.extrude_location_tip"));
            let wall_tip = extrude_tip("Wall Thickness", tr!("ui.extrude_wall_tip"));
            let outside_tip = extrude_tip("Thickness Outside", tr!("ui.extrude_outside_tip"));
            let mut options = vec![Field::toggle("thin", "Thin Extrude", thin).with_help(&thin_tip)];
            if *direction != 2 {
                options.push(Field::toggle("reverse", "Reverse Direction", &mut reverse).with_help(&reverse_tip));
            }
            if was_thin {
                options.extend([
                    Field::choice("ex_wall", "Wall Location", wall_side, &WALL_LABELS).with_help(&location_tip),
                    Field::positive("wall", "Wall Thickness", wall, "").with_help(&wall_tip),
                ]);
                if second_wall {
                    options.push(Field::positive("wall2", "Thickness Outside", wall2, "").with_help(&outside_tip));
                }
            }
            if cuts {
                options.push(keep_removed_field(&mut keep));
            }
            enter |= render(host, [Field::section("extrude_options", "Options", true, options)]);
            put_keep_removed(&mut d.extra, kept, keep);
            if was_reversed != reverse {
                *direction = if two_sided(*direction) { if reverse { TWO_SIDES_REVERSED } else { TWO_SIDES } } else { usize::from(reverse) };
                smart.manual_dir = true;
                *auto_op = false;
            }
            if was_thin != *thin {
                set_thin(&mut d.inputs, *thin);
                if *thin {
                    let curves = std::mem::take(&mut smart.thin_preselection);
                    // An automatic profile is provisional. A profile the user picked or
                    // cleared after opening takes priority over the opening curves.
                    if !curves.is_empty()
                        && !d.profile_selection_changed
                        && let Some(input) = d.inputs.first_mut()
                    {
                        input.items = curves;
                    }
                }
            }
            let old_start = if object_on(&d.inputs, FROM_OBJECT) { 2 } else { usize::from(*offset_start) };
            let mut start_mode = old_start;
            let expanded = old_start != 0 || *taper_present || !taper2.trim().is_empty();
            let taper_tip = extrude_tip("Taper Angle", tr!("ui.extrude_taper_tip"));
            let mut fields =
                vec![Field::choice("ex_start", "Start", &mut start_mode, &["Profile Plane", "Offset", "From Object"]).reveals(&[FROM_OBJECT])];
            if old_start != 0 {
                fields.push(Field::expr("start_offset", "Offset", start, ""));
            }
            let symmetric = *symmetric_offset;
            if *direction == 2 && old_start == 1 {
                fields.push(Field::toggle("symmetric_offset", "Symmetric Offset", symmetric_offset));
            }
            let first = taper.clone();
            let step_first = |text: &str, delta| angle_step(if text.trim().is_empty() { "0°" } else { text }, delta, 1.0, None);
            let step_second = |text: &str, delta| step_first(if text.trim().is_empty() { &first } else { text }, delta);
            if extrude_taper_shown(*direction, *thin, old_start == 1 && symmetric) {
                fields.push(Field::step("taper", "Taper Angle", taper, "", "1°", &step_first).with_help(&taper_tip));
                if two_sided(*direction) && !*all2 && !object_on(&d.inputs, TO_OBJECT2) {
                    fields.push(Field::step("taper2", "ui.taper_angle_2", taper2, &first, "1°", &step_second));
                }
            }
            enter |= render(host, [Field::section("extrude_advanced", "Advanced", expanded, fields)]);
            if *taper != first {
                *taper_present = !taper.trim().is_empty();
            }
            if start_mode != old_start {
                *offset_start = start_mode == 1;
                d.mode_drafts.object(&mut d.inputs, &mut d.active, FROM_OBJECT, start_mode == 2);
                // Offset and From Object both show the Offset row: a switch between them keeps
                // the offset typed there. Profile Plane hides it and gets it back on return.
                if (old_start == 0) != (start_mode == 0) {
                    std::mem::swap(start, &mut d.mode_drafts.start_offset);
                }
                if start_mode == 1 && start.is_empty() {
                    *start = length_default(&app.session, "5");
                }
            }
        }
        Kind::Fillet { radius, chamfer, chain, ctype, distance2, angle, flip, setback } => {
            if *chamfer {
                render(host, [Field::choice("ch_type", "Chamfer Type", ctype, &CHAMFER_TYPES)]);
            }
            let mut between = d.extra.contains_key("between_faces");
            let two_faces = matches!(selection::items(&d.inputs, 0), [Sel::Face { .. }, Sel::Face { .. }]);
            if !*chamfer && fillet_type(&d.extra) != FULL_ROUND && (between || two_faces) {
                render(host, [Field::toggle("between_faces", "ui.fillet_between_faces", &mut between).with_help(tr!("ui.fillet_between_faces_tip"))]);
                if between {
                    d.extra.insert("between_faces".into(), json!(true));
                } else {
                    d.extra.remove("between_faces");
                }
            }
            let mut rtype = fillet_type(&d.extra);
            if !*chamfer {
                let previous = rtype;
                // The Type row lists the section types; how a constant round meets its faces,
                // tangent (the circular round) or curvature continuous, is the Continuity row's.
                let labels = FILLET_SHOWN_TYPES.map(|k| fillet_choices().nth(k).map_or("Constant radius", |(label, _)| label));
                let mut shown = shown_fillet_type(rtype);
                render(host, [Field::choice("fi_type", "Type", &mut shown, &labels).with_help(tr!("ui.fillet_types_tip"))]);
                let picked = FILLET_SHOWN_TYPES.get(shown).copied().unwrap_or(FILLET_CONSTANT);
                if picked != shown_type_index(rtype) {
                    rtype = picked;
                }
                if matches!(rtype, FILLET_CONSTANT | FILLET_CURVATURE) {
                    let mut level = if rtype == FILLET_CURVATURE { 2 } else { 1 };
                    let note = tr!("ui.fillet_continuity_curvature_note");
                    let levels = fillet_levels(level);
                    let help = crate::dialogs_surface::continuity_help(levels, Some(note));
                    solidcraft_ui_intent::continuity::field("fi_continuity", "Continuity", &mut level, levels, &help, |field| render(host, [field]));
                    rtype = if level >= 2 { FILLET_CURVATURE } else { FILLET_CONSTANT };
                }
                if previous != rtype {
                    choose_fillet_type(&mut d.extra, rtype, radius);
                    if previous == FULL_ROUND || rtype == FULL_ROUND {
                        fillet_input(&mut d.inputs, &mut d.picked_edges, rtype == FULL_ROUND);
                        // a full round takes its own three faces, not the edges two of them share
                        d.extra.remove("between_faces");
                        between = false;
                    }
                }
            }
            let full_round = !*chamfer && rtype == FULL_ROUND;
            let two_distance_fillet = !*chamfer && rtype == 5;
            let (size_key, size_label) = if *chamfer {
                ("chamfer_distance", if *ctype == 0 { "Distance" } else { "Distance 1" })
            } else {
                match rtype {
                    1 => ("chord_length", "Chord length"),
                    2 => ("variable_start_radius", "Radius"),
                    3 => ("radius", "Radius"),
                    4 => ("spline_start_radius", "Radius"),
                    5 => ("fillet_distance_1", "ui.distance_1"),
                    _ => ("radius", "Radius"),
                }
            };
            if full_round {
                render(host, [Field::hint("full_round_order", tr!("ui.fillet_full_round_tip"))]);
            } else {
                enter |= render(host, [Field::positive(size_key, size_label, radius, "")]);
            }
            // A chamfer of two distances: the row the keyboard is in is the distance its arrow and
            // the canvas box follow.
            let mut editing = host.value_has_focus().then_some(0usize);
            if !*chamfer && rtype == 0 {
                fillet_fit_rows(app, host, &mut d.extra);
                if !between {
                    enter |= fillet_corner_rows(host, &app.session, &mut d.extra, &d.inputs, radius, setback);
                    fillet_unused_corner_rows(app, host, &mut d.extra, &mut d.corner_repick, &mut d.corner_unused);
                }
                fillet_turn_row(host, &mut d.extra);
            }
            if *chamfer && *ctype == 1 {
                enter |= render(host, [Field::positive("distance_2", "Distance 2", distance2, "")]);
                editing = host.value_has_focus().then_some(1usize).or(editing);
            }
            if let Some(k) = editing.filter(|_| *chamfer && *ctype == 1) {
                crate::canvas::note_chamfer_editing(&mut d.extra, k);
            }
            if two_distance_fillet {
                enter |= render(host, [Field::positive("fillet_distance_2", "ui.distance_2", distance2, "")]);
                render(host, [Field::toggle("fillet_flip_sides", "ui.fillet_flip_sides", flip).with_help(tr!("ui.fillet_flip_sides_tip"))]);
            }
            if *chamfer && *ctype == 2 {
                enter |= render(host, [Field::expr("angle", "Angle", angle, "")]);
            }
            if *chamfer && *ctype > 0 {
                render(host, [Field::toggle("flip", "Flip", flip)]);
            }
            if *chamfer {
                chamfer_corner_row(host, &app.session, &mut d.extra, &d.inputs, *ctype == 0);
                chamfer_one_plane_row(host, &mut d.extra, selection::items(&d.inputs, 0).len(), *ctype == 0);
            }
            // A round bigger than a face beside its edge keeps that face's far edge (#30466), the
            // default for a new fillet; off, it rolls past it, as a fillet saved before the
            // option does. Kept in `extra` as solid.fillet's `overflow`.
            let kept_edges = d.extra.get("overflow").and_then(Value::as_str) != Some("roll_past");
            let mut keep_edges = kept_edges;
            let mut sheet_corners = d.sheet_corners && !full_round && !between;
            let mut options = Vec::new();
            if !full_round && !between {
                options.push(Field::toggle("tangent_chain", "Tangent Chain", chain).with_help(tr!("ui.fillet_options_tip")));
                if !app.session.model.state().surface_sheets.is_empty() {
                    options.push(
                        Field::toggle("sheet_corners", "ui.sheet_panel_corners", &mut sheet_corners).with_help(tr!("ui.sheet_panel_corners_tip")),
                    );
                }
            }
            if !*chamfer && !full_round {
                // Greyed where it has no effect yet: a fillet other than a constant round of the
                // radius asked rolls past (#30612). It still saves `keep_edges`, so the fillet keeps
                // the edge once those land. Several edges picked at once keep theirs too, but for a
                // fillet from before they did (decision 214) while nothing is sent.
                // (not an option `fillet_option_applies` drops: a fillet's saved `overflow` is
                // always sent, so editing it never changes its choice)
                let applies = keep_edges_applies(&d.extra);
                let as_saved = !d.extra.contains_key("overflow")
                    && d.editing.and_then(|(id, _)| app.session.doc.feature(id)).is_some_and(|f| keeps_alone(&f.kind));
                let help = match (applies, as_saved) {
                    (false, _) => tr!("ui.fillet_keep_edges_not_here"),
                    (true, true) => tr!("ui.fillet_keep_edges_as_saved"),
                    (true, false) => tr!("ui.fillet_keep_edges_tip"),
                };
                options.push(Field::toggle("keep_edges", "ui.fair_keep_edges", &mut keep_edges).enabled(applies).with_help(help));
            }
            // How its rounds end on a curved face that stops at the wall: on its tangent plane, as a new
            // fillet's do, or on the face carried on, as a fillet saved before the option does: it shows
            // so, and sends no word until the row is changed.
            let unsaid = || {
                d.editing
                    .and_then(|(id, _)| app.session.doc.feature(id))
                    .is_some_and(|f| matches!(&f.kind, solidcraft_engine::doc::FeatureKind::Fillet { curved_end, .. } if curved_end.is_unsaid()))
            };
            let was_end = usize::from(d.extra.get(CURVED_END).and_then(Value::as_str).map_or_else(unsaid, |word| word == "follow"));
            let mut end = was_end;
            let ends: Vec<_> = CURVED_ENDS.iter().map(|(label, _)| *label).collect();
            if !*chamfer && !full_round {
                options.push(Field::choice("fillet_curved_end", "ui.fillet_curved_end", &mut end, &ends).with_help(tr!("ui.fillet_curved_end_tip")));
            }
            options.push(Field::toggle("preview", "Preview", &mut d.preview_enabled).with_help(tr!("ui.fillet_options_tip")));
            options.push(
                Field::toggle("color_edges", "ui.fillet_color_edges", &mut app.preferences.hover_edge_lit)
                    .with_help(tr!("ui.fillet_color_edges_tip")),
            );
            render(host, [Field::section("fillet_options", "Options", true, options)]);
            if keep_edges != kept_edges {
                d.extra.insert("overflow".into(), json!(if keep_edges { "keep_edges" } else { "roll_past" }));
            }
            if let Some((_, word)) = CURVED_ENDS.get(end).filter(|_| end != was_end) {
                d.extra.insert(CURVED_END.into(), json!(word));
            }
            if !*chamfer && matches!(rtype, 2 | 4) {
                enter |= variable_fillet_rows(host, &app.session, &mut d.extra, rtype, radius, &mut d.mode_drafts.fillet_stations);
            }
            d.set_sheet_corners(&app.session, sheet_corners);
            if !full_round && !between {
                blend_end_rows(app, host, d);
            }
        }
        Kind::PatternRect { .. } => {
            enter |= pattern_direction_group(app, d, host, 0);
            enter |= pattern_direction_group(app, d, host, 1);
            pattern_join_option(host, d);
            pattern_skip_group(app, d, host);
        }
        Kind::PatternCirc { count, angle } => {
            enter |= quantity_row(host, &app.session.doc, "quantity", "Quantity", count);
            enter |= render(
                host,
                [Field::step("total_angle", "Total angle", angle, "", "10 deg", &(|text, delta| angle_step(text, delta, 10.0, Some(360.0))))],
            );
            solid_pattern_alignment_row(host, &mut d.extra, 0);
            pattern_join_option(host, d);
            pattern_skip_group(app, d, host);
        }
        Kind::Hole { kind, opts, cb_diameter, cb_depth, cs_diameter, cs_angle, .. } => {
            let was_kind = *kind;
            let doc = &app.session.doc;
            let eval = |e: &str, k| doc.eval(e, k).ok();
            use crate::dialogs_hole::Choice;
            let preview = |choice| {
                let (form, to_object) = hole_form.as_ref()?;
                crate::dialogs_hole::preview_section(doc, form, *to_object, choice, &eval)
            };
            let mut extent = if to_object_on(&d.inputs) { 1 } else { usize::from(opts.all) * 2 };
            let mut tap = if opts.tapped { 2 } else { usize::from(opts.clearance) };
            let extent_preview = |i| preview(Choice::Extents(i));
            let kind_preview = |i| preview(Choice::Type(i));
            let tap_preview = |i| preview(Choice::Tap(i));
            let mut all_points = d.extra.get("all_points").and_then(Value::as_bool).unwrap_or(false);
            let mut flip = d.extra.get("flip").and_then(Value::as_bool).unwrap_or(false);
            use crate::tool_form::Accessory::HoleChoices;
            let extent_help = app.tr(crate::msg!("help.solid.hole"));
            let mut fields = vec![
                Field::accessory(
                    "hole_ext",
                    HoleChoices { label: "Extents", selected: &mut extent, options: &["Distance", "To Object", "All"], preview: &extent_preview },
                )
                .with_help(extent_help)
                .reveals(&[TO_OBJECT]),
            ];
            if opts.multiple {
                fields.extend([Field::toggle("all_points", "All Sketch Points", &mut all_points), Field::toggle("flip", "Flip", &mut flip)]);
            }
            fields.extend([
                Field::accessory("hole_kind", HoleChoices { label: "Hole Type", selected: kind, options: &HOLE_LABELS, preview: &kind_preview }),
                Field::accessory(
                    "hole_tap",
                    HoleChoices {
                        label: "Hole Tap Type",
                        selected: &mut tap,
                        options: &["Simple", "ui.hole_clearance", "Tapped"],
                        preview: &tap_preview,
                    },
                ),
            ]);
            render(host, fields);
            // Counterbore and Countersink both size the recess by its top diameter: a switch
            // between them keeps the one typed (owner, 2026-12-17). One still at its own default
            // (Ø9 and Ø10, `hole_defaults`) was not typed and leaves the other type's own value,
            // as Frame Member's profile switch does. Depth and angle differ.
            use crate::dialogs_hole::carry_top_diameter;
            match (was_kind, *kind) {
                (1, 2) => carry_top_diameter(opts, 1, 2, cb_diameter, &length_default(&app.session, "9"), cs_diameter, cs_angle),
                (2, 1) => carry_top_diameter(opts, 2, 1, cs_diameter, &length_default(&app.session, "10"), cb_diameter, cb_depth),
                _ => {}
            }
            opts.all = extent == 2;
            d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT, extent == 1);
            opts.clearance = tap == 1;
            opts.tapped = tap == 2;
            if opts.multiple {
                for (key, value) in [("all_points", all_points), ("flip", flip)] {
                    if value || d.extra.contains_key(key) {
                        d.extra.insert(key.into(), json!(value));
                    }
                }
            }
            // A clearance hole for a bolt: its size and fit set the diameter (ISO 273).
            if opts.clearance {
                enter |= crate::dialogs_hole::clearance_rows(host, opts);
                // A counterbore for a cap screw, a countersink for a countersunk one: the screw's
                // head sets the recess (#12321, #17728).
                match *kind {
                    1 => crate::dialogs_hole::head_row(host, opts, 1, cb_diameter, cb_depth),
                    2 => crate::dialogs_hole::head_row(host, opts, 2, cs_diameter, cs_angle),
                    _ => {}
                }
            }
            if opts.tapped {
                enter |= crate::dialogs_thread::hole_rows(host, &app.session.doc, opts);
                // A recalled size takes its own drill, as a size typed in the rows does.
                let before = opts.thread.clone();
                if let Some(r) = opts.custom_rows.as_deref_mut()
                    && crate::thread_sizes::rows(host, &app.session.doc, &mut app.preferences.thread_sizes, r, &mut opts.thread)
                {
                    crate::dialogs_thread::switch_drill(opts, before);
                }
                crate::dialogs_thread::hole_hand_row(host, &mut opts.hand);
                render(
                    host,
                    [
                        Field::toggle("thread_full_depth", "Full thread depth", &mut opts.thread_full_depth),
                        Field::toggle("modeled", "Modeled", &mut opts.modeled),
                    ],
                );
                // A modelled thread's inner end, towards the bottom, as the thread dialog's.
                if opts.modeled {
                    enter |= crate::dialogs_thread::end_rows(host, &mut opts.ease_out);
                }
                crate::dialogs_thread::hole_data_section(host, &app.session.doc, opts);
            }
            // Through all, the tip lies past the part.
            if !opts.all {
                let mut tip = usize::from(opts.angled);
                let tip_preview = |i| preview(Choice::Angled(i == 1));
                render(
                    host,
                    [Field::accessory(
                        "hole_tip",
                        HoleChoices { label: "Drill Point", selected: &mut tip, options: &["Flat", "Angle"], preview: &tip_preview },
                    )],
                );
                opts.angled = tip == 1;
            }
            // Counterbore only: the thickness of the layers a 3D printer bridges across its
            // floor; empty for none.
            if *kind == 1 {
                enter |= render(host, [Field::expr("bridge", "Bridge", &mut opts.bridge, solidcraft_ui_text::tr_label("None"))]);
            }
            // Countersink only: cylindrical access pocket above the cone; empty for none.
            if *kind == 2 {
                enter |= render(host, [Field::expr("head_clearance", "Head clearance", &mut opts.head_clearance, tr!("None"))]);
            }
            // The section through the hole, each size beside its dimension (#2171).
            let to_object = to_object_on(&d.inputs);
            // A seat on the far side, where a hole that comes out of the part comes out (#17908);
            // its sizes stand in the section below, at the bottom of the hole.
            if crate::dialogs_hole::far_side_offered(opts, to_object) {
                render(host, [Field::choice("hole_far", "ui.hole_far_side", &mut opts.far, &crate::dialogs::FAR_SEAT_LABELS)]);
            }
            enter |= crate::dialogs_hole::rows(doc, host, &mut d.kind, to_object, &eval);
            // A print allowance on the diameter, whatever sizes it, and on a recess the screw's
            // head sizes (#36051); empty for none. A modelled thread sets its own wall: none there.
            // Below the section, which keeps its place.
            if let Kind::Hole { opts, .. } = &mut d.kind
                && !(opts.tapped && opts.modeled)
            {
                enter |= render(host, [Field::expr("allowance", "ui.hole_allowance", &mut opts.allowance, tr!("None"))]);
            }
            // A blind hole deeper than its body goes right through: said here while the depth is set, not on the
            // finished hole.
            if let Some(note) = app.preview.hole_past_body.as_deref() {
                render(host, [Field::hint("hole_past_body", note)]);
            }
        }
        _ => enter |= additional_rows(app, d, host),
    }
    reverse_row(d, host);
    fixed_plane_rows(app, d, host);
    if let Some(picks) = picks.take().or_else(|| host.release_picks()) {
        picks.finish(d, host, &app.session);
    }
    enter |= edit_name_row(d, host);
    crate::hole_presets::options(app, host, d);
    enter |= body_name_row(d, host);
    if let Some(operation) = trailing_cut_options(&d.kind) {
        cut_options(host, &mut d.extra, operation);
    }
    enter
}

/// The operation of a window whose only option is Keep Removed Material (#29393), whose Options
/// section ends its form, after the Name and Body Name rows: a Revolve, Loft, Pipe, Thicken or a
/// solid primitive. Extrude and Coil show it in their own Options, Sweep in the Options above its
/// Advanced section.
fn trailing_cut_options(kind: &Kind) -> Option<usize> {
    match kind {
        Kind::Revolve { operation, .. }
        | Kind::Loft { operation, .. }
        | Kind::Pipe { operation, .. }
        | Kind::Surface(crate::dialogs_surface::Surf::Thicken { operation, .. }) => Some(*operation),
        Kind::Primitive { cmd, operation, .. } if crate::dialogs::KEEP_REMOVED_PRIMITIVES.contains(cmd) && *cmd != "solid.coil" => Some(*operation),
        _ => None,
    }
}

/// Keep Removed Material (#29393), offered while the operation is Cut: the cut keeps the material
/// it removes as a new body, which the Body Name row names where the window has one.
fn keep_removed_field(keep: &mut bool) -> Field<'_> {
    Field::toggle("keep_removed", "ui.cut_keep_removed", keep).with_help(tr!("ui.cut_keep_removed_tip"))
}

/// Keep Removed Material read from `extra` and written back once changed (as `keep_removed`), so an
/// edit that leaves it alone sends what the feature has.
fn keep_removed_value(extra: &serde_json::Map<String, Value>) -> bool {
    extra.get("keep_removed").and_then(Value::as_bool).unwrap_or(false)
}

fn put_keep_removed(extra: &mut serde_json::Map<String, Value>, before: bool, keep: bool) {
    if keep != before {
        extra.insert("keep_removed".into(), json!(keep));
    }
}

/// The Options section of a window whose only option is Keep Removed Material (#29393): shown while
/// the operation (`operation`, an index into `OPS`) is Cut.
fn cut_options(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>, operation: usize) {
    options_section(host, "cut_options", extra, &[], OPS.get(operation) == Some(&"cut"));
}

// Endplate Connector shows the name under its Member Ends.
pub(super) fn edit_name_row(d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    // Editing, the row holds the feature's name. Making one of `names_when_new`, it starts empty.
    let name = d.extra.get("feature_edit_name").and_then(Value::as_str);
    if !matches!(d.kind, Kind::Extrude { .. } | Kind::EndPlate(_)) && (d.editing.is_some() && name.is_some() || names_when_new(d)) {
        let mut name = name.unwrap_or_default().to_string();
        let enter = render(host, [Field::text("name", "Name", &mut name, "")]);
        d.extra.insert("feature_edit_name".into(), json!(name));
        return enter;
    }
    false
}

/// The Name row of a feature being edited: Enter in it.
pub(crate) fn name_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) -> bool {
    let Some(name) = extra.get("feature_edit_name").and_then(Value::as_str) else { return false };
    let mut name = name.to_string();
    let enter = render(host, [Field::text("name", "Name", &mut name, "")]);
    extra.insert("feature_edit_name".into(), json!(name));
    enter
}

/// The windows besides Extrude whose Name row is shown while the feature is made (#18668),
/// those of construction geometry among them (#32836).
/// Hole is left out: its window is already as tall as it can be without pushing its refusals out of
/// view.
pub(super) fn names_when_new(d: &Dialog) -> bool {
    if d.editing.is_some() {
        return false;
    }
    // Mirrored components are placements, with no feature to name.
    if matches!(d.kind, Kind::Mirror) && d.inputs.first().is_some_and(|i| i.accept == selection::OCCURRENCES) {
        return false;
    }
    matches!(d.kind, Kind::Fillet { .. } | Kind::Shell { .. } | Kind::Mirror | Kind::OffsetFaces { .. } | Kind::Rib { .. }) || names_construction(d)
}

/// The construction plane, axis and point windows (#32836): what they make is found again by
/// its name in the browser and in other tools' pickers, so it can be given as it is made.
fn names_construction(d: &Dialog) -> bool {
    matches!(
        d.kind,
        Kind::OffsetPlane { .. }
            | Kind::AnglePlane { .. }
            | Kind::TangentPlane { .. }
            | Kind::PathPlane { .. }
            | Kind::Midplane { .. }
            | Kind::Construct { .. }
    )
}

/// The Body Name row of a feature that makes a body of its own (New Body, or a Cut that keeps
/// the material it removes, #29393): empty names it as the command always has, a typed name is
/// sent as `body_name` (#20776).
fn body_name_row(d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    // Shown for every feature that can make a body, and greyed out unless the operation is New
    // Body or a Cut that keeps what it removes: a window whose operation is still being chosen
    // keeps its size instead of jumping as the row comes and goes (only those send the name, see
    // `apply_body_name`).
    let Some(new_body) = body_name_slot(&d.kind).map(|new_body| new_body || crate::dialogs::keeps_removed(d)) else { return false };
    let mut name = d.extra.get("body_name").and_then(Value::as_str).unwrap_or_default().to_string();
    let enter = render(host, [Field::text("body_name", "ui.body_name", &mut name, tr!("ui.body_name_hint")).enabled(new_body)]);
    if !new_body {
        return false;
    }
    if name.trim().is_empty() {
        d.extra.remove("body_name");
    } else {
        d.extra.insert("body_name".into(), json!(name));
    }
    enter
}

fn extra_segments(host: &mut impl ToolBody, label: &str, extra: &mut serde_json::Map<String, Value>, key: &str, choices: &[(&str, &str)]) {
    let current = extra.get(key).and_then(Value::as_str).and_then(|value| choices.iter().position(|(_, key)| *key == value)).unwrap_or(0);
    let mut selected = current;
    let labels: Vec<_> = choices.iter().map(|(label, _)| *label).collect();
    render(host, [Field::segments(key, label, &mut selected, &labels, &[])]);
    if selected != current {
        if selected == 0 {
            extra.remove(key);
        } else if let Some((_, value)) = choices.get(selected) {
            extra.insert(key.into(), json!(value));
        }
    }
}

/// Only user changes add optional JSON keys, preserving no-op feature edits.
/// A pattern of bodies or features: Join bodies if possible, which joins the copies with what they
/// copy where they touch (#21625). A pattern of components places occurrences, which never join.
fn pattern_join_option(host: &mut impl ToolBody, d: &mut Dialog) {
    if d.pattern_uses_faces() || d.inputs.first().is_some_and(|i| i.items.iter().any(|x| matches!(x, Sel::Occurrence { .. }))) {
        d.extra.remove("join");
        return;
    }
    extra_options(host, "pattern_join", &mut d.extra, &[("Join bodies if possible", "join")]);
}

fn extra_options(host: &mut impl ToolBody, id: &str, extra: &mut serde_json::Map<String, Value>, choices: &[(&str, &str)]) {
    options_section(host, id, extra, choices, false);
}

/// The Options section of `choices` (check boxes kept in `extra` by key), with Keep Removed
/// Material last when `keep_removed` (#29393). None at all when it would be empty.
fn options_section(host: &mut impl ToolBody, id: &str, extra: &mut serde_json::Map<String, Value>, choices: &[(&str, &str)], keep_removed: bool) {
    if choices.is_empty() && !keep_removed {
        return;
    }
    let mut values: Vec<bool> = choices.iter().map(|(_, key)| extra.get(*key).and_then(Value::as_bool).unwrap_or(false)).collect();
    let before = values.clone();
    let kept = keep_removed_value(extra);
    let mut keep = kept;
    let mut fields: Vec<Field<'_>> = choices.iter().zip(values.iter_mut()).map(|((label, key), value)| Field::toggle(key, label, value)).collect();
    if keep_removed {
        fields.push(keep_removed_field(&mut keep));
    }
    render(host, [Field::section(id, "Options", true, fields)]);
    for (((_, key), value), before) in choices.iter().zip(values).zip(before) {
        if value != before {
            extra.insert((*key).into(), json!(value));
        }
    }
    put_keep_removed(extra, kept, keep);
}

/// The message a primitive's size field is labelled with, by its parameter name: "Section size",
/// not `section_size`.
pub(crate) fn primitive_label(key: &str) -> &str {
    match key {
        "length" => "ui.length",
        "width" => "ui.width",
        "height" => "ui.height",
        "top_x_min" => "ui.wedge_top_x_min",
        "top_x_max" => "ui.wedge_top_x_max",
        "top_z_min" => "ui.wedge_top_z_min",
        "top_z_max" => "ui.wedge_top_z_max",
        "diameter" => "ui.diameter",
        "radius" => "ui.radius",
        "top_diameter" => "ui.top_diameter",
        "top_radius" => "ui.top_radius",
        "major" => "ui.major_radius",
        "minor" => "ui.minor_radius",
        "revolutions" => "ui.revolutions",
        "pitch" => "ui.pitch",
        "section_size" => "ui.section_size",
        _ => key,
    }
}

/// Cylinder, Sphere and Cone take their size as a diameter or a radius (#6609), a Cone both of its
/// sizes (#37527). Switching converts the size, so the part stays as it is, and OK sends the one shown.
fn round_size_row(host: &mut impl ToolBody, fields: &mut [(&'static str, String)]) {
    let Some((key, _)) = fields.iter().find(|(k, _)| matches!(*k, "diameter" | "radius")) else { return };
    let current = usize::from(*key == "radius");
    let mut selected = current;
    render(host, [Field::segments("size", "Size", &mut selected, &["Diameter", "Radius"], &[])]);
    if selected != current {
        let diameter = selected == 0;
        for (key, size) in fields.iter_mut() {
            *key = match (*key, diameter) {
                ("radius", true) => "diameter",
                ("diameter", false) => "radius",
                ("top_radius", true) => "top_diameter",
                ("top_diameter", false) => "top_radius",
                _ => continue,
            };
            *size = crate::length_input::scaled(size, diameter);
        }
    }
}

/// Which two of a coil's revolutions, height and pitch the dialog takes: 0 revolutions and pitch
/// (the default, kept out of the parameters), 1 height and pitch, 2 height and revolutions (#20674).
fn coil_size_by(extra: &serde_json::Map<String, Value>) -> usize {
    match extra.get("size_by").and_then(Value::as_str) {
        Some("height_pitch") => 1,
        Some("height_revolutions") => 2,
        _ => 0,
    }
}

/// The "Size by" choice of the Coil dialog. Choosing a height gives it a starting value.
fn coil_size_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>, default_height: &str) -> bool {
    const KEYS: &[&str] = &["", "height_pitch", "height_revolutions"];
    let current = coil_size_by(extra);
    let mut selected = current;
    render(
        host,
        [Field::choice(
            "coil_size_by",
            "ui.coil_size_by",
            &mut selected,
            &["ui.coil_by_revolutions_pitch", "ui.coil_by_height_pitch", "ui.coil_by_height_revolutions"],
        )],
    );
    if selected != current {
        match KEYS.get(selected) {
            Some(key) if !key.is_empty() => {
                extra.insert("size_by".into(), json!(key));
                extra.entry("coil_height").or_insert_with(|| json!(default_height));
            }
            _ => {
                extra.remove("size_by");
            }
        }
    }
    false
}

/// The coil's Height row, its text kept with the dialog's other options, and with a section of
/// its own, what it measures: the helix's centre line (the default, kept out of the parameters)
/// or the coil end to end (#20736).
/// A centre-line height is not an overall one (they differ by the section's size), so each
/// measure keeps the height typed for it in `other` while the other is shown, and gets it back
/// on return; the first visit starts at `default` (owner, 2026-12-17: a mode switch never
/// relabels a value).
fn coil_height_row(
    host: &mut impl ToolBody,
    extra: &mut serde_json::Map<String, Value>,
    from_sketch: bool,
    other: &mut Option<String>,
    default: &str,
) -> bool {
    let overall = !from_sketch && extra.get("height_measure").and_then(Value::as_str) == Some("overall");
    if !from_sketch {
        let mut selected = usize::from(overall);
        render(host, [Field::choice("coil_height_measure", "ui.coil_height_measure", &mut selected, &["ui.coil_center_line", "ui.coil_overall"])]);
        if selected != usize::from(overall) {
            let shown = extra.get("coil_height").and_then(Value::as_str).unwrap_or_default().to_string();
            let next = other.replace(shown).unwrap_or_else(|| default.to_string());
            extra.insert("coil_height".into(), json!(next));
            if selected == 1 {
                extra.insert("height_measure".into(), json!("overall"));
            } else {
                extra.remove("height_measure");
            }
        }
    }
    let mut height = extra.get("coil_height").and_then(Value::as_str).unwrap_or_default().to_string();
    let before = height.clone();
    // The helix's own height, centre line to centre line, which the coil's section reaches past;
    // or the coil's, end to end.
    let label = if overall { "ui.coil_overall_height" } else { "ui.coil_path_height" };
    let enter = render(host, [Field::expr("height", label, &mut height, "")]);
    if height != before {
        extra.insert("coil_height".into(), json!(height));
    }
    enter
}

/// The coil's axis, section, where the section sits on the diameter, the way it turns and where
/// it starts. A default stays out of the parameters, so OK on an unchanged edit keeps the coil.
/// A sketch profile is the section, so the section rows are hidden then. A cut (`cuts`) offers
/// Keep Removed Material among the coil's options (#29393).
fn coil_rows(
    host: &mut impl ToolBody,
    extra: &mut serde_json::Map<String, Value>,
    placed_axis: Option<Vec3>,
    picked_axis: bool,
    unresolved_axis: bool,
    from_sketch: bool,
    cuts: bool,
) -> bool {
    let placed_axis = placed_axis.map(pt);
    let mut axis = if unresolved_axis {
        String::new()
    } else {
        extra.get("axis").or(placed_axis.as_ref()).map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).unwrap_or_default()
    };
    let before = axis.clone();
    // A saved line, or a model edge no longer found, is no direction: the Axis row holds it and
    // describes it, as it does a pick, and the saved axis stays as it is until replaced (#29824).
    let held_by_axis_row = picked_axis || (!unresolved_axis && extra.get("axis").is_some_and(Value::is_object));
    let axis_enter = !held_by_axis_row && render(host, [Field::text("axis", "ui.direction", &mut axis, "Z (X, Y, Z, [x, y, z])")]);
    if axis != before {
        if axis.trim().is_empty() {
            extra.remove("axis");
        } else {
            let value = serde_json::from_str::<Value>(&axis).ok().filter(|v| v.is_array() || v.is_object()).unwrap_or_else(|| json!(axis.trim()));
            extra.insert("axis".into(), value);
        }
    }
    let enter = !from_sketch && coil_section_rows(host, extra);
    options_section(host, "coil_options", extra, &[("Clockwise", "clockwise"), ("Reverse Direction", "reversed")], cuts);
    enter || axis_enter
}

/// The primitive coil's own section: its shape, where it sits on the diameter and where it starts.
fn coil_section_rows(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) -> bool {
    const POSITIONS: [(&str, &str); 3] = [("Inside", "inside"), ("Center", "center"), ("Outside", "outside")];
    extra_segments(host, "Section", extra, "section", &[("Circular", "circular"), ("Square", "square"), ("Triangle", "triangle")]);
    let current = extra.get("section_position").and_then(Value::as_str).and_then(|v| POSITIONS.iter().position(|(_, key)| *key == v)).unwrap_or(1);
    let mut selected = current;
    render(host, [Field::segments("section_position", "Section position", &mut selected, &POSITIONS.map(|(label, _)| label), &[])]);
    if selected != current {
        match POSITIONS.get(selected) {
            Some((_, value)) if *value != "center" => {
                extra.insert("section_position".into(), json!(value));
            }
            _ => {
                extra.remove("section_position");
            }
        }
    }
    let mut angle = extra.get("start_angle").and_then(Value::as_str).unwrap_or_default().to_string();
    let before = angle.clone();
    let enter = render(
        host,
        [Field::step("start_angle", "Start angle", &mut angle, "0 deg", "10 deg", &(|text, delta| angle_step(text, delta, 10.0, None)))],
    );
    if angle != before {
        if angle.trim().is_empty() {
            extra.remove("start_angle");
        } else {
            extra.insert("start_angle".into(), json!(angle));
        }
    }
    enter
}

/// An angle text field stepped by `delta` arrows of `step_deg`: a plain number moves and keeps
/// its unit, an expression is left as typed, and `max_deg` stops the step past it.
pub(crate) fn angle_step(text: &str, delta: i64, step_deg: f64, max_deg: Option<f64>) -> Option<String> {
    let text = if text.trim().is_empty() { "0 deg" } else { text };
    let next = crate::dim_view::window::stepped(text, delta as f64, solidcraft_engine::doc::expr::Kind::Angle, "", 0.0, step_deg)?;
    match max_deg {
        Some(max) if delta > 0 && degrees(&next).is_some_and(|angle| angle > max + 1e-9) => None,
        _ => Some(next),
    }
}

/// The angle that stepped text writes, in degrees: a number with an optional unit, as the
/// stepping keeps it ("360 deg", "0,5 deg", "6.2 rad"); None for anything else.
fn degrees(text: &str) -> Option<f64> {
    let text = text.trim();
    let split = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | ' '))).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let value = parse_number(number)?;
    let (kind, per_unit) = solidcraft_engine::doc::expr::unit_info(if unit.trim().is_empty() { "deg" } else { unit.trim() })?;
    matches!(kind, solidcraft_engine::doc::expr::Kind::Angle).then(|| value * per_unit * 180.0 / std::f64::consts::PI)
}

/// Each compact menu covers all eight subsets of the three source axes.
/// Keep only the command's six booleans with the dialog, even on tool repeat.
fn align_frame_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    use crate::dialogs_align::frames;
    let mut on = frames::enabled(d);
    render(host, [Field::toggle("align_match", tr!("align.match"), &mut on).target("dialog:align:match").with_help(tr!("align.match_tip"))]);
    frames::configure(d, on);
    if on {
        picks_range(host, d, &app.session, 3..5, PickLayout::Inline);
        let mut enabled = frames::axes(d);
        let directions = ["U V W", "U", "V", "W", "U V", "U W", "V W", tr!("None")];
        let masks = [7u8, 1, 2, 4, 3, 5, 6, 0];
        for (start, id, label) in [(0, "align_travel", tr!("align.travel")), (3, "align_turn", tr!("align.turn"))] {
            let bits = |m: u8| [m & 1 != 0, m & 2 != 0, m & 4 != 0];
            let mut selected = masks.iter().position(|m| bits(*m) == enabled[start..start + 3]).unwrap_or(0);
            render(host, [Field::choice(id, label, &mut selected, &directions).with_help(tr!("align.axes_tip"))]);
            if let Some(&m) = masks.get(selected) {
                enabled[start..start + 3].copy_from_slice(&bits(m));
            }
        }
        d.extra.insert("match_axes".into(), json!(enabled));
    }
    on
}

/// Align (#21331): From, To, Flip and Angle on top; the axes, Object Type and the bodies or
/// components that move besides the From pick's under Options; the snaps under Advanced.
fn align_rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    picks_range(host, d, &app.session, 1..d.inputs.len().min(3), PickLayout::Inline);
    if crate::dialogs_align::cumulative::rows(app, d, host) {
        if d.align_matches.as_ref().is_some_and(|s| s.is_empty()) && host.expanded("align_options", "Options", false) {
            align_object_type_row(d, host);
            picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
        }
        return false;
    }
    let blocked = crate::dialogs_align::flip_blocked(app, d);
    let Kind::Align { flip, components, axes, angle } = &mut d.kind else { return false };
    let (mut on, components, mut xyz, mut turn) = (*flip, *components, *axes, angle.clone());
    // Flip is drawn off and disabled with the reason it has no effect; its ticked value is kept.
    let mut off = false;
    let flip_field = Field::toggle("flip", "Flip", if blocked.is_some() { &mut off } else { &mut on }).enabled(blocked.is_none());
    render(
        host,
        [match blocked {
            Some(why) => flip_field.with_help(solidcraft_ui_text::tr_by_id(why)),
            None => flip_field,
        }],
    );
    let matching = align_frame_rows(app, d, host);
    // A turn about the target's direction after the move (#6257).
    let may_turn = !matching || crate::dialogs_align::frames::axes(d)[3..].contains(&true);
    let enter =
        (!components || matching) && render(host, [Field::expr("angle", "Angle", &mut turn, solidcraft_ui_text::tr_label("none")).enabled(may_turn)]);
    if let Kind::Align { flip, angle, .. } = &mut d.kind {
        (*flip, *angle) = (on, turn);
    }
    if host.expanded("align_options", "Options", false) {
        if !components && !matching {
            let [x, y, z] = &mut xyz;
            render(host, [Field::toggle("x", "X", x), Field::toggle("y", "Y", y), Field::toggle("z", "Z", z)]);
        }
        align_object_type_row(d, host);
        picks_range(host, d, &app.session, 0..1, PickLayout::Inline);
    }
    // Auto takes what each pick is: a face its plane, a round edge or face its circle, a point
    // itself. The snaps only change that for a face (its centre, or a joint origin).
    let snaps = &crate::dialogs_align::SNAPS[..if components { 2 } else { 3 }];
    if !matching && host.expanded("align_advanced", "Advanced", false) {
        for (label, key) in [("From Snap", "from_snap"), ("To Snap", "to_snap")] {
            extra_choice(host, &mut d.extra, label, key, key, snaps);
        }
    }
    if let Kind::Align { axes, .. } = &mut d.kind {
        *axes = xyz;
    }
    // A part inside a subassembly placed more than once sits where that shared definition says:
    // aligning it moves it in every placement.
    if components && align_moves_shared(&app.session, d.inputs.first().map_or(&[], |i| i.items.as_slice())) {
        render(host, [Field::warning("shared_alignment", tr(ALIGN_SHARED_WARNING))]);
    }
    enter
}

/// Scale's Type was switched (`was_per_axis` is the type before): Uniform is Per axis with the
/// same factor on X, Y and Z, so the factor typed goes with the switch whenever it says the same
/// scale (owner, 2026-12-17: a mode switch keeps what was typed). Per axis -> Uniform takes the
/// factor only when X, Y and Z are equal; three different factors are no uniform one.
fn scale_type_switched(kind: &mut Kind, was_per_axis: bool) {
    let Kind::Scale { factor, per_axis, factor_x, factor_y, factor_z } = kind else { return };
    if *per_axis == was_per_axis {
        return;
    }
    let even = factor_x.trim() == factor_y.trim() && factor_y.trim() == factor_z.trim();
    if !even {
        return;
    }
    if *per_axis {
        for axis in [factor_x, factor_y, factor_z] {
            axis.clone_from(factor);
        }
    } else {
        factor.clone_from(factor_x);
    }
}

/// A construction plane's Reverse normal, or an axis's Reverse direction (#30164), under the
/// method's own rows: it stays ticked whichever method the Type row or the picks choose.
fn reverse_row(d: &mut Dialog, host: &mut impl ToolBody) {
    let Some(command) = d.command().filter(|command| super::reversible(command)) else { return };
    let label = if command.starts_with("construct.axis.") { tr!("ui.construct_reverse_direction") } else { tr!("ui.construct_reverse_normal") };
    render(host, [Field::options("construct_options", vec![Field::toggle("construct_reverse", label, &mut d.reverse)])]);
}

fn additional_rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    if matches!(d.kind, Kind::ScanAlign(_)) {
        crate::dialogs_scan_align::fields(host, app, d);
        return false;
    }
    let mut enter = false;
    if super::shows_other_side(app, d)
        && let Kind::Construct { other_side: Some(other_side), .. } = &mut d.kind
    {
        return render(host, [Field::toggle("other_side", "Other side", other_side)]);
    }
    if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::Patch { .. } | crate::dialogs_surface::Surf::Boundary { .. })) {
        d.mode_drafts.kept_shape = crate::dialogs_surface::KeptShape::of(&d.extra, selection::items(&d.inputs, 0).len());
    }
    let scale_was_per_axis = matches!(d.kind, Kind::Scale { per_axis: true, .. });
    if let Some(fields) = super::tool_definitions::fields(d) {
        let mut enter = render(host, fields);
        scale_type_switched(&mut d.kind, scale_was_per_axis);
        if let Kind::Rib { direction, .. } = &d.kind {
            d.mode_drafts.pick(&mut d.inputs, &mut d.active, "Axis", RIB_AXIS_PICKS, *direction == 2);
        }
        if matches!(d.kind, Kind::Pipe { .. }) {
            enter |= crate::dialogs_new_component::name_row(d, host);
        }
        // The faces a Delete Face pick takes with it where the healer refused it alone, said before OK.
        if matches!(d.kind, Kind::DeleteFaces { .. })
            && let Some(grown) = &app.preview.grown
        {
            let notice = crate::i18n::tr_diagnostic(&grown.notice());
            render(host, [Field::warning("delete_face_grown", &notice)]);
        }
        return enter;
    }
    if crate::dialogs_move::several_destinations(d) {
        // Several To points copy to each (#22900): Create Copy ticks itself.
        d.extra.insert("copy".into(), json!(true));
    }
    // Move/Copy of a component without Create Copy moves its placement (`dialogs_move::placements`).
    let placing = !crate::dialogs_move::placements(d).is_empty();
    let move_constraint = if placing { crate::dialogs_move::constraint(app, d) } else { crate::dialogs_move::MoveConstraint::Free };
    let offers_handles = crate::dialogs_move::offers_handles(d, &move_constraint);
    let mut handles = false;
    let shared = placing && crate::dialogs_move::moves_shared(app, d);
    // A component just pasted is placed, not copied.
    let pasted = crate::dialogs_move::pasted(d);
    // Picked components moved earlier and not captured: Revert Position puts just them back.
    let revertible = if placing { crate::dialogs_move::revertible(app, d) } else { Vec::new() };
    let unresolved_axis = unresolved_coil_axis(d, &app.session);
    match &mut d.kind {
        Kind::Revolve { angle, operation, .. } => {
            let cur = usize::from(to_object_on(&d.inputs));
            let mut ty = cur;
            render(host, [Field::segments("revolve_type", "Type", &mut ty, &["Angle", "To Object"], &[]).reveals(&[TO_OBJECT])]);
            if ty != cur {
                d.mode_drafts.object(&mut d.inputs, &mut d.active, TO_OBJECT, ty == 1);
            }
            if ty == 0 {
                // One Side, Two Sides (a second angle), Symmetric (the angle split).
                let cur = if d.extra.contains_key("angle2") {
                    1
                } else if d.extra.get("direction").is_some() {
                    2
                } else {
                    0
                };
                let mut dir = cur;
                render(host, [Field::segments("revolve_direction", "Direction", &mut dir, &["One Side", "Two Sides", "Symmetric"], &[])]);
                if dir != cur {
                    if let Some(value) = d.extra.remove("angle2") {
                        d.revolve_second_angle = value.as_str().map(str::to_owned);
                    }
                    d.extra.remove("direction");
                    match dir {
                        1 => {
                            d.extra.insert("angle2".into(), json!(d.revolve_second_angle.as_deref().unwrap_or("90 deg")));
                        }
                        2 => {
                            d.extra.insert("direction".into(), json!("symmetric"));
                        }
                        _ => {}
                    }
                }
                enter |=
                    render(host, [Field::step("angle", "Angle", angle, "", "10 deg", &(|text, delta| angle_step(text, delta, 10.0, Some(360.0))))]);
                if dir == 1 {
                    let saved = d.extra.get("angle2").and_then(Value::as_str).unwrap_or("90 deg");
                    let mut second = saved.to_owned();
                    enter |= render(host, [Field::expr("angle2", "Angle 2", &mut second, "90 deg")]);
                    if second != saved {
                        d.extra.insert("angle2".into(), json!(second));
                    }
                }
            }
            crate::op_auto::component_op_row(host, "rv_op", operation, &mut d.op_auto);
            enter |= crate::dialogs_new_component::name_row(d, host);
        }
        Kind::Shell { thickness } => {
            // The direction below says which side the wall grows to; the label stays short enough
            // for the label column.
            enter |= render(host, [Field::positive("thickness", "Thickness", thickness, "")]);
            extra_segments(host, "Direction", &mut d.extra, "direction", &[("Inside", "inside"), ("Outside", "outside"), ("Both", "both")]);
            extra_options(host, "shell_options", &mut d.extra, &[("Tangent Chain", "tangent_chain")]);
        }
        Kind::Mirror => {
            // Feature replay retains the source operation; Join is for body copies.
            if d.inputs.first().is_some_and(|i| i.accept == selection::OCCURRENCES) {
                let current = usize::from(d.extra.get("as").and_then(Value::as_str) == Some("opposite_hand"));
                let mut selected = current;
                render(
                    host,
                    [Field::choice(
                        "mirror_as",
                        tr!("ui.mirror_copy_as"),
                        &mut selected,
                        &[tr!("ui.mirror_same_part"), tr!("ui.mirror_opposite_hand")],
                    )],
                );
                if selected != current {
                    if selected == 1 {
                        d.extra.insert("as".into(), json!("opposite_hand"));
                    } else {
                        d.extra.remove("as");
                    }
                }
                let mut follow = d.extra.get("follow").and_then(Value::as_bool).unwrap_or(true);
                let before = follow;
                render(host, [Field::toggle("mirror_follow", tr!("ui.mirror_keep_mirrored"), &mut follow)]);
                if follow != before {
                    d.extra.insert("follow".into(), json!(follow));
                }
            } else if !d.inputs.first().is_some_and(|i| i.accept == selection::FEATURES) {
                let mut selected = usize::from(d.extra.get("combine").and_then(Value::as_bool).unwrap_or(false));
                let mut picked = false;
                render(host, [Field::segments_picked("mirror_operation", "Operation", &mut selected, &["New Body", "Join"], &mut picked)]);
                if picked {
                    d.extra.insert("combine".into(), json!(selected == 1));
                    crate::preview::mirror_operation_picked(app, d);
                }
                // OK set the operation the row now shows (#34433): say why before the next OK, in
                // view even when the form scrolls in a short window.
                if let Some(note) = crate::preview::mirror_ok_note(app, d) {
                    host.note([Field::hint("mirror_operation_set", note).target("dialog:mirror_operation_set")]);
                }
            }
        }
        Kind::AnglePlane { angle, direction_only, through_axis } => {
            enter |= render(host, [Field::expr("angle", "Angle", angle, "")]);
            let mut reference = if *direction_only { 2 } else { usize::from(*through_axis) };
            render(
                host,
                [Field::choice("plane_axis_relation", "Axis", &mut reference, &["Default", "Through the axis", "Use axis direction only"])
                    .target("dialog:plane_axis_relation")
                    .reveals(&["Pivot"])],
            );
            *through_axis = reference == 1;
            *direction_only = reference == 2;
            const PIVOT: Accept = selection::VERTICES | selection::POINTS | selection::CONSTRUCTION_POINTS;
            d.mode_drafts.pick(&mut d.inputs, &mut d.active, "Pivot", PIVOT, *direction_only);
        }
        // A face tool cuts with that face extended, with the picked faces as they are, or with
        // the whole surface body (#9305). The choice shows once a face is the tool.
        Kind::Split { sheet, trim } => {
            let face_tool = !*trim && d.inputs.get(1).and_then(|inp| inp.items.first()).is_some_and(|sel| matches!(sel, Sel::Face { .. }));
            if face_tool {
                let options = SPLIT_SHEETS.map(solidcraft_ui_text::tr_by_id);
                render(
                    host,
                    [Field::choice("split_sheet", tr!("ui.split_body.cut_with"), sheet, &options).reveals(&[SPLIT_TOOL_FACES, SPLIT_TOOL_BODIES])],
                );
            }
            let more = face_tool && *sheet == 1;
            d.mode_drafts.pick(&mut d.inputs, &mut d.active, SPLIT_TOOL_FACES, FACES, more);
            if let Some(inp) = d.inputs.iter_mut().find(|inp| inp.label == SPLIT_TOOL_FACES) {
                inp.multi = true;
            }
            // The whole surface body cuts with more surface bodies, picked several at once (#13303),
            // as does a surface body picked whole as the tool.
            let body_tool =
                d.inputs.get(1).and_then(|inp| inp.items.first()).is_some_and(|sel| matches!(sel, Sel::Body { .. } | Sel::Feature { .. }));
            let bodies = (face_tool && *sheet == 2) || body_tool;
            d.mode_drafts.pick(&mut d.inputs, &mut d.active, SPLIT_TOOL_BODIES, selection::BODY_OR_FEATURE, bodies);
            if let Some(inp) = d.inputs.iter_mut().find(|inp| inp.label == SPLIT_TOOL_BODIES) {
                inp.multi = true;
            }
        }
        // The angle turns the plane from its reference, so it shows once one is picked.
        // Its rows are drawn with its picks (`align_rows`).
        Kind::Align { .. } => {}
        Kind::BoundaryFill { operation, cells, .. } => {
            render(host, [Field::value("cell_count", "Cells", &cells.len().to_string())]);
            if cells.is_empty() {
                render(host, [Field::hint("cells", "Pick the tool bodies")]);
            } else {
                let labels: Vec<_> = cells
                    .iter()
                    .enumerate()
                    .map(|(i, (_, label, _))| tr!("boundary_fill.cell_label", number = &(i + 1).to_string(), label = label))
                    .collect();
                for (i, ((key, _, on), label)) in cells.iter_mut().zip(&labels).enumerate() {
                    render(host, [Field::toggle(&format!("cell_{key:?}"), label, on).target(&format!("dialog:Cell {}", i + 1))]);
                }
            }
            crate::op_auto::component_op_row(host, "bf_op", operation, &mut d.op_auto);
            extra_options(host, "boundary_options", &mut d.extra, &[("Remove Tools", "remove_tools")]);
            enter |= crate::dialogs_new_component::name_row(d, host);
        }
        Kind::PathPattern { count, spacing, start, start_fraction, fraction } => {
            enter |= quantity_row(host, &app.session.doc, "quantity", "Quantity", count);
            // What the length below is (#32876): the gap from one copy to the next, or the way
            // from the first copy to the last, which the command takes as `distance` and
            // divides by the quantity. A pitch is not an extent, so each type keeps the length
            // typed for it and gets it back on return; the first visit starts at the dialog's
            // own length (owner, 2026-12-17: a mode switch never relabels a value). Even (#42920)
            // has no length: the path gives the step. The pitch waits in `spacing` meanwhile.
            let extent = d.extra.contains_key("distance");
            let was = if even_path_spacing(&d.extra) { 2 } else { usize::from(extent) };
            let mut distance_type = was;
            render(
                host,
                [Field::segments(
                    "pp_distance_type",
                    "ui.pattern_distance_type",
                    &mut distance_type,
                    &["ui.spacing", "ui.pattern_extent", "ui.pattern_even"],
                    &[],
                )],
            );
            if distance_type != was {
                if (distance_type == 1) != extent {
                    d.mode_drafts.path_length_other.get_or_insert_with(|| length_default(&app.session, "20"));
                    if let Some(other) = d.mode_drafts.path_length_other.as_mut() {
                        std::mem::swap(spacing, other);
                    }
                }
                d.extra.remove("distance");
                d.extra.remove(EVEN_SPACING);
                match distance_type {
                    1 => drop(d.extra.insert("distance".into(), json!(spacing))),
                    2 => drop(d.extra.insert(EVEN_SPACING.into(), json!(true))),
                    _ => {}
                }
            }
            // No step, extent or straight measure to type beside Even: the command refuses them.
            if !even_path_spacing(&d.extra) {
                enter |= render(host, [Field::expr("spacing", if d.extra.contains_key("distance") { "Distance" } else { "Spacing" }, spacing, "")]);
                // Along the path, or in a straight line from one copy's start on the path to the next
                // one's: links of a chain on their pins, which stay a pitch apart round a bend.
                extra_choice(
                    host,
                    &mut d.extra,
                    "pattern.spacing_measured",
                    "pp_spacing_measured",
                    "spacing_measured",
                    &[("pattern.spacing_along_path", "along_path"), ("pattern.spacing_straight", "straight")],
                );
            }
            // Where along the path the original sits: a distance, or a fraction of the path's
            // length that keeps its place as the path changes. Empty: the path's start.
            let mut mode = usize::from(*fraction);
            render(
                host,
                [Field::segments("start_mode", "pattern.start_point", &mut mode, &["pattern.start_distance", "pattern.start_fraction"], &[])],
            );
            *fraction = mode == 1;
            let position = if *fraction {
                Field::expr("start_fraction", "  Position", start_fraction, "0")
            } else {
                Field::expr("start_distance", "  Distance", start, "0")
            };
            enter |= render(host, [position]);
            // Identical: copies keep the original's orientation; Path direction: they turn with
            // the path, keeping the original's relation to it.
            extra_choice(
                host,
                &mut d.extra,
                "Orientation",
                "pp_orientation",
                "orientation",
                &[("pattern.orientation_identical", "identical"), ("pattern.orientation_path", "path")],
            );
            extra_options(host, "feature_options", &mut d.extra, &[("Flip direction", "flip")]);
            pattern_skip_group(app, d, host);
        }
        Kind::PartingDraft { angle, angle2, enlarge, split, pos_name, neg_name } => {
            enter |= render(
                host,
                [
                    Field::expr("pd_angle", "Angle", angle, "").with_help(tr!("ui.parting_draft.angle_tip")),
                    Field::expr("pd_angle2", "ui.parting_draft.other_side", angle2, tr!("ui.parting_draft.same_angle"))
                        .with_help(tr!("ui.parting_draft.other_side_tip")),
                ],
            );
            let enlarge_tip = if angle2.trim().is_empty() { tr!("ui.parting_draft.enlarge_tip") } else { tr!("ui.parting_draft.enlarge_angles_tip") };
            let method_tip = format!(
                "{}\n{}: {}\n{}: {}",
                tr!("ui.parting_draft.method_tip"),
                tr!("parting_draft.method_enlarge"),
                enlarge_tip,
                tr!("parting_draft.method_shrink"),
                tr!("ui.parting_draft.shrink_tip")
            );
            let mut method = usize::from(!*enlarge);
            render(
                host,
                [Field::segments("pd_method", "Method", &mut method, &["parting_draft.method_enlarge", "parting_draft.method_shrink"], &[])
                    .with_help(&method_tip)],
            );
            *enlarge = method == 0;
            // A plane on a face of the part leaves one side: nothing to split, and the row says why.
            let flat_back =
                crate::dialogs::parting_draft_flat_back_kept(app, &d.parting_flat_back, &d.inputs, d.extra.get("plane"), d.editing.map(|(id, _)| id));
            let split_tip = if flat_back { tr!("ui.parting_draft.split_flat_back") } else { tr!("ui.parting_draft.split_tip") };
            render(host, [Field::toggle("pd_split", "ui.parting_draft.split", split).enabled(!flat_back).with_help(split_tip)]);
            if *split && !flat_back {
                let pos_tip = tr!("ui.parting_draft.pos_name_tip");
                let neg_tip = tr!("ui.parting_draft.neg_name_tip");
                enter |= render(
                    host,
                    [
                        Field::text("pd_pos_name", "ui.parting_draft.pos_name", pos_name, "<body> (pos)").with_help(pos_tip),
                        Field::text("pd_neg_name", "ui.parting_draft.neg_name", neg_name, "<body> (neg)").with_help(neg_tip),
                    ],
                );
            }
        }
        Kind::ScaleInk { factor, .. } => {
            enter |= render(host, [Field::positive("scale_factor", "Scale factor", factor, "")]);
            if let Err(message) = ink_scale_factor(app, factor) {
                render(host, [Field::warning("scale_warning", message)]);
            }
        }
        Kind::EditInk(edit) => edit.fields(app, host),
        Kind::Thread { designation, length, suggested, of, options, side, .. } => {
            let mut modeled = d.extra.get("modeled").and_then(Value::as_bool).unwrap_or(false);
            let before = modeled;
            let (submitted, reset) = crate::dialogs_thread::rows(host, &app.session.doc, designation, suggested, length, options, &mut modeled, side);
            if let Some(r) = options.custom.as_deref_mut()
                && crate::thread_sizes::rows(host, &app.session.doc, &mut app.preferences.thread_sizes, r, designation)
            {
                *suggested = None;
            }
            if modeled != before {
                d.extra.insert("modeled".into(), json!(modeled));
            }
            enter |= submitted;
            if reset {
                of.clear();
            }
            crate::dialogs_thread::sync_inputs(&mut d.inputs, &mut d.active, options, designation, &app.session.doc, &mut d.mode_drafts);
        }
        Kind::Loft { operation, .. } => {
            crate::op_auto::component_op_row(host, "lf_op", operation, &mut d.op_auto);
            enter |= crate::dialogs_new_component::name_row(d, host);
            if let Kind::Loft { rail_fit, rail_type, tip, continuity, .. } = &mut d.kind {
                // How the loft closes at a sketch point, once one is among the profiles (#12195).
                if d.inputs.first().is_some_and(|inp| inp.items.iter().any(|x| matches!(x, Sel::SketchPoint { .. }))) {
                    render(host, [Field::choice("lf_tip", "ui.loft_tip", tip, &["ui.loft_tip_pointed", "ui.loft_tip_tangent"])]);
                }
                crate::dialogs_sweep::rail_type_row(host, "lf", rail_type);
                // A centerline carries the sections as they are: it has no fit.
                if !crate::dialogs_sweep::is_centerline(*rail_type) {
                    crate::dialogs_sweep::rail_fit_row(host, "lf", rail_fit);
                }
                // How smoothly each end meets its section's extrusion (#20545).
                crate::dialogs_surface::loft_continuity_rows(host, "lf", continuity, None);
            }
            keep_circle_starts_row(host, &mut d.extra);
        }
        Kind::Sweep { operation, opts } => {
            crate::dialogs_sweep::orientation_row(host, opts, "sw");
            crate::op_auto::component_op_row(host, "sw_op", operation, &mut d.op_auto);
            let operation = *operation;
            enter |= crate::dialogs_new_component::name_row(d, host);
            cut_options(host, &mut d.extra, operation);
            if let Kind::Sweep { opts, .. } = &mut d.kind {
                enter |= crate::dialogs_sweep::advanced_rows(host, opts, "sw");
            }
        }
        k @ Kind::Move { .. } => {
            enter |= crate::dialogs_move::rows(host, k, &move_constraint, offers_handles.then_some(&mut handles));
            if handles {
                crate::dialogs_move::ask_handles(d);
            }
            enter |= crate::dialogs_move::pivot_rows(host, &d.kind, &d.inputs, &mut d.extra);
            crate::dialogs_move::direction_rows(host, app, d);
            crate::dialogs_move::kept_axis_note(host, &d.inputs, &d.extra);
            crate::dialogs_move::zero_fields_row(host, app, d, &move_constraint);
            crate::dialogs_move::welded_note(host, app, d);
            if shared {
                render(
                    host,
                    [crate::tool_form::Field::content(
                        "shared",
                        crate::tool_form::Content::Note(solidcraft_ui_text::tr_label(
                            "This child is shared. Position changes apply to every copy of its parent.",
                        )),
                    )],
                );
            }
            if placing {
                // Ticked at first, as the Browser's move captured.
                d.extra.entry("capture").or_insert(json!(true));
                let capture = ("Capture All Positions", "capture");
                let options: &[(&str, &str)] = if pasted { &[capture] } else { &[("Create Copy", "copy"), capture] };
                extra_options(host, "move_options", &mut d.extra, options);
                let mut revert = false;
                if !revertible.is_empty() {
                    render(host, [Field::action("revert_position", solidcraft_ui_text::tr_label("Revert Position"), true, &mut revert)]);
                }
                if revert {
                    let _ = app.run("component.revert_position", json!({ "occurrences": revertible }));
                }
            } else {
                // Keep Axes With Body takes along axes that run through the moved bodies (a
                // Center Pole); it shows on every move (not a copy) so it can be found before a
                // pole is added.
                let copying = d.extra.get("copy").and_then(Value::as_bool).unwrap_or(false);
                let mut choices = vec![("Create Copy", "copy")];
                if !copying {
                    let keep = crate::dialogs_move::keeps_axes(app, d);
                    d.extra.insert("keep_axes".into(), json!(keep));
                    choices.push((tr!(app, "move.keep_axes"), "keep_axes"));
                }
                extra_options(host, "move_options", &mut d.extra, &choices);
            }
            crate::dialogs_move::increment_rows(app, d, host);
        }
        Kind::Primitive { cmd, fields, operation, at, .. } => {
            let from_sketch =
                *cmd == "solid.coil" && d.inputs.first().is_some_and(|i| i.items.iter().any(|item| matches!(item, Sel::Profile { .. })));
            if matches!(*cmd, "solid.cylinder" | "solid.sphere" | "solid.cone") {
                round_size_row(host, fields);
            }
            let coil_by = if *cmd == "solid.coil" { coil_size_by(&d.extra) } else { 0 };
            if *cmd == "solid.coil" {
                enter |= coil_size_row(host, &mut d.extra, &length_default(&app.session, "20"));
            }
            if *cmd == "solid.wedge" {
                let mut top_fields = Vec::new();
                for (k, v) in fields.iter_mut() {
                    if matches!(*k, "top_x_min" | "top_x_max" | "top_z_min" | "top_z_max") {
                        top_fields.push(Field::expr(k, primitive_label(k), v, ""));
                    } else {
                        enter |= render(host, [Field::expr(k, primitive_label(k), v, "")]);
                    }
                }
                if !top_fields.is_empty() {
                    enter |= render(host, [Field::section("wedge_top_face", "ui.wedge_top_face", true, top_fields)]);
                }
            } else {
                for (k, v) in fields.iter_mut() {
                    if from_sketch && (*k == "diameter" || *k == "section_size") {
                        continue;
                    }
                    // Sized by height: the Height row takes the slot of the field it replaces.
                    if (coil_by == 1 && *k == "revolutions") || (coil_by == 2 && *k == "pitch") {
                        enter |= coil_height_row(
                            host,
                            &mut d.extra,
                            from_sketch,
                            &mut d.mode_drafts.coil_height_other,
                            &length_default(&app.session, "20"),
                        );
                        continue;
                    }
                    // Revolutions steps by whole turns like the other counts (#7481).
                    enter |= if *k == "revolutions" {
                        count_row_to(host, &app.session.doc, k, primitive_label(k), v, MAX_COIL_REVOLUTIONS)
                    } else {
                        render(host, [Field::expr(k, primitive_label(k), v, "")])
                    };
                }
            }
            if *cmd == "solid.coil" {
                let picked_axis = d.inputs.get(1).is_some_and(|input| !input.items.is_empty());
                let placed_axis = d.inputs.first().and_then(|input| input.items.first()).and_then(|sel| match sel {
                    Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(&app.session, name, *feature).map(|plane| plane.normal()),
                    _ => None,
                });
                let cuts = OPS.get(*operation) == Some(&"cut");
                enter |=
                    coil_rows(host, &mut d.extra, placed_axis.or(at.and_then(|(_, normal)| normal)), picked_axis, unresolved_axis, from_sketch, cuts);
            }
            if at.is_none() {
                enter |= crate::primitive_placement::rows(host, &app.session, cmd, &mut d.extra, &mut d.other_primitive_position);
            }
            if let Some((p, _)) = *at {
                let coords = format!("{:.2}, {:.2}, {:.2}", p.x, p.y, p.z);
                // A cylinder's or cone's place is cleared through its Face pick.
                if crate::hole_refs::stands(cmd) {
                    render(host, [Field::value("position", "Position", &coords)]);
                } else {
                    let mut clear = false;
                    render(
                        host,
                        [Field::accessory(
                            "position",
                            crate::tool_form::Accessory::Removable {
                                label: "Position",
                                summary: &coords,
                                tip: solidcraft_ui_text::tr_label("Place at the origin instead"),
                                remove: &mut clear,
                            },
                        )],
                    );
                    if clear {
                        *at = None;
                    }
                }
            }
            if crate::dialogs_new_component::primitive_offers(cmd) {
                crate::op_auto::component_op_row(host, "pr_op", operation, &mut d.op_auto);
                enter |= crate::dialogs_new_component::name_row(d, host);
            } else {
                crate::op_auto::op_row(host, "pr_op", operation, &mut d.op_auto);
            }
        }
        Kind::Combine { operation, keep_tools, offset, round_edges, picked_faces, radius, placement } => {
            let mut op = operation.saturating_sub(1);
            render(host, [Field::choice("cb_op", "Operation", &mut op, &OP_LABELS[1..])]);
            *operation = op + 1;
            // A cut's clearance: the tools grow by the offset before they cut (#3774).
            if *operation == 2 {
                enter |= render(host, [Field::expr("ui_combine_offset", "ui.combine_offset", offset, "")]);
                let mut which = usize::from(*picked_faces);
                render(
                    host,
                    [Field::choice(
                        "cb_offset_which",
                        "ui.combine_offset_which",
                        &mut which,
                        &["ui.combine_offset_all_faces", "ui.combine_offset_picked_faces"],
                    )
                    .reveals(&[crate::dialogs::COMBINE_OFFSET_FACES])],
                );
                *picked_faces = which == 1;
                render(host, [Field::toggle("round_edges", "ui.combine_offset_round_edges", round_edges)]);
                if *round_edges {
                    // Empty: the rounds take the offset's size, as the hint says.
                    enter |= render(
                        host,
                        [Field::positive("ui_combine_offset_radius", "ui.combine_offset_radius", radius, tr!("ui.combine_offset_radius_hint"))],
                    );
                }
            }
            crate::dialogs::set_combine_offset_faces(&mut d.inputs, &mut d.active, *operation == 2 && *picked_faces);
            // The one tool placed against the target by assembly constraints (#23542).
            let tools = d.inputs.get(1).map_or(0, |i| i.items.body_names().len());
            enter |= crate::dialogs_combine::rows(app, host, placement, &mut d.inputs, &mut d.active, tools, &mut d.mode_drafts);
            let before = d.extra.get("new_component").and_then(Value::as_bool).unwrap_or(false);
            let mut new_component = before;
            render(
                host,
                [Field::section(
                    "combine_options",
                    "Options",
                    true,
                    vec![Field::toggle("new_component", "New Component", &mut new_component), Field::toggle("keep_tools", "Keep Tools", keep_tools)],
                )],
            );
            if before != new_component {
                d.extra.insert("new_component".into(), json!(new_component));
            }
        }
        Kind::Surface(crate::dialogs_surface::Surf::Midsurface(o)) => enter |= crate::dialogs_midsurface::rows(app, host, o, &d.inputs),
        Kind::FingerJoint { count, clearance, inverted, edge_offset } => {
            enter |= finger_joint_count_row(host, app, count);
            enter |= render(host, [Field::expr("ui_finger_joint_clearance", "ui.finger_joint_clearance", clearance, "")]);
            enter |= render(host, [Field::expr("ui_finger_joint_edge_offset", "ui.finger_joint_edge_offset", edge_offset, "")]);
            render(host, [Field::toggle("inverted", "ui.finger_joint_inverted", inverted)]);
        }
        Kind::Surface(k) => {
            enter |= crate::dialogs_surface::rows(host, k, &mut d.inputs, &mut d.active, &mut d.mode_drafts);
            // Extend's Distance drops a kept plane or face (one the dialog couldn't pick), so
            // going back to To Object needs a new pick, and a stored Each Other; the null clears
            // it from the feature.
            if matches!(k, crate::dialogs_surface::Surf::Extend { to_object: false, each_other: false, .. })
                && d.extra.get("up_to").is_some_and(crate::dialogs_surface::extend_dropped_by_distance)
            {
                d.extra.insert("up_to".into(), Value::Null);
            }
            if matches!(d.kind, Kind::Surface(crate::dialogs_surface::Surf::Thicken { .. })) {
                enter |= crate::dialogs_new_component::name_row(d, host);
            }
            if d.legacy_closed_sheet {
                keep_as_surface_row(host, &mut d.extra);
            }
        }
        Kind::Sheet(k) => enter |= crate::dialogs_sheet::rows(app, host, k, &mut d.inputs, &d.extra),
        Kind::Plastic(k) => enter |= crate::dialogs_plastic::rows(app, host, k, &d.inputs),
        Kind::Frame(_) => enter |= crate::dialogs_frame::rows(app, host, d),
        Kind::EndCap(k) => enter |= crate::dialogs_end_cap::rows(app, host, k, &d.inputs),
        Kind::EndPlate(k) => enter |= crate::dialogs_end_plate::rows(app, host, k, &mut d.inputs, &mut d.extra, &mut d.drag_undo),
        Kind::Dogbone(k) => enter |= crate::dialogs_dogbone::rows(app, host, k, &mut d.extra),
        Kind::Pulley(k) => enter |= crate::dialogs_pulley::rows(app, host, k),
        Kind::Tspline(k) => enter |= crate::dialogs_tspline::rows(app, host, k, &mut d.inputs),
        Kind::Generator(k) => enter |= crate::dialogs_generator::rows(app, host, k),
        Kind::Note(k) => enter |= crate::model_notes::rows(app, host, k, &d.inputs),
        Kind::ModelGdt(k) => enter |= crate::model_gdt::rows(app, host, k, &d.inputs),
        Kind::TabSlot(k) => enter |= crate::dialogs_tab_slot::rows(app, host, k, &mut d.inputs),
        Kind::CellGrid(k) => enter |= crate::dialogs_cell_grid::rows(app, host, k, &d.inputs),
        Kind::LivingHinge(k) => enter |= crate::dialogs_living_hinge::rows(app, host, k, &mut d.inputs),
        Kind::RotateMember(k) => enter |= crate::dialogs_rotate_member::rows(app, host, k, &mut d.inputs),
        Kind::FrameTrim(k) => enter |= crate::dialogs_frame::trim_rows(host, k),
        Kind::Gusset(k) => enter |= crate::dialogs_gusset::rows(app, host, k),
        Kind::FramePlate(k) => enter |= crate::dialogs_frame_plate::rows(app, host, k),
        Kind::Assembly(k) => enter |= crate::dialogs_assembly::rows(app, host, k, &mut d.inputs, &mut d.active),
        Kind::Measure { result, show, dual_units, spacing, enclosed, labels, .. } => {
            let mut quick = app.preferences.quick_measure;
            render(
                host,
                [Field::toggle("quick_measure", tr!("measure.quick_on_selection"), &mut quick)
                    .with_help(tr!("help.view.quick_measure"))
                    .target("measure:quick_measure")],
            );
            if quick != app.preferences.quick_measure {
                let _ = app.run("view.quick_measure", json!({"on":quick}));
            }
            let drawn = labels.hovered_axis;
            measure_rows(app, host, result.as_ref(), show, dual_units, (spacing, enclosed), &mut labels.hovered_axis);
            // The view was painted before these rows: paint it again for the new hover.
            if labels.hovered_axis != drawn {
                host.request_repaint();
            }
        }
        Kind::Section { .. } => {
            enter |= section::rows(app, d, host);
            let Kind::Section { flip, hatch, add, edit, slice, thickness, .. } = &mut d.kind else { return enter };
            // A slice has its own thickness (0: the cut).
            let mut keep = if *slice { 2 } else { usize::from(*flip) };
            let mut planes = d.extra.get("planes_hidden").and_then(Value::as_bool) != Some(true);
            let mut fields = vec![Field::choice("section_keep", "Keep", &mut keep, &SECTION_KEEP)];
            if *slice {
                fields.push(Field::expr("section_thickness", "Thickness", thickness, ""));
            }
            fields.push(Field::section(
                "feature_options",
                "Options",
                true,
                vec![Field::toggle("hatch", "section.hatch_lines", hatch), Field::toggle("show_planes", "ui.showPlanes", &mut planes)],
            ));
            enter |= render(host, fields);
            (*flip, *slice) = (keep == 1, keep == 2);
            if planes {
                d.extra.remove("planes_hidden");
            } else {
                d.extra.insert("planes_hidden".into(), json!(true));
            }
            if edit.is_some() {
                render(host, [crate::tool_form::Field::hint("section_edit", tr!("section.edit_hint"))]);
            } else if *add && !app.session.section.is_empty() {
                render(host, [crate::tool_form::Field::hint("section_add", tr!("section.add_hint"))]);
            }
            saved_section_rows(app, d, host);
            enter |= section::pivot_rows(app, d, host);
        }
        Kind::Rename { name, .. } | Kind::RenameGroup { name, .. } => {
            enter |=
                render(host, [Field::accessory("name", crate::tool_form::Accessory::InitialFocus { label: "Name", text: name, expression: false })]);
        }
        _ => {}
    }
    // Loft and Surface Loft: the first and the last section's angle and strength (#16528).
    if crate::loft_handles::applies(d) {
        enter |= crate::loft_handles::rows(app, host, d);
    }
    enter
}

/// Keep circle start points, on a loft: ticked, the loft saves `keep_circle_starts: true` and each
/// section circle keeps the start it was drawn from (circles drawn at different angles twist the
/// walls); unticked, the default, each circle starts in line with the one before.
fn keep_circle_starts_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) {
    let mut keep = extra.get("keep_circle_starts").and_then(Value::as_bool).unwrap_or(false);
    let before = keep;
    render(host, [Field::toggle("lf_keep_circle_starts", "ui.loft_keep_circle_starts", &mut keep).with_help(tr!("ui.loft_keep_circle_starts_tip"))]);
    if keep != before {
        // Unticked is said as such: an edit that does not name the choice keeps the saved one.
        extra.insert("keep_circle_starts".into(), json!(keep));
    }
}

/// Keep as Surface (#21969), on a surface feature saved while a result that closed became a
/// solid: ticked, the feature saves `stays_surface: true` and its closed result is a surface body.
/// Unticked, the feature keeps the solid it made.
fn keep_as_surface_row(host: &mut impl ToolBody, extra: &mut serde_json::Map<String, Value>) {
    let mut keep = extra.get("stays_surface").and_then(Value::as_bool).unwrap_or(false);
    let before = keep;
    render(host, [Field::toggle("keep_as_surface", "ui.keep_as_surface", &mut keep)]);
    if keep != before {
        if keep {
            extra.insert("stays_surface".into(), json!(true));
        } else {
            extra.remove("stays_surface");
        }
    }
}

/// What the saved-sections list keeps between frames: the name being typed, the saved section
/// being renamed, and what the last action said when it failed.
#[derive(Clone, Debug, Default)]
pub(super) struct SavedSectionDraft {
    name: String,
    renaming: Option<String>,
    error: String,
}

/// The design's saved Section Analyses (#20649): pick one to show it, save the section on show
/// under a name, rename or delete one. Each action is a command.
fn saved_section_rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let list = app.run("inspect.section.list", json!({})).unwrap_or(Value::Null);
    let shown = list.get("shown").and_then(Value::as_str).map(str::to_string);
    let names: Vec<String> = list
        .get("sections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let live = !app.session.section.is_empty() || !app.session.section_hidden.is_empty();
    if names.is_empty() && !live {
        return;
    }
    let mut draft = std::mem::take(&mut d.saved_section_draft);
    render(host, [Field::content("section_saved", crate::tool_form::Content::Caption(tr!("section.saved_title")))]);
    let mut act = None;
    for name in &names {
        let (mut show, mut rename, mut remove) = (false, false, false);
        render(
            host,
            [
                Field::control(
                    name,
                    crate::tool_form::Control::OptionRow {
                        key: name,
                        label: name,
                        checked: shown.as_deref() == Some(name.as_str()),
                        clicked: &mut show,
                    },
                ),
                Field::control(
                    &format!("actions_{name}"),
                    crate::tool_form::Control::Actions {
                        buttons: vec![
                            (&format!("section:rename:{name}"), tr!("section.saved_rename"), true, &mut rename),
                            (&format!("section:delete:{name}"), tr!("section.saved_delete"), true, &mut remove),
                        ],
                    },
                ),
            ],
        );
        if show {
            act = Some(("inspect.section.show", json!({"section": name})));
        }
        if rename {
            draft.renaming = Some(name.clone());
            draft.name = name.clone();
        }
        if remove {
            act = Some(("inspect.section.delete", json!({"section": name})));
        }
    }
    let renaming = draft.renaming.clone();
    let label = tr(if renaming.is_some() { "section.saved_rename" } else { "section.saved_save" });
    let enter = render(host, [Field::text("section_name", tr!("section.saved_name"), &mut draft.name, "")]);
    let ok = !draft.name.trim().is_empty() && (renaming.is_some() || live);
    let mut save = false;
    render(host, [Field::action("save_section", label, ok, &mut save)]);
    if ok && (save || enter) {
        act = Some(match renaming {
            Some(old) => ("inspect.section.rename", json!({"section":old,"name":draft.name})),
            None => ("inspect.section.save", json!({"name":draft.name})),
        });
    }
    if let Some((cmd, params)) = act {
        let deleted = (cmd == "inspect.section.delete").then(|| params.get("section").and_then(Value::as_str).map(str::to_string)).flatten();
        match app.run(cmd, params) {
            Ok(_) => {
                draft.error.clear();
                if cmd == "inspect.section.show" {
                    // The dialog's preview and OK now stand for the section just shown.
                    crate::dialogs::load_shown_section(app, d);
                } else {
                    draft.name.clear();
                    draft.renaming = None;
                }
                // The deleted section's planes left the section with it (#32599). A dialog that
                // was editing one of them, or the section itself, goes on as a new plane: Done
                // would otherwise replace a plane that is gone, and save the deleted name back.
                if let Some(name) = deleted {
                    if d.extra.get("saved").and_then(Value::as_str) == Some(name.as_str()) {
                        d.extra.remove("saved");
                    }
                    let here = |id: u64| app.session.section.iter().chain(&app.session.section_hidden).any(|c| c.id == id);
                    if let crate::dialogs::Kind::Section { edit, .. } = &mut d.kind
                        && edit.is_some_and(|id| !here(id))
                    {
                        *edit = None;
                    }
                }
            }
            Err(e) => draft.error = e,
        }
    }
    if !draft.error.is_empty() {
        render(host, [Field::content("section_saved_error", crate::tool_form::Content::Error(&draft.error))]);
    }
    d.saved_section_draft = draft;
}

/// The spacing of three or more round items in the Measure panel (#10170): what their centres
/// lie on, each neighbouring pair's gap in order (the items numbered as the panel lists them),
/// the span or the pitch circle, and whether the gaps are even.
fn measure_spacing_rows(app: &SolveApp, host: &mut impl ToolBody, sp: &Value, dual: bool) {
    let format = solidcraft_ui_text::format;
    let mm = |x: f64| crate::prefs::show_measure(app, x, 1, dual);
    let mut rows = Vec::new();
    let mut line = |id: &str, text: String| rows.push(crate::tool_form::Report::line(&format!("measure_spacing_{id}"), text));
    let order: Vec<usize> = sp["order"].as_array().into_iter().flatten().filter_map(|v| v.as_u64()).map(|i| i as usize).collect();
    let circle = sp["pattern"].as_str() == Some("circle");
    let pattern = match sp["pattern"].as_str() {
        Some("line") => "measure.spacing_row",
        Some("circle") => "measure.spacing_circle",
        _ => "measure.spacing_none",
    };
    line("pattern", format(pattern, &[("count", &order.len().to_string())]));
    let odd = |g: usize| sp["odd_gaps"].as_array().is_some_and(|o| o.iter().any(|v| v.as_u64() == Some(g as u64)));
    for (g, gap) in sp["gaps"].as_array().into_iter().flatten().filter_map(Value::as_f64).enumerate() {
        // The panel numbers the items from 1, in the order they were picked.
        let number = |k: usize| order.get(k % order.len().max(1)).map(|i| (i + 1).to_string()).unwrap_or_default();
        let id = if odd(g) { "measure.spacing_gap_odd" } else { "measure.spacing_gap" };
        let mut text = format!("{}  {}", format(id, &[("from", &number(g)), ("to", &number(g + 1))]), mm(gap));
        if let Some(a) = sp["angle_deg"].get(g).and_then(Value::as_f64) {
            text.push_str(&format!("  {a:.3}°"));
        }
        line(&format!("gap_{g}"), text);
    }
    if let (true, Some(d)) = (circle, sp["pcd"].as_f64()) {
        line("pcd", format!("{}  {}", tr!("measure.spacing_pcd"), mm(d)));
    } else if let Some(span) = sp["span"].as_f64() {
        line("span", format!("{}  {}", tr!("measure.spacing_span"), mm(span)));
    }
    let pitch = sp["pitch"].as_f64();
    match (sp["even"].as_bool() == Some(true), pitch) {
        (true, Some(p)) => line("even", format!("{}  {}", tr!("measure.spacing_even"), mm(p))),
        (_, Some(p)) => line("even", format!("{}  {}", tr!("measure.spacing_uneven_most"), mm(p))),
        _ => line("even", tr!("measure.spacing_uneven").to_string()),
    };
    if let Some(a) = sp["angle_pitch_deg"].as_f64() {
        line("angle", format!("{}  {a:.3}°", tr!("measure.spacing_angle")));
    }
    render(host, [Field::content("spacing_results", crate::tool_form::Content::Report(&rows))]);
}

/// A flat face's second moments of area, folded away at first: the three moments with their copy
/// buttons, then the centroid and the two axes they are about.
fn area_moment_rows(app: &SolveApp, host: &mut impl ToolBody, moments: &Value, dual: bool) {
    if !moments.is_object() || !host.expanded("measure_area_moments", tr!("measure.area_moments"), false) {
        return;
    }
    let rows = [("Ixx", "ixx_mm4"), ("Iyy", "iyy_mm4"), ("Ixy", "ixy_mm4")]
        .into_iter()
        .filter_map(|(name, key)| {
            let value = moments[key].as_f64()?;
            Some(solidcraft_ui_intent::form::Readout {
                key: key.to_owned(),
                name: name.to_owned(),
                value: crate::prefs::show_mm(app, value, 4),
                secondary: dual.then(|| crate::prefs::show_measure_secondary(app, value, 4)),
                copy_text: crate::prefs::show_measure(app, value, 4, dual),
                selected: None,
                copy: true,
                flagged: false,
            })
        })
        .collect();
    let (mut chosen, mut hovered) = (None, None);
    render(
        host,
        [Field::accessory(
            "measure_area_moment_values",
            crate::tool_form::Accessory::Readouts {
                namespace: "measure_moment",
                secondary_label: dual.then(|| match crate::prefs::dual_measure_unit(app) {
                    "mm" => tr!("unit.mm.short"),
                    _ => tr!("unit.inch.short"),
                }),
                wrapped: false,
                rows,
                chosen: &mut chosen,
                hovered: &mut hovered,
            },
        )],
    );
    let triple = |key: &str, show: &dyn Fn(f64) -> String| {
        moments[key].as_array().into_iter().flatten().filter_map(Value::as_f64).map(show).collect::<Vec<_>>().join(", ")
    };
    // A direction's part that is only rounding reads as 0, never as -0.
    let direction = |v: f64| format!("{:.4}", if v.abs() < 5e-5 { 0.0 } else { v });
    let lines = [
        ("centroid", tr!("measure.area_centroid"), triple("centroid", &|v| crate::prefs::show_mm(app, v, 1))),
        ("x_axis", tr!("measure.area_x_axis"), triple("x_axis", &direction)),
        ("y_axis", tr!("measure.area_y_axis"), triple("y_axis", &direction)),
    ]
    .map(|(key, name, value)| crate::tool_form::Report::line(&format!("measure_area_{key}"), format!("{name}  {value}")));
    render(host, [Field::content("measure_area_axes", crate::tool_form::Content::Report(&lines))]);
}

/// The measurement in the dialog: each item's size, then the distance (a pair of round items
/// offers centre to centre, closest and farthest), its ΔX/Y/Z and the angle between two items;
/// for three or more round items, their spacing ([`measure_spacing_rows`]); for the edges of a
/// closed flat loop, the area inside and the perimeter.
fn measure_rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    r: Option<&Value>,
    show: &mut Option<Shown>,
    dual: &mut bool,
    (spacing, enclosed): (&mut bool, &mut bool),
    hovered_axis: &mut Option<usize>,
) {
    *hovered_axis = None;
    let before = (*spacing, *enclosed);
    render(
        host,
        [
            Field::toggle("dual_units", tr!("measure.dual_units"), dual).target("measure:dual_units"),
            Field::toggle("spacing", tr!("measure.spacing_option"), spacing).target("measure:spacing"),
            Field::toggle("enclosed", tr!("measure.enclosed_option"), enclosed).target("measure:enclosed"),
        ],
    );
    // The one just turned on turns the other off.
    if *spacing && *enclosed {
        *spacing = !before.0;
        *enclosed = !before.1;
    }
    let Some(r) = r else {
        let hint = match (*spacing, *enclosed) {
            (true, _) => tr!("measure.spacing_hint"),
            (_, true) => tr!("measure.enclosed_hint"),
            _ => tr!("pick one or two vertices, edges or faces"),
        };
        render(host, [crate::tool_form::Field::hint("measure", hint)]);
        return;
    };
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        render(host, [Field::content("measure_error", crate::tool_form::Content::Error(e))]);
        return;
    }
    if let Some(sp) = r.get("spacing").filter(|sp| sp.is_object() && !*enclosed) {
        // Each item's diameter only: a row's own figures follow.
        for (i, it) in r["items"].as_array().into_iter().flatten().enumerate() {
            let label = tr!("measure.item", number = &(i + 1).to_string());
            let size = crate::quick_measure::item_lines_with_units(app, it, *dual).into_iter().next().unwrap_or_default();
            let rows = [crate::tool_form::Report::line(&format!("measure_item_{i}_0"), format!("{label}  {size}"))];
            render(host, [Field::content(&format!("measured_item_{i}"), crate::tool_form::Content::Report(&rows))]);
        }
        measure_spacing_rows(app, host, sp, *dual);
        return;
    }
    let primary_mm = |value: &Value| value.as_f64().map(|value| crate::prefs::show_mm(app, value, 1)).unwrap_or_default();
    let secondary_mm = |value: &Value| (*dual).then(|| value.as_f64().map(|value| crate::prefs::show_measure_secondary(app, value, 1))).flatten();
    let copy_mm = |value: &Value| value.as_f64().map(|value| crate::prefs::show_measure(app, value, 1, *dual)).unwrap_or_default();
    let mut rows = Vec::new();
    let mut measurements = Vec::new();
    for (i, item) in r["items"].as_array().into_iter().flatten().enumerate() {
        for (k, line) in crate::quick_measure::item_lines_with_units(app, item, *dual).into_iter().enumerate() {
            // Item descriptions include coordinate triples: keep the complete line wrapping
            // above the comparable results, without widening their value/action columns.
            let text = if k == 0 {
                let item = tr!("measure.item", number = &(i + 1).to_string());
                format!("{item}  {line}")
            } else {
                line
            };
            measurements.push(crate::tool_form::Report::line(&format!("measure_item_{i}_{k}"), text));
        }
    }
    // The area inside a loop is what was asked for: it comes before the length of every edge.
    let items_last = r["enclosed"].is_object();
    if !items_last {
        render(host, [Field::content("measured_items", crate::tool_form::Content::Report(&measurements))]);
    }
    area_moment_rows(app, host, &r["area_moments"], *dual);
    let distance = shown_distance(r, *show);
    let current = distance.as_ref().map(|(now, ..)| *now);
    if let Some((_, distance, a, b)) = distance {
        if r.get("center_distance").is_some() {
            for (which, label, key) in [
                (Shown::Centre, crate::quick_measure::centre_distance_label(r), "center_distance"),
                (Shown::Min, tr("Min"), "distance_mm"),
                (Shown::Max, tr("Max"), "max"),
            ] {
                if let Some(value) = r.get(key).filter(|value| value.is_number()) {
                    rows.push((key.to_owned(), label.to_owned(), primary_mm(value), secondary_mm(value), copy_mm(value), Some(which), false));
                }
            }
        } else {
            rows.push((
                "distance".to_owned(),
                solidcraft_ui_text::tr_label("Distance").to_owned(),
                crate::prefs::show_mm(app, distance, 1),
                (*dual).then(|| crate::prefs::show_measure_secondary(app, distance, 1)),
                crate::prefs::show_measure(app, distance, 1, *dual),
                None,
                true,
            ));
        }
        for (label, value) in AXIS_OFFSETS.into_iter().zip(axis_offsets(a, b)) {
            rows.push((
                label.to_owned(),
                label.to_owned(),
                crate::prefs::show_mm(app, value, 1),
                (*dual).then(|| crate::prefs::show_measure_secondary(app, value, 1)),
                crate::prefs::show_measure(app, value, 1, *dual),
                None,
                true,
            ));
        }
    }
    if let Some(angle) = r["angle_deg"].as_f64().filter(|_| r["items"].as_array().is_some_and(|items| items.len() == 2)) {
        let formatted = format!("{angle:.3}°");
        rows.push(("angle".to_owned(), solidcraft_ui_text::tr_label("Angle").to_owned(), formatted.clone(), None, formatted, None, true));
    }
    for (key, name, power) in [("area_mm2", tr!("measure.enclosed_area"), 2), ("perimeter_mm", tr!("measure.perimeter"), 1)] {
        if let Some(value) = r["enclosed"][key].as_f64() {
            rows.push((
                format!("enclosed_{key}"),
                name.to_owned(),
                crate::prefs::show_mm(app, value, power),
                (*dual).then(|| crate::prefs::show_measure_secondary(app, value, power)),
                crate::prefs::show_measure(app, value, power, *dual),
                None,
                true,
            ));
        }
    }
    if rows.is_empty() {
        return;
    }
    let secondary_label = (*dual && rows.iter().any(|row| row.3.is_some())).then(|| match crate::prefs::dual_measure_unit(app) {
        "mm" => tr!("unit.mm.short"),
        _ => tr!("unit.inch.short"),
    });
    let readouts = rows
        .iter()
        .map(|(key, name, value, secondary, copy_text, choice, copy)| solidcraft_ui_intent::form::Readout {
            key: key.clone(),
            name: name.clone(),
            value: value.clone(),
            secondary: secondary.clone(),
            copy_text: copy_text.clone(),
            selected: choice.map(|candidate| Some(candidate) == current),
            copy: *copy,
            flagged: false,
        })
        .collect();
    let (mut chosen, mut hovered) = (None, None);
    render(
        host,
        [Field::accessory(
            "measure_results",
            crate::tool_form::Accessory::Readouts {
                namespace: "measure",
                secondary_label,
                wrapped: false,
                rows: readouts,
                chosen: &mut chosen,
                hovered: &mut hovered,
            },
        )],
    );
    if distance.is_some()
        && let Some(note) = crate::quick_measure::approximate_note(r)
    {
        render(host, [Field::hint("closest_approximate", &note).target("measure:closest_approximate")]);
    }
    if let Some((_, _, _, _, _, Some(selection), _)) = chosen.and_then(|i| rows.get(i)) {
        *show = Some(*selection);
    }
    if items_last {
        render(host, [Field::content("measured_items", crate::tool_form::Content::Report(&measurements))]);
    }
    *hovered_axis = hovered.and_then(|i| rows.get(i)).and_then(|row| offset_axis(&row.0));
}

/// The rows of a pair's X, Y and Z offsets, in the Measure tool and in quick measurement.
pub(crate) const AXIS_OFFSETS: [&str; 3] = ["ΔX", "ΔY", "ΔZ"];

/// How far apart a measured distance's two ends `a` and `b` are along X, Y and Z, each without
/// its sign: the Measure tool's ΔX, ΔY and ΔZ (quick measurement lists the same).
pub(crate) fn axis_offsets(a: Vec3, b: Vec3) -> [f64; 3] {
    let delta = b - a;
    [delta.x.abs(), delta.y.abs(), delta.z.abs()]
}

/// The axis (0, 1, 2) whose offset a Measure row with this key shows.
fn offset_axis(key: &str) -> Option<usize> {
    AXIS_OFFSETS.iter().position(|axis| *axis == key)
}

/// The origin planes the view sees edge-on, as lines with nothing to click (#17606): in a top
/// view XZ and YZ, in a front view XY and YZ. Create Sketch then says where else to pick them.
pub(crate) fn edge_on_origin_planes(cam: &solidcraft_viewport::Camera) -> Vec<&'static str> {
    let back = cam.back();
    [("XY", back.z), ("XZ", back.y), ("YZ", back.x)].into_iter().filter(|(_, along_normal)| along_normal.abs() < 1e-2).map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{self, Harness};
    use solidcraft_math::det::DetMath;

    #[test]
    fn switching_pattern_method_restores_its_angles_and_options() {
        let session = solidcraft_engine::Session::default();
        let mut d = Dialog::new(
            Kind::PatternCirc { count: "11".into(), angle: "75 deg".into() },
            vec![SelInput::new("Objects", BODIES, true), SelInput::axis("Axis")],
        );
        d.extra.insert("alignment".into(), json!("center"));
        switch_pattern_type(&mut d, &session, 1, 0);
        assert!(d.extra.get("alignment").is_none());
        // The Quantity typed goes with the type switch (owner, 2026-12-17); the rest is the type's own.
        assert!(matches!(&d.kind, Kind::PatternRect { count, .. } if count == "11"));
        if let Kind::PatternRect { count, spacing, .. } = &mut d.kind {
            *count = "17".into();
            *spacing = "33 mm".into();
        }
        switch_pattern_type(&mut d, &session, 0, 1);
        assert!(matches!(&d.kind,Kind::PatternCirc{count,angle} if count=="17"&&angle=="75 deg"));
        assert_eq!(d.extra.get("alignment"), Some(&json!("center")));
        switch_pattern_type(&mut d, &session, 1, 2);
        assert!(matches!(&d.kind, Kind::PathPattern { count, .. } if count == "17"), "{:?}", d.kind);
        if let Kind::PathPattern { spacing, .. } = &mut d.kind {
            *spacing = "33 mm".into();
        }
        switch_pattern_type(&mut d, &session, 2, 0);
        assert!(matches!(&d.kind,Kind::PatternRect{count,spacing,..} if count=="17"&&spacing=="33 mm"), "{:?}", d.kind);
    }

    #[test]
    fn dual_measure_keeps_table_with_unelided_columns_at_high_precision() {
        let mut h = Harness::new();
        let _language = solidcraft_ui_text::scope("en");
        h.app.preferences.length_decimals = 8;
        for width in [200.0, 264.0, 344.0, 420.0] {
            for round_pair in [false, true] {
                let mut r = json!({"items":[],"distance_mm":13.0,"from":[0,0,0],"to":[3,4,12]});
                if round_pair {
                    r["center_distance"] = json!(13.0);
                    r["center_from"] = json!([0, 0, 0]);
                    r["center_to"] = json!([3, 4, 12]);
                    r["max"] = json!(25.4);
                    r["max_from"] = json!([0, 0, 0]);
                    r["max_to"] = json!([25.4, 0, 0]);
                }
                let ctx = egui::Context::default();
                crate::fonts::setup_bundled_fonts(&ctx);
                for frame in 0..3 {
                    solidcraft_ui_registry::clear_handles();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0))),
                            time: Some(frame as f64 / 60.0),
                            ..Default::default()
                        },
                        |ui| {
                            crate::ui_kit::scope(ui, |ui| {
                                measure_rows(&h.app, ui, Some(&r), &mut None, &mut true, (&mut false, &mut false), &mut None)
                            })
                        },
                    );
                    // Nothing is painted: drop the frame's texture changes.
                    output.textures_delta.clear();
                    if frame != 2 {
                        continue;
                    }
                    if width >= 344.0 {
                        let value_col = scenario::rect_of("dialog:column:measure_results:Value").expect("Value column");
                        let dual_col = scenario::rect_of("dialog:column:measure_results:in").expect("secondary unit column");
                        assert!(dual_col.left() >= value_col.right(), "{width}: {dual_col:?} should sit right of {value_col:?}");
                    }
                    for text in [
                        "13.00000000 mm",
                        "0.51181102 in",
                        "3.00000000 mm",
                        "0.11811024 in",
                        "4.00000000 mm",
                        "0.15748031 in",
                        "12.00000000 mm",
                        "0.47244094 in",
                    ] {
                        let values: Vec<_> = output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Text(t) if t.galley.text().contains(text) => Some((shape.clip_rect, t)),
                                _ => None,
                            })
                            .collect();
                        assert!(!values.is_empty(), "{width}: {text}");
                        for (clip, t) in values {
                            assert!(!t.galley.elided, "{width}: {text}");
                            assert!(clip.expand(1.0).contains_rect(t.visual_bounding_rect()), "{width}: {text}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn measure_table_keeps_distance_selection_and_copy() {
        let mut h = Harness::new();
        let _language = solidcraft_ui_text::scope("en");
        let undo = h.app.session.undo.len();
        for dual in [false, true] {
            let mut shown = None;
            let result = json!({"items":[{"type":"point","position":[1234,5678,9012]}],
            "distance_mm":4,"from":[0,0,0],"to":[4,0,0],
            "center_distance":10,"center_from":[0,0,0],"center_to":[10,0,0],
            "max":16,"max_from":[0,0,0],"max_to":[16,0,0]});
            let ctx = h.ctx.clone();
            let draw = |app: &SolveApp, shown: &mut Option<Shown>, result: &Value, events| {
                let mut dual = dual;
                solidcraft_ui_registry::clear_handles();
                solidcraft_ui_kit::test_support::raw_frame(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 720.0))),
                        events,
                        focused: true,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(520.0);
                        crate::ui_kit::scope(ui, |ui| measure_rows(app, ui, Some(result), shown, &mut dual, (&mut false, &mut false), &mut None));
                    },
                )
            };
            for _ in 0..3 {
                draw(&h.app, &mut shown, &result, vec![]);
            }
            let value_col = scenario::rect_of("dialog:column:measure_results:Value").expect("Value column");
            assert_eq!(scenario::rect_of("dialog:column:measure_results:in").is_some(), dual);
            assert!(scenario::rect_of("dialog:report:measure_item_0_0").is_some());
            if dual {
                let dual_col = scenario::rect_of("dialog:column:measure_results:in").unwrap();
                assert!(dual_col.left() >= value_col.right(), "secondary column sits to the right of Value");
                for label in ["ΔX", "ΔY", "ΔZ"] {
                    let pri = scenario::rect_of(&format!("dialog:report:{label}")).expect("primary cell");
                    let sec = scenario::rect_of(&format!("dialog:report:{label}:secondary")).expect("secondary cell");
                    assert!(sec.left() >= pri.right(), "{label}: secondary cell should sit right of primary cell");
                }
            }
            let pos = scenario::handle_at("dialog:list:max").unwrap();
            for pressed in [true, false] {
                draw(&h.app, &mut shown, &result, solidcraft_ui_kit::test_support::pointer(pos, pressed));
            }
            assert!(shown == Some(Shown::Max));
            let plain = json!({"items":[], "distance_mm":4,"from":[0,0,0],"to":[4,0,0]});
            shown = None;
            for _ in 0..3 {
                draw(&h.app, &mut shown, &plain, vec![]);
            }
            let pos = scenario::handle_at("measure:copy:distance").unwrap();
            draw(&h.app, &mut shown, &plain, solidcraft_ui_kit::test_support::pointer(pos, true));
            let output = draw(&h.app, &mut shown, &plain, solidcraft_ui_kit::test_support::pointer(pos, false));
            assert!(
                output.platform_output.commands.iter().any(
                    |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &crate::prefs::show_measure(&h.app, 4.0, 1, dual))
                )
            );
            // The offsets and the angle copy their own values; angle leaves the second length unit column blank.
            let angled = json!({"items":[{"type":"edge"},{"type":"edge"}], "distance_mm":13,"from":[0,0,0],"to":[3,4,12],"angle_deg":30.0});
            for _ in 0..3 {
                draw(&h.app, &mut shown, &angled, vec![]);
            }
            assert!(scenario::rect_of("dialog:report:angle:secondary").is_none());
            let length = |value| crate::prefs::show_measure(&h.app, value, 1, dual);
            for (key, value) in [("ΔX", length(3.0)), ("ΔY", length(4.0)), ("ΔZ", length(12.0)), ("angle", "30.000°".to_owned())] {
                let pos = scenario::handle_at(&format!("measure:copy:{key}")).unwrap();
                draw(&h.app, &mut shown, &angled, solidcraft_ui_kit::test_support::pointer(pos, true));
                let output = draw(&h.app, &mut shown, &angled, solidcraft_ui_kit::test_support::pointer(pos, false));
                let copied = |command: &egui::OutputCommand| matches!(command, egui::OutputCommand::CopyText(text) if *text == value);
                assert!(output.platform_output.commands.iter().any(copied), "{key}: {:?}", output.platform_output.commands);
            }
            if dual {
                std::sync::Arc::make_mut(&mut h.app.session.doc).units = "in".into();
                for _ in 0..3 {
                    draw(&h.app, &mut shown, &plain, vec![]);
                }
                let value_col = scenario::rect_of("dialog:column:measure_results:Value").expect("Value column");
                let mm_col = scenario::rect_of("dialog:column:measure_results:mm").expect("mm column for inch doc");
                assert!(mm_col.left() >= value_col.right());
                std::sync::Arc::make_mut(&mut h.app.session.doc).units = "mm".into();
            }
        }
        assert_eq!(h.app.session.undo.len(), undo, "report interactions do not edit the design");
    }

    /// #17606: Create Sketch says how to pick a plane the view shows edge-on, and only then.
    #[test]
    fn create_sketch_hints_at_planes_seen_edge_on_only_when_there_are_some() {
        use solidcraft_viewport::StandardView;
        let mut cam = solidcraft_viewport::Camera::default();
        assert!(edge_on_origin_planes(&cam).is_empty(), "the iso view sees every origin plane");
        for (view, planes) in
            [(StandardView::Top, vec!["XZ", "YZ"]), (StandardView::Front, vec!["XY", "YZ"]), (StandardView::Right, vec!["XY", "XZ"])]
        {
            cam.set_view(view);
            assert_eq!(edge_on_origin_planes(&cam), planes, "{view:?}");
        }
        cam.yaw += 0.3;
        cam.pitch = 0.4;
        assert!(edge_on_origin_planes(&cam).is_empty(), "a turned view sees every plane again");

        fn has_text(shape: &egui::Shape, text: &str) -> bool {
            match shape {
                egui::Shape::Text(t) => t.galley.text() == text,
                egui::Shape::Vec(shapes) => shapes.iter().any(|s| has_text(s, text)),
                _ => false,
            }
        }
        let mut h = Harness::new();
        let hint = tr!("sketch_panel.edge_on_hint", planes = "XZ, YZ");
        assert!(hint.starts_with("XZ, YZ are seen edge-on"), "{hint}");
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.frames(2);
        assert!(!h.shapes.iter().any(|s| has_text(&s.shape, &hint)), "no hint while every plane can be clicked");
        h.app.cam.set_view(StandardView::Top);
        h.frames(2);
        assert!(h.shapes.iter().any(|s| has_text(&s.shape, &hint)), "the panel says how to pick XZ and YZ: {hint}");
    }

    const COMMANDS: [&str; 6] =
        ["solid.extrude", "solid.fillet", "solid.chamfer", "solid.hole", "solid.pattern.rectangular", "solid.pattern.circular"];

    fn sample(h: &mut Harness) {
        h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":"5 mm"})).unwrap();
    }

    fn finger_joint_editor() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":3,"height":50,"body_name":"A","operation":"new"})).unwrap();
        h.app.run("solid.box", json!({"corner":[48.5,-48.5,0],"length":3,"width":100,"height":50,"body_name":"B","operation":"new"})).unwrap();
        let result = h.app.run("solid.finger_joint", json!({"bodies":["A","B"],"count":3,"clearance":"0.1 mm"})).unwrap();
        let id = result["feature"].as_u64().unwrap();
        h.app.edit_feature(id);
        h.frames(2);
        (h, id)
    }

    #[test]
    fn finger_joint_creation_uses_preselection_in_order() {
        let mut h = Harness::new();
        let selected = vec![Sel::Body { name: "C".into() }, Sel::Body { name: "A".into() }, Sel::Body { name: "B".into() }];
        h.app.session.selection = selected.clone();
        h.app.start("solid.finger_joint");
        let dialog = h.app.dialog.as_ref().unwrap();
        assert_eq!(dialog.inputs[0].items, selected);
        assert!(dialog.inputs[0].multi);
        assert!(dialog.editing.is_none());
        assert!(matches!(&dialog.kind, Kind::FingerJoint { edge_offset, .. } if edge_offset == "0 mm"));
        let commands = apply_commands(&h.app, dialog).unwrap();
        assert_eq!(commands[0].0, "solid.finger_joint");
        assert_eq!(commands[0].1["bodies"], json!(["C", "A", "B"]));
        assert_eq!(commands[0].1["count"], 3);
        assert_eq!(commands[0].1["edge_offset"], "0 mm");
    }

    #[test]
    fn finger_joint_creation_accepts_picks_after_opening() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":3,"height":50,"body_name":"A","operation":"new"})).unwrap();
        h.app.run("solid.box", json!({"corner":[48.5,-48.5,0],"length":3,"width":100,"height":50,"body_name":"B","operation":"new"})).unwrap();
        h.app.session.selection.clear();
        h.app.start("solid.finger_joint");
        let mut dialog = h.app.dialog.take().unwrap();
        assert!(dialog.inputs[0].items.is_empty());
        assert!(apply_commands(&h.app, &dialog).is_err());
        for name in ["B", "A"] {
            dialog.pick(&h.app.session, Sel::Body { name: name.into() });
        }
        let commands = apply_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].1["bodies"], json!(["B", "A"]));
        run_dialog(&mut h.app, &dialog).unwrap();
        assert!(matches!(
            &h.app.session.doc.features.last().unwrap().kind,
            FeatureKind::FingerJoint { bodies, count: 3, .. } if bodies.iter().map(|name| name.0.as_str()).collect::<Vec<_>>() == ["B", "A"]
        ));
    }

    #[test]
    fn finger_joint_preview_tracks_added_and_removed_bodies_without_committing() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":3,"height":50,"body_name":"A","operation":"new"})).unwrap();
        for (name, x) in [("B", 20), ("C", 70)] {
            h.app.run("solid.box", json!({"corner":[x,-48.5,0],"length":3,"width":100,"height":50,"body_name":name,"operation":"new"})).unwrap();
        }
        let before = serde_json::to_value(&h.app.session.doc).unwrap();
        h.app.session.selection.clear();
        h.app.start("solid.finger_joint");
        let mut dialog = h.app.dialog.take().unwrap();
        assert!(dialog.previews() && dialog.preview_enabled);
        for name in ["A", "B"] {
            dialog.pick(&h.app.session, Sel::Body { name: name.into() });
        }
        let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark());
        let commands = crate::dialogs::preview_commands(&h.app, &dialog).unwrap();
        let first = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
        assert!(first.replaced.contains(&"B".to_string()));
        dialog.pick(&h.app.session, Sel::Body { name: "C".into() });
        let commands = crate::dialogs::preview_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].1["bodies"], json!(["A", "B", "C"]));
        let added = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
        assert!(added.replaced.contains(&"B".to_string()) && added.replaced.contains(&"C".to_string()));
        dialog.remove_listed(&h.app.session, 0, 1, &Sel::Body { name: "B".into() });
        let commands = crate::dialogs::preview_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].1["bodies"], json!(["A", "C"]));
        let removed = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
        assert!(!removed.replaced.contains(&"B".to_string()) && removed.replaced.contains(&"C".to_string()));
        h.app.dialog = Some(dialog);
        cancel(&mut h.app);
        assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), before);
    }

    #[test]
    fn finger_joint_editor_refills_applies_and_undoes() {
        let (mut h, id) = finger_joint_editor();
        let dialog = h.app.dialog.as_mut().unwrap();
        assert_eq!(dialog.inputs[0].items, vec![Sel::Body { name: "A".into() }, Sel::Body { name: "B".into() }]);
        match &mut dialog.kind {
            Kind::FingerJoint { count, clearance, inverted, edge_offset } => {
                assert_eq!((count.as_str(), clearance.as_str(), *inverted, edge_offset.as_str()), ("3", "0.1 mm", false, "0 mm"));
                *count = "2".into();
                *clearance = "0.2 mm".into();
                *inverted = true;
                *edge_offset = "1 mm".into();
            }
            other => panic!("unexpected editor: {other:?}"),
        }
        let dialog = h.app.dialog.as_ref().unwrap().clone();
        let commands = apply_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].0, "timeline.redefine");
        assert_eq!(commands[0].1["params"]["bodies"], json!(["A", "B"]));
        run_dialog(&mut h.app, &dialog).unwrap();
        match &h.app.session.doc.feature(id).unwrap().kind {
            FeatureKind::FingerJoint { count, clearance, inverted, edge_offset, .. } => {
                assert_eq!((*count, clearance.as_str(), *inverted), (2, "0.2 mm", true));
                assert_eq!(edge_offset.as_ref().map(|value| value.as_str()), Some("1 mm"));
            }
            other => panic!("unexpected feature: {other:?}"),
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(matches!(
            &h.app.session.doc.feature(id).unwrap().kind,
            FeatureKind::FingerJoint { count: 3, inverted: false, edge_offset: None, .. }
        ));
    }

    #[test]
    fn finger_joint_editor_empty_edge_offset_uses_its_zero_default() {
        let (mut h, id) = finger_joint_editor();
        if let Kind::FingerJoint { edge_offset, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            edge_offset.clear();
        } else {
            panic!("expected finger joint editor");
        }
        let dialog = h.app.dialog.as_ref().unwrap().clone();
        let commands = apply_commands(&h.app, &dialog).unwrap();
        assert_eq!(commands[0].1["params"]["edge_offset"], serde_json::Value::Null);
        run_dialog(&mut h.app, &dialog).unwrap();
        assert!(matches!(&h.app.session.doc.feature(id).unwrap().kind, FeatureKind::FingerJoint { edge_offset: None, .. }));
    }

    #[test]
    fn finger_joint_editor_rejects_bad_inputs_and_cancel_preserves_feature() {
        let (mut h, id) = finger_joint_editor();
        let before = serde_json::to_value(h.app.session.doc.feature(id).unwrap()).unwrap();
        let dialog = h.app.dialog.as_mut().unwrap();
        if let Kind::FingerJoint { count, .. } = &mut dialog.kind {
            *count = "65".into();
        } else {
            panic!("expected finger joint editor");
        }
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
        let dialog = h.app.dialog.as_mut().unwrap();
        if let Kind::FingerJoint { count, clearance, .. } = &mut dialog.kind {
            *count = "3".into();
            clearance.clear();
        }
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
        let dialog = h.app.dialog.as_mut().unwrap();
        if let Kind::FingerJoint { clearance, .. } = &mut dialog.kind {
            *clearance = "0.1 mm".into();
        }
        dialog.inputs[0].items = vec![Sel::Body { name: "A".into() }, Sel::Body { name: "A".into() }];
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
        cancel(&mut h.app);
        assert_eq!(serde_json::to_value(h.app.session.doc.feature(id).unwrap()).unwrap(), before);
        assert_eq!(h.app.session.doc.marker, None);
    }

    #[test]
    fn feature_body_selection_action_dialogs() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A","operation":"new"})).unwrap();
        let pat = h.app.run("solid.pattern.rectangular", json!({"bodies":["A"],"dir1":[1,0,0],"count1":3,"spacing1":20})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        let pat_bodies: Vec<String> = h.app.session.model.state().feature_body_names(pat).into_iter().map(str::to_string).collect();
        assert_eq!(pat_bodies.len(), 2);

        for (cmd_id, expected_cmd, check_key) in [
            ("component.from_bodies", "component.from_bodies", "bodies"),
            ("component.create", "component.create", ""),
            ("plastic.assign_rule", "plastic.assign_rule", "bodies"),
            ("file.save_mesh", "file.save_mesh", "bodies"),
        ] {
            h.app.session.selection.clear();
            h.app.start(cmd_id);
            let mut dialog = h.app.dialog.take().unwrap();
            assert_eq!(dialog.inputs[0].accept, crate::selection::BODY_OR_FEATURE, "{cmd_id}");
            dialog.inputs[0].items = vec![Sel::Feature { id: pat }];
            let cmds = apply_commands(&h.app, &dialog).unwrap();
            assert_eq!(cmds[0].0, expected_cmd, "{cmd_id}");
            if !check_key.is_empty() {
                assert_eq!(cmds[0].1[check_key], json!(pat_bodies), "{cmd_id}");
            } else {
                // component.create appends a move command covering all resolved bodies.
                assert_eq!(cmds.len(), 2, "{cmd_id}");
                assert_eq!(cmds[1].1["bodies"], json!(pat_bodies), "{cmd_id}");
            }
        }

        // Material dialog resolves upstream feature picks to live body names.
        h.app.session.selection.clear();
        h.app.start("material.assign");
        let mut mat = h.app.dialog.take().unwrap();
        assert_eq!(mat.inputs[0].accept, crate::selection::BODY_OR_FEATURE);
        mat.inputs[0].items = vec![Sel::Feature { id: pat }];
        if let Kind::Material { index, .. } = &mut mat.kind {
            *index = 0;
        }
        let cmds = apply_commands(&h.app, &mat).unwrap();
        assert_eq!(cmds[0].0, "material.assign");
        assert_eq!(cmds[0].1["bodies"], json!(pat_bodies));

        // Interference dialog accepts BODY_OR_FEATURE.
        h.app.session.selection.clear();
        h.app.start("inspect.interference");
        let intf = h.app.dialog.take().unwrap();
        assert_eq!(intf.inputs[0].accept, crate::selection::BODY_OR_FEATURE);
    }

    #[test]
    fn common_forms_fit_both_layouts_and_scales_and_pin_footer_at_small_heights() {
        for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            for scale in [1.0, 2.0] {
                for height in [950.0, 720.0] {
                    let mut h = Harness::new();
                    h.call("ui.set", json!({"layout": mode}));
                    h.app.preferences.ui_scale = scale;
                    h.call("ui.resize", json!({"width": 1400.0 / scale, "height": height / scale}));
                    sample(&mut h);
                    for command in COMMANDS {
                        h.step(&json!({"start":command})).unwrap();
                        // Force the long Hole variant too: counterbore, tapping and multiple picks.
                        if let Some(Dialog { kind: Kind::Hole { kind, opts, .. }, .. }) = h.app.dialog.as_mut() {
                            *kind = 1;
                            opts.tapped = true;
                            opts.multiple = true;
                        }
                        h.frames(8);
                        let card = scenario::rect_of("dialog:card").unwrap();
                        let viewport = h.app.viewport.rect.unwrap();
                        assert!(
                            viewport.expand(1.0).contains_rect(card),
                            "{command} {mode:?} scale={scale} height={height}: {card:?} outside {viewport:?}"
                        );
                        for action in ["dialog:ok", "dialog:cancel"] {
                            let rect = scenario::rect_of(action).unwrap();
                            assert!(
                                card.contains_rect(rect),
                                "{command} {mode:?} scale={scale} height={height}: clipped {action} {rect:?} card={card:?}"
                            );
                        }
                        assert!(crate::shell::covered_rects(&h.app).contains(&card));
                        assert!(card.width() <= 301.0, "{card:?}");
                        h.step(&json!({"widget":"Cancel"})).unwrap();
                        assert!(h.app.dialog.is_none(), "{command}");
                    }
                }
            }
        }
    }

    #[test]
    fn tiny_windows_do_not_panic_or_publish_non_finite_cards() {
        for mode in [crate::ui_kit::LayoutMode::Floating, crate::ui_kit::LayoutMode::Docked] {
            for size in [(1.0, 1.0), (40.0, 80.0), (180.0, 240.0)] {
                let mut h = Harness::new();
                h.call("ui.set", json!({"layout": mode}));
                sample(&mut h);
                h.call("ui.resize", json!({"width":size.0,"height":size.1}));
                for command in COMMANDS {
                    h.app.start(command);
                    assert!(h.app.dialog.is_some(), "{command} must actually open");
                    h.frames(3);
                    if let Some(rect) = h.app.viewport.dialog_rect {
                        assert!(rect.is_finite() && rect.width() >= 0.0 && rect.height() >= 0.0, "{command}: {rect:?}");
                    }
                    cancel(&mut h.app);
                }
            }
        }
    }

    #[test]
    fn fillet_options_keep_the_existing_command_parameters() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        choose(&mut h, "Continuity", "Curvature (G2)");
        assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("type"), Some(&json!("curvature")));
        h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Fillet { chain: false, .. }));
        // Color edges is the remembered preference, not a command parameter.
        assert!(!h.app.preferences.hover_edge_lit);
        h.step(&json!({"click":{"handle":"dialog:ui.fillet_color_edges"}})).unwrap();
        assert!(h.app.preferences.hover_edge_lit);
        assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("type"), Some(&json!("curvature")));
        h.step(&json!({"click":{"handle":"dialog:section:Options"}})).unwrap();
        h.frames(2);
        assert!(scenario::handle_at("dialog:Tangent Chain").is_none());
        h.step(&json!({"click":{"handle":"dialog:section:Options"}})).unwrap();
        h.frames(2);
        assert!(scenario::handle_at("dialog:Tangent Chain").is_some());
    }
    /// #15939: with Tangent Chain unticked, one picked edge is rounded alone, not with the edges
    /// that run on from it smoothly. A 40 x 30 x 20 box with one upright edge rounded: its top
    /// back edge runs on into the round's top edge, and that into the top right edge.
    #[test]
    fn a_fillet_with_tangent_chain_off_rounds_the_picked_edge_alone() {
        use solidcraft_engine::geom::MeshGeom;
        let volume = |h: &Harness| crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().measure().volume;
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("solid.fillet", json!({"edges": [[40, 30, 10]], "radius": "5"})).unwrap();
        let before = volume(&h);
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Fillet { chain: false, .. }));
        let edge = edge_sel(&h.app.session, Vec3::new(17.5, 30.0, 20.0)).unwrap();
        let session = &h.app.session;
        h.app.dialog.as_mut().unwrap().pick(session, edge);
        assert_eq!(h.app.dialog.as_ref().unwrap().items().len(), 1);
        let p = parameters(&h);
        assert_eq!(p["tangent_chain"], json!(false), "{p}");
        h.app.run("solid.fillet", p).unwrap();
        // A 2 mm round along the 35 mm straight edge takes (1 - pi/4) r^2 L = 30.0 mm^3; with
        // the chain, the round's top edge and the 25 mm right edge go too (59 mm^3).
        let removed = before - volume(&h);
        assert!((27.0..33.0).contains(&removed), "removed {removed} mm^3");
        // Editing it keeps the chain off; a fillet a script saved with the chain on keeps it on.
        let saved = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(saved);
        assert_eq!(redefined(&h)["tangent_chain"], json!(false));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.app.run("solid.fillet", json!({"edges": [[0, 15, 0]], "radius": "1"})).unwrap();
        let scripted = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(scripted);
        assert_ne!(redefined(&h)["tangent_chain"], json!(false));
    }

    /// #26245: an upstream edit removed two of a round's edges (a lug's rectangle deleted from its
    /// sketch). Edit Feature lists the two apart, first, with their points; it keeps them out of
    /// what OK sends, so the lug's join, 5 mm from the block's bottom edge, does not round that
    /// edge instead; a row's remove button drops one; OK with one left asks first, and Drop
    /// missing edges and apply applies the round on the edges that are left.
    ///
    /// Test change: the form has one row more (End on Curved Face, behaviour decision 182), so at this window height
    /// the question and its button come up from under the fold, by the dialog's own scroll. The test waits
    /// for it and wants the button in sight.
    #[test]
    fn edit_feature_lists_the_edges_an_upstream_edit_removed_and_drops_them_on_request() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        let run = |h: &mut Harness, command: &str, p: Value| {
            h.app.run(command, p).unwrap_or_else(|e| panic!("{command}: {e}"));
        };
        run(&mut h, "sketch.create", json!({"plane":"XY","name":"BaseSketch"}));
        run(&mut h, "sketch.rectangle.two_point", json!({"p0":[-50,-30],"p1":[50,30]}));
        run(&mut h, "sketch.finish", json!({}));
        run(&mut h, "solid.extrude", json!({"sketch":"BaseSketch","distance":20,"operation":"new"}));
        run(&mut h, "sketch.create", json!({"plane":"XY","name":"LugSketch"}));
        run(&mut h, "sketch.rectangle.two_point", json!({"p0":[-70,-10],"p1":[-50,10]}));
        run(&mut h, "sketch.finish", json!({}));
        run(&mut h, "solid.extrude", json!({"sketch":"LugSketch","distance":10,"operation":"join"}));
        let edges = json!([[-50, 0, 20], [-50, -10, 5], [-70, 0, 10], [0, -30, 20], [-50, -20, 0]]);
        run(&mut h, "solid.fillet", json!({"name":"Round","body":"Body1","radius":1,"edges":edges}));
        let round = h.app.session.doc.find_feature("Round").unwrap().id;
        run(&mut h, "sketch.edit", json!({"sketch":"LugSketch"}));
        run(&mut h, "sketch.delete", json!({"entities":["l1","l2","l3","l4"]}));
        run(&mut h, "sketch.finish", json!({}));
        let error = |h: &Harness| h.app.session.model.result(round).and_then(|r| r.error.clone());
        assert!(error(&h).is_some_and(|e| e.contains("reselect")), "{:?}", error(&h));

        h.app.edit_feature(round);
        h.frames(4);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.missing_edges, vec![Vec3::new(-50.0, -10.0, 5.0), Vec3::new(-70.0, 0.0, 10.0)]);
        assert_eq!(d.listed, Some(0), "the list opens to show them");
        assert_eq!(d.inputs[0].items.len(), 3);
        assert_eq!(missing_edge_label(&h.app.session, Vec3::new(-70.0, 0.0, 10.0)), "Missing edge at (-70 mm, 0 mm, 10 mm)");
        // Two red rows, then the three edges.
        assert!(scenario::rect_of("dialog:list:Edges:4").is_some() && scenario::rect_of("dialog:list:Edges:5").is_none());
        let sent = redefined(&h)["edges"].as_array().cloned().unwrap();
        assert_eq!(sent.len(), 3, "{sent:?}");
        let near = |p: &Value, q: [f64; 3]| (0..3).all(|k| (p[k].as_f64().unwrap() - q[k]).abs() < 1.0);
        assert!(!sent.iter().any(|p| near(p, [-50.0, -10.0, 5.0]) || near(p, [-70.0, 0.0, 10.0])), "{sent:?}");

        // A row's remove button drops that missing edge alone.
        h.step(&json!({"click":{"handle":"dialog:list:Edges:0:remove"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().unwrap().missing_edges, vec![Vec3::new(-70.0, 0.0, 10.0)]);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 3);

        // OK asks first, and changes nothing yet.
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(3);
        let d = h.app.dialog.as_ref().expect("the dialog stays open");
        assert_eq!(d.error.as_deref(), Some(MISSING_EDGES));
        assert!(scenario::handle_at("dialog:create_issue").is_none(), "guidance, not a failure to report");
        assert_eq!(h.app.session.doc.feature(round).map(|f| f.edge_names.len()), Some(5));
        // The scroll is animated.
        h.frames(30);
        let viewport = scenario::rect_of("dialog:body:viewport").expect("the dialog's fields");
        let button = scenario::handle_at("dialog:drop_missing_edges").expect("the button scrolls into view");
        assert!(viewport.contains(button), "{button:?} in {viewport:?}");
        h.step(&json!({"click":{"handle":"dialog:drop_missing_edges"}})).unwrap();
        for _ in 0..200 {
            if h.app.dialog.is_none() {
                break;
            }
            h.frames(1);
        }
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert_eq!(error(&h), None);
        match &h.app.session.doc.feature(round).unwrap().kind {
            FeatureKind::Fillet { edges, .. } => assert_eq!(edges.len(), 3, "{edges:?}"),
            k => panic!("{k:?}"),
        }
    }

    /// #37850: an object of a pattern or a Mirror that an upstream edit removed. Four 5 x 5 x 40
    /// posts (1000 mm³ each) along X, patterned 3 along Y or mirrored. With a count of 3 the fourth
    /// is gone: it is listed apart, first, OK asks before dropping it, and its row's remove button
    /// takes it out alone. With the third skipped instead, that one stays listed, first, with why,
    /// and OK applies with it or without it. Either way 3 posts are left: 3 x 3 = 9 with the
    /// pattern, and 3 x 2 = 6 with the Mirror.
    #[test]
    fn edit_feature_marks_a_patterns_missing_body_and_takes_it_out_on_request() {
        crate::i18n::install();
        let ok = |h: &mut Harness| {
            h.step(&json!({"widget":"OK"})).unwrap();
            for _ in 0..200 {
                if h.app.dialog.as_ref().is_none_or(|d| d.error.is_some()) {
                    break;
                }
                h.frames(1);
            }
        };
        let volume = |h: &Harness| -> f64 {
            let state = h.app.session.world_state().unwrap();
            state.bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).sum()
        };
        let posts = json!(["Post", "Post (2)", "Post (3)", "Post (4)"]);
        let again = json!({"bodies": posts, "dir1": [0, 1, 0], "count1": 3, "spacing1": 30});
        for (command, params, total) in
            [("solid.pattern.rectangular", again, 9000.0), ("solid.mirror", json!({"bodies": posts, "plane": "XZ"}), 6000.0)]
        {
            let mut h = Harness::new();
            h.call("ui.resize", json!({"width":1400,"height":1000}));
            h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 40, "corner": [0, 1, 0], "body_name": "Post"})).unwrap();
            let row = |count: u32, skip: &[u32]| json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": count, "spacing1": 20, "skip": skip});
            h.app.run("solid.pattern.rectangular", row(4, &[])).unwrap();
            h.app.run(command, params).unwrap();
            let id = h.app.session.doc.features.last().unwrap().id;
            let redefine_row = |h: &mut Harness, count: u32, skip: &[u32]| {
                let p = json!({"feature": "RectangularPattern1", "command": "solid.pattern.rectangular", "params": row(count, skip)});
                h.app.run("timeline.redefine", p).unwrap();
            };
            let listed = |h: &Harness| match &h.app.session.doc.feature(id).unwrap().kind {
                FeatureKind::Pattern { bodies, .. } | FeatureKind::Mirror { bodies, .. } => bodies.iter().map(|b| b.0.clone()).collect::<Vec<_>>(),
                k => panic!("{k:?}"),
            };
            // The rows drawn under Objects, by the handle each gets.
            let rows = || (0..9).filter(|k| scenario::rect_of(&format!("dialog:list:Objects:{k}")).is_some()).count();

            // Every body is there: nothing is marked, and the list stays closed.
            h.app.edit_feature(id);
            h.frames(4);
            let d = h.app.dialog.as_ref().unwrap();
            assert!(d.missing_bodies.is_empty() && d.left_out_bodies.is_empty() && d.listed.is_none(), "{command}");
            assert_eq!(d.inputs[0].items.len(), 4, "{command}");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);

            // One of the four is skipped: it is still listed, first, and OK keeps it.
            redefine_row(&mut h, 4, &[3]);
            h.app.edit_feature(id);
            h.frames(4);
            let d = h.app.dialog.as_ref().unwrap();
            assert!(d.missing_bodies.is_empty(), "{command}: {:?}", d.missing_bodies);
            assert_eq!((d.listed, rows()), (Some(0), 4), "{command}");
            let first = d.listed_items(&h.app.session, 0).first().cloned().unwrap();
            assert_eq!(first, Sel::Body { name: "Post (3)".into() }, "{command}");
            let (label, detail, tone) = selection_row_parts(&h.app.session, crate::prefs::OriginPlaneNames::default(), d, &d.inputs[0], &first);
            assert_eq!((label.as_str(), detail.as_deref()), ("Post (3)", Some("skipped in RectangularPattern1")), "{command}");
            assert_eq!(tone, solidcraft_ui_intent::form::PickTone::Warning, "{command}");
            ok(&mut h);
            assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
            assert_eq!(listed(&h).len(), 4, "{command}");
            assert!((volume(&h) - total).abs() < 1e-6 * total, "{command}: {}", volume(&h));

            // One of the four is gone: OK asks first and changes nothing yet.
            redefine_row(&mut h, 3, &[]);
            assert!(h.app.session.model.result(id).is_some_and(|r| r.error.is_some()), "{command}");
            h.app.edit_feature(id);
            h.frames(4);
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(d.missing_bodies, ["Post (4)"], "{command}");
            assert_eq!(d.inputs[0].items.len(), 3, "{command}");
            assert_eq!((d.listed, rows()), (Some(0), 4), "{command}");
            ok(&mut h);
            // The dialog scrolls the message and its button into view, over some frames.
            for _ in 0..120 {
                h.frames(1);
                if scenario::handle_at("dialog:drop_missing_objects").is_some() {
                    break;
                }
            }
            let d = h.app.dialog.as_ref().expect("the dialog stays open");
            assert_eq!(d.error.as_deref(), Some(MISSING_BODIES), "{command}");
            let button = scenario::rect_of("dialog:drop_missing_objects");
            assert!(scenario::handle_at("dialog:drop_missing_objects").is_some(), "{command}: the button is at {button:?}");
            assert!(scenario::handle_at("dialog:create_issue").is_none(), "{command}: guidance, not a failure to report");
            assert_eq!(listed(&h).len(), 4, "{command}");
            // Its row's remove button takes that one out, and OK then applies.
            h.step(&json!({"click":{"handle":"dialog:list:Objects:0:remove"}})).unwrap();
            h.frames(2);
            let d = h.app.dialog.as_ref().unwrap();
            assert!(d.missing_bodies.is_empty() && d.error.is_none(), "{command}: {:?}", d.error);
            assert_eq!((d.inputs[0].items.len(), rows()), (3, 3), "{command}");
            ok(&mut h);
            assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
            assert_eq!(listed(&h), ["Post", "Post (2)", "Post (3)"], "{command}");
            assert_eq!(h.app.session.model.result(id).and_then(|r| r.error.clone()), None, "{command}");
            assert!((volume(&h) - total).abs() < 1e-6 * total, "{command}: {}", volume(&h));
        }
    }

    fn fillet_harness() -> Harness {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        let edge = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)).unwrap();
        h.app.session.selection = vec![edge];
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        h
    }

    #[test]
    fn between_faces_ignores_but_keeps_the_corner_draft() {
        let mut extra = serde_json::Map::new();
        extra.insert("corner".into(), json!("g2"));
        assert!(!fillet_option_applies(&extra, "turn"));
        extra.insert("between_faces".into(), json!(true));
        assert!(!fillet_option_applies(&extra, "corner"));
        assert!(fillet_option_applies(&extra, "turn"));
        extra.remove("between_faces");
        assert_eq!(extra["corner"], "g2");
        assert!(!fillet_option_applies(&extra, "turn"));
    }

    #[test]
    fn between_faces_uses_the_two_face_picks_without_changing_the_default() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        sample(&mut h);
        let top = face_sel(&h.app.session, Vec3::new(5., 5., 5.)).unwrap();
        let front = face_sel(&h.app.session, Vec3::new(5., 0., 2.)).unwrap();
        let picked = [top, front];
        h.app.session.selection = picked.to_vec();
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        let both = parameters(&h);
        assert!(both.get("between_faces").is_none());
        assert_eq!(both["faces"].as_array().unwrap().len(), 2);
        let toggle = json!({"click":{"handle":"dialog:ui.fillet_between_faces"}});
        h.step(&toggle).unwrap();
        let shared = parameters(&h);
        assert_eq!(shared["between_faces"], both["faces"]);
        // An older engine ignoring the new key must have nothing to round.
        assert!(shared.get("faces").is_none());
        assert_eq!(shared["tangent_chain"], false);
        assert!(shared.get("edges").is_none());
        h.step(&toggle).unwrap();
        assert_eq!(parameters(&h), both);
        h.app.run("solid.fillet", shared).unwrap();
        let f = h.app.session.doc.features.last().unwrap();
        assert!(matches!(&f.kind, FeatureKind::Fillet { edges, faces, .. } if edges.len() == 1 && faces.is_empty()));
    }

    #[test]
    fn between_faces_edit_shows_only_the_two_support_faces_of_a_chamfer() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1280,"height":720}));
        sample(&mut h);
        h.app.run("solid.chamfer", json!({"edges":[[5,0,5]],"distance":1})).unwrap();
        h.app.run("solid.fillet", json!({"between_faces":[[5,5,5],[5,0,2]],"radius":2})).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(id);
        let params = redefined(&h);
        assert_eq!(params["between_faces"].as_array().unwrap().len(), 2);
        assert!(params.get("faces").is_none());
        assert!(params.get("edges").is_none());
    }

    /// #10863: a round's joins are smooth and Fillet refuses them, so picking the top face of a
    /// plate whose outer top edges are rounded rounds the hole's rim alone.
    #[test]
    fn a_face_pick_leaves_out_the_edges_a_round_already_meets() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        h.app.run("solid.hole", json!({"position":[5,5,5],"diameter":2})).unwrap();
        h.app.run("solid.fillet", json!({"edges":[[5,0,5],[5,10,5],[0,5,5],[10,5,5]],"radius":1})).unwrap();
        let face = face_sel(&h.app.session, Vec3::new(2.0, 2.0, 5.0)).unwrap();
        h.app.session.selection = vec![face];
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        // A face pick is sent as the face (#25469); the rebuild reads its edges.
        let p = parameters(&h);
        assert_eq!(p["faces"].as_array().map(Vec::len), Some(1), "{p}");
        assert!(p.get("edges").is_none(), "{p}");
        // The edges the dialog's corners and bodies are read from leave the round-met edges out.
        let items = h.app.dialog.as_ref().unwrap().items();
        let ids = super::super::fillet_edge_ids(&h.app.session, &items);
        let world = crate::open_meshing::session_world(&h.app.session);
        assert!(!ids.is_empty(), "{ids:?}");
        for (body, i) in &ids {
            let mid = polyline_mid(&world.body(body).unwrap().mesh().edges[*i]);
            assert!(((mid.x - 5.0).det_hypot(mid.y - 5.0) - 1.0).abs() < 1e-3, "an edge off the hole's rim: {mid:?}");
        }
        // Fillet refuses a round's smooth joins, so this builds only if the rebuild leaves them out too.
        h.app.run("solid.fillet", p).unwrap();
    }

    /// A 1° crease is not a smooth join: Fillet rounds it, so a face pick keeps it.
    #[test]
    fn a_face_pick_keeps_a_one_degree_crease() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        let rise = 10.0 * 1f64.to_radians().det_tan();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Crease"})).unwrap();
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 5.0 + rise], [10.0, 5.0], [0.0, 5.0]];
        for (i, a) in outline.iter().enumerate() {
            h.app.run("sketch.line", json!({"points":[a, outline[(i + 1) % outline.len()]]})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance":"5 mm"})).unwrap();
        let face = face_sel(&h.app.session, Vec3::new(5.0, 5.0, 2.5)).unwrap();
        h.app.session.selection = vec![face];
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        // A face pick is sent as the face (#25469); the dialog's edges for it keep the crease.
        let p = parameters(&h);
        assert_eq!(p["faces"].as_array().map(Vec::len), Some(1), "{p}");
        let items = h.app.dialog.as_ref().unwrap().items();
        let ids = super::super::fillet_edge_ids(&h.app.session, &items);
        let world = crate::open_meshing::session_world(&h.app.session);
        let crease = ids.iter().any(|(body, i)| {
            let mid = polyline_mid(&world.body(body).unwrap().mesh().edges[*i]);
            (mid.x - 10.0).abs() < 1e-6 && (mid.y - 5.0).abs() < 1e-6
        });
        assert!(crease, "the 1° crease at x = 10 left out: {ids:?}");
    }

    fn parameters(h: &Harness) -> Value {
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands.first().unwrap().0, "solid.fillet");
        commands.first().unwrap().1.clone()
    }

    /// The parameters an edit dialog's OK gives its feature again.
    fn redefined(h: &Harness) -> Value {
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let (cmd, p) = commands.first().unwrap();
        assert_eq!(cmd, "timeline.redefine", "{p}");
        assert_eq!(p["command"], json!("solid.fillet"), "{p}");
        p["params"].clone()
    }

    fn choose(h: &mut Harness, row: &str, option: &str) {
        h.step(&json!({"click":{"handle":format!("dialog:{row}")}})).unwrap();
        h.step(&json!({"click":{"handle":format!("dialog:{row}:{option}")}})).unwrap();
        h.frames(2);
    }

    /// Choose the fillet type labelled `label` as a user does: the curvature continuous round is
    /// Constant radius at Curvature (G2) in the Continuity row, any other a Type.
    fn choose_type(h: &mut Harness, label: &str) {
        if label == FILLET_TYPES[FILLET_CURVATURE].0 {
            choose(h, "Type", FILLET_TYPES[FILLET_CONSTANT].0);
            choose(h, "Continuity", "Curvature (G2)");
        } else {
            choose(h, "Type", label);
            if label == FILLET_TYPES[FILLET_CONSTANT].0 {
                choose(h, "Continuity", "Tangent (G1)");
            }
        }
    }

    #[test]
    fn fillet_and_chamfer_name_the_body_of_their_edges() {
        // Named, the feature looks for its edges on that body alone instead of meshing every
        // body of the design on each preview and apply.
        let h = fillet_harness();
        let body = h.app.session.world_state().unwrap().bodies.first().unwrap().name.clone();
        let p = parameters(&h);
        assert_eq!(p["body"], json!(body), "{p}");
        // Edges of two bodies name none: each point finds its own.
        let mut h = Harness::new();
        sample(&mut h);
        h.app.run("solid.box", json!({"length":4,"width":4,"height":4,"corner":[20,0,0],"operation":"new"})).unwrap();
        let a = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)).unwrap();
        let b = edge_sel(&h.app.session, Vec3::new(22.0, 0.0, 4.0)).unwrap();
        h.app.session.selection = vec![a, b];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(4);
        // Picks on two bodies run one command per body, each with its own body and edge (#12453).
        let bodies: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands.len(), 2, "{commands:?}");
        for ((cmd, p), body) in commands.iter().zip(&bodies) {
            assert_eq!(*cmd, "solid.chamfer");
            assert_eq!(p["body"], json!(body), "{p}");
            assert_eq!(p["edges"].as_array().unwrap().len(), 1, "{p}");
        }
    }

    #[test]
    fn fillet_picks_on_a_split_body_round_both_halves() {
        // (#12453) The two halves of a split body share their section edges, so a pick on each
        // half names no single body: each half's edge goes in its own command, and both halves round.
        let mut h = Harness::new();
        sample(&mut h);
        h.app.run("solid.box", json!({"length":20,"width":10,"height":10,"corner":[0,0,0],"operation":"new","body_name":"Block"})).unwrap();
        h.app.run("solid.split_body", json!({"body":"Block","plane":{"origin":[10,0,0],"normal":[1,0,0]}})).unwrap();
        let halves: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().skip(1).map(|b| b.name.clone()).collect();
        assert_eq!(halves.len(), 2, "{halves:?}");
        let left = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 10.0)).unwrap();
        let right = edge_sel(&h.app.session, Vec3::new(15.0, 0.0, 10.0)).unwrap();
        // The section edge both halves share: on main the engine refuses its point ("lies on edges of 2 bodies").
        let section = edge_sel(&h.app.session, Vec3::new(10.0, 5.0, 10.0)).unwrap();
        let section_body = match &section {
            Sel::Edge { body, .. } => body.clone(),
            other => panic!("{other:?}"),
        };
        h.app.session.selection = vec![left, right, section];
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        let before: Vec<f64> = {
            let st = h.app.session.world_state().unwrap();
            halves.iter().map(|name| st.body(name).unwrap().measure().unwrap().volume).collect()
        };
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands.len(), 2, "{commands:?}");
        // The section edge goes in the command of the body edge_sel gave it, and no other.
        let on_section = |p: &Value| p["edges"].as_array().unwrap().iter().any(|e| e[0] == json!(10.0) && e[2] == json!(10.0));
        for (_, p) in &commands {
            assert_eq!(on_section(p), p["body"] == json!(section_body), "{p}");
        }
        for (cmd, mut p) in commands {
            assert_eq!(cmd, "solid.fillet");
            p["radius"] = json!(1);
            h.app.run(&cmd, p).unwrap();
        }
        let st = h.app.session.world_state().unwrap();
        for (name, volume) in halves.iter().zip(before) {
            let after = st.body(name).unwrap().measure().unwrap().volume;
            assert!(after < volume, "{name} should lose volume from its rounded edge: {volume} -> {after}");
        }
    }

    #[test]
    fn fillet_picks_on_two_bodies_cannot_edit_a_feature() {
        // Editing keeps only one command (apply_commands), so picks on two bodies are refused, not dropped (#12453).
        let mut h = Harness::new();
        sample(&mut h);
        h.app.run("solid.box", json!({"length":20,"width":10,"height":10,"corner":[0,0,0],"operation":"new","body_name":"Block"})).unwrap();
        h.app.run("solid.split_body", json!({"body":"Block","plane":{"origin":[10,0,0],"normal":[1,0,0]}})).unwrap();
        let left = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 10.0)).unwrap();
        let right = edge_sel(&h.app.session, Vec3::new(15.0, 0.0, 10.0)).unwrap();
        h.app.session.selection = vec![left, right];
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        h.frames(4);
        h.app.dialog.as_mut().unwrap().editing = Some((1, None));
        let err = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
        assert!(err.contains("one body"), "{err}");
    }

    #[test]
    fn press_pull_on_a_bore_inside_another_part_moves_that_bore() {
        // A pin standing inside a hollow housing that comes first: by its point alone the face
        // was looked for on the housing, whose box holds it, and the command failed with
        // "no face at …". The dialog now names the pin.
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":100,"width":100,"height":100,"body_name":"Housing"})).unwrap();
        h.app.run("solid.box", json!({"length":80,"width":80,"height":100,"corner":[10,10,10],"operation":"cut","targets":["Housing"]})).unwrap();
        h.app.run("solid.cylinder", json!({"base":[50,50,20],"radius":5,"height":20,"operation":"new","body_name":"Pin"})).unwrap();
        let face = face_sel(&h.app.session, Vec3::new(55.0, 50.0, 30.0)).unwrap();
        assert!(matches!(&face, Sel::Face { body, .. } if body == "Pin"), "{face:?}");
        h.app.session.selection = vec![face];
        h.step(&json!({"start":"solid.press_pull"})).unwrap();
        h.frames(4);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let (cmd, mut p) = commands.first().cloned().unwrap();
        assert_eq!(cmd, "solid.offset_face");
        assert_eq!(p["body"], json!("Pin"), "{p}");
        p["distance"] = json!(1);
        h.app.run(&cmd, p).unwrap();
        let st = h.app.session.world_state().unwrap();
        let pin = st.body("Pin").unwrap().measure().unwrap();
        let expected = std::f64::consts::PI * 36.0 * 20.0;
        assert!((pin.volume - expected).abs() < expected * 1e-3, "pin volume {} (expected {expected})", pin.volume);
        let housing = st.body("Housing").unwrap().measure().unwrap();
        assert!((housing.volume - (1e6 - 80.0 * 80.0 * 90.0)).abs() < 1.0, "the housing is unchanged: {}", housing.volume);
    }

    #[test]
    fn full_round_uses_three_named_faces_and_no_radius_even_on_edit() {
        let mut h = fillet_harness();
        choose_type(&mut h, "ui.fillet_full_round");
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.items().is_empty(), "the original edge cannot be a face");
        assert_eq!(d.inputs[0].accept, FACES);
        assert!(scenario::handle_at("dialog:Radius").is_none());
        assert!(scenario::handle_at("dialog:Tangent Chain").is_none());
        for p in [Vec3::new(5.0, 5.0, 0.0), Vec3::new(10.0, 5.0, 2.5), Vec3::new(5.0, 5.0, 5.0)] {
            assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
            let session = &h.app.session;
            h.app.dialog.as_mut().unwrap().pick(session, face_sel(session, p).unwrap());
        }
        let params = parameters(&h);
        assert_eq!(params["type"], "full_round");
        let faces = params["faces"].as_array().unwrap();
        assert_eq!(faces.len(), 3);
        assert!(faces.iter().all(Value::is_string));
        assert!(params.get("radius").is_none() && params.get("edges").is_none());
        let result = h.app.run("solid.fillet", params.clone()).unwrap();
        assert_eq!(result["radius_applied"], 2.5);
        h.app.edit_feature(result["feature"].as_u64().unwrap());
        let sent = redefined(&h);
        assert_eq!(sent["faces"], params["faces"]);
        assert_eq!(sent["type"], "full_round");
        assert!(sent.get("radius").is_none() && sent.get("edges").is_none());
        assert!(sent.get("overflow").is_none() && sent.get("tangent_chain").is_none());
    }

    #[test]
    fn every_type_choice_produces_its_supported_command_without_changing_defaults() {
        for (label, key) in FILLET_TYPES {
            let mut h = fillet_harness();
            let original = parameters(&h);
            h.frames(3);
            assert_eq!(parameters(&h), original, "merely drawing the default form is lossless");
            choose_type(&mut h, label);
            let p = parameters(&h);
            assert_eq!(p.get("type").and_then(Value::as_str).unwrap_or("constant"), key, "{p}");
            if key == "two_distance" {
                assert_eq!(p["distance"], original["radius"]);
                assert!(p["distance2"].is_string());
                assert_eq!(p["flip"], json!(false));
                assert!(p.get("radius").is_none());
            } else {
                assert_eq!(p["radius"], original["radius"]);
            }
            assert_eq!(p["edges"], original["edges"]);
            assert!(p.get("preview").is_none() && p.get("preview_enabled").is_none());
            if key == "variable" {
                assert_eq!(p["radius2"], json!("1 mm"));
                assert!(p["start"].is_array());
            }
            if key == "spline" {
                assert_eq!(p["radii"].as_array().unwrap().len(), 4);
                assert_eq!(p["knots"].as_array().unwrap().len(), 9);
                assert!(p["start"].is_array());
            }
            // The round's Continuity row goes with the constant round only (owner's decision of
            // 2026-12-06): Constant radius at Tangent (G1) is the circular round, at Curvature (G2)
            // `type: curvature`. Every other type chooses its section in Type alone.
            let round = matches!(key, "constant" | "curvature");
            assert_eq!(scenario::handle_at("dialog:Continuity").is_some(), round, "{label}");
        }
    }

    #[test]
    fn if_too_large_maps_to_fit() {
        let mut h = fillet_harness();
        assert!(scenario::handle_at("dialog:section:Advanced").is_none(), "no Advanced section: its one row sits with Type");
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_reduce");
        assert_eq!(parameters(&h)["fit"], json!("reduce"));
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_taper");
        assert_eq!(parameters(&h)["fit"], json!("taper"));
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_exact");
        assert!(parameters(&h).get("fit").is_none());
        choose(&mut h, "Type", "Chord length");
        assert!(scenario::handle_at("dialog:ui.fillet_fit").is_none(), "a fitted radius is for Constant radius only");
    }

    /// An incompatible radius or corner suspends the turn and retains its draft.
    #[test]
    fn turns_maps_to_turn_and_rules_out_what_a_swept_corner_does_not_take() {
        let mut h = fillet_harness();
        set_edges(&mut h, 3);
        assert!(scenario::handle_at("dialog:ui.fillet_turn").is_some());
        assert!(parameters(&h).get("turn").is_none(), "Auto is the default, not sent");
        choose(&mut h, "ui.fillet_turn", "ui.fillet_turn_swept");
        assert_eq!(parameters(&h)["turn"], json!("swept"));
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_reduce");
        assert_eq!((parameters(&h)["turn"].clone(), parameters(&h)["fit"].clone()), (json!("swept"), json!("reduce")));
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_taper");
        assert!(parameters(&h).get("turn").is_none(), "an incompatible turn stays out of the command");
        assert_eq!(h.app.dialog.as_ref().unwrap().extra["turn"], "swept");
        choose(&mut h, "ui.fillet_fit", "ui.fillet_fit_exact");
        assert_eq!(parameters(&h)["turn"], "swept", "returning to exact restores the authored turn");
        choose(&mut h, "ui.corners", "Curvature (G2)");
        assert!(parameters(&h).get("turn").is_none());
        assert_eq!(h.app.dialog.as_ref().unwrap().extra["turn"], "swept");
        choose(&mut h, "ui.corners", "Tangent (G1)");
        assert_eq!(parameters(&h)["turn"], "swept");
        choose(&mut h, "ui.fillet_turn", "ui.fillet_turn_mitre");
        assert_eq!(parameters(&h)["turn"], json!("mitre"), "Mitre is sent: it is not the default");
        choose(&mut h, "ui.fillet_turn", "ui.fillet_turn_auto");
        assert!(parameters(&h).get("turn").is_none(), "the default is not sent");
        choose(&mut h, "ui.fillet_turn", "ui.fillet_turn_swept");
        choose(&mut h, "Type", "Chord length");
        assert!(parameters(&h).get("turn").is_none() && scenario::handle_at("dialog:ui.fillet_turn").is_none(), "Turns is for Constant radius only");
    }

    /// A new fillet's Turns row starts at Auto, and an existing fillet keeps its own saved
    /// turn, so editing it never rewrites it.
    #[test]
    fn a_new_fillet_starts_at_auto_and_an_existing_one_keeps_its_turn() {
        // A new fillet's Turns row is Auto, which the command does not take (it is the
        // default): nothing is sent.
        let mut h = fillet_harness();
        set_edges(&mut h, 3);
        assert!(h.widget("Auto").is_some(), "a new fillet's Turns row starts at Auto");
        assert!(parameters(&h).get("turn").is_none(), "Auto is the default, not sent");
        // An existing fillet keeps its own saved turn: a mitred one stays mitred, and one saved
        // at Auto stays Auto.
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        for (edge, turn, sent) in [([20, 0, 20], Some("mitre"), Some("mitre")), ([20, 30, 20], None, None)] {
            let mut p = json!({"edges": [edge], "radius": "1", "tangent_chain": false});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            h.app.run("solid.fillet", p).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(saved);
            h.frames(4);
            assert_eq!(redefined(&h).get("turn").and_then(Value::as_str), sent, "{turn:?}");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
        }
    }

    /// Editing a fillet keeps its turn. A mitred fillet, as every fillet saved before the
    /// rolling-ball default is, gives `turn: mitre` again, so it stays mitred rather than taking
    /// the new default; a fillet made with the default gives none (the default again); a swept
    /// one gives `turn: swept`.
    #[test]
    fn editing_a_fillet_keeps_its_turn() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        // a top edge of the box each: a front, the back and a side
        for (edge, turn, sent) in
            [([20, 0, 20], Some("mitre"), Some("mitre")), ([20, 30, 20], None, None), ([0, 15, 20], Some("swept"), Some("swept"))]
        {
            let mut p = json!({"edges": [edge], "radius": "1", "tangent_chain": false});
            if let Some(t) = turn {
                p["turn"] = json!(t);
            }
            h.app.run("solid.fillet", p).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(saved);
            h.frames(4);
            assert_eq!(redefined(&h).get("turn").and_then(Value::as_str), sent, "{turn:?}");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
        }
    }

    /// The dialog follows the option model (`fillet_option_applies`): through every type, fit and
    /// corner choice, in either order, each option it shows is one the others allow, and the
    /// command it builds is never refused for its options (`solid.fillet` runs it on a copy of
    /// the design). Unavailable choices remain in the draft.
    #[test]
    fn no_reachable_fillet_option_state_is_refused_for_its_options() {
        let refused_for_options = |e: &str| e.contains("take a constant radius") || e.contains("is built for") || e.contains("are built for");
        // Each distinct command is run once.
        let ran = std::cell::RefCell::new(std::collections::BTreeSet::new());
        let check = |h: &Harness, what: &str| {
            let p = parameters(h);
            let constant = p.get("type").is_none_or(|t| t == "constant");
            let exact = p.get("fit").is_none_or(|f| f == "exact");
            assert!(constant || p.get("fit").is_none(), "{what}: fit without Constant radius: {p}");
            assert!(constant && exact || (p.get("corner").is_none() && p.get("setbacks").is_none()), "{what}: a curvature corner with {p}");
            assert_eq!(scenario::handle_at("dialog:ui.fillet_fit").is_some(), constant, "{what}: Face limits shows exactly with Constant radius");
            assert_eq!(scenario::handle_at("dialog:ui.corners").is_some(), constant, "{what}: Corners shows exactly with Constant radius");
            if !ran.borrow_mut().insert(p.to_string()) {
                return;
            }
            let mut copy = solidcraft_engine::Session::new((*h.app.session.doc).clone());
            if let Err(e) = copy.execute("solid.fillet", &p) {
                assert!(!refused_for_options(&e.to_string()), "{what}: {p} refused for its options: {e}");
            }
        };
        for (label, _) in FILLET_TYPES {
            for (fit, _) in FILLET_FITS {
                for corner_first in [false, true] {
                    let mut h = fillet_harness();
                    set_edges(&mut h, 3);
                    let what = format!("{label}, {fit}, corner first: {corner_first}");
                    if corner_first {
                        choose(&mut h, "ui.corners", "Curvature (G2)");
                        check(&h, &what);
                        choose(&mut h, "ui.fillet_fit", fit);
                        if fit != "ui.fillet_fit_exact" {
                            assert!(parameters(&h).get("corner").is_none(), "{what}: the active fit excludes the stored corner treatment");
                        }
                    } else {
                        choose(&mut h, "ui.fillet_fit", fit);
                        check(&h, &what);
                        if fit == "ui.fillet_fit_exact" {
                            choose(&mut h, "ui.corners", "Curvature (G2)");
                            assert_eq!(parameters(&h)["corner"], "g2");
                        } else {
                            assert!(parameters(&h).get("corner").is_none(), "{what}: corners are inactive with a fitted radius");
                        }
                    }
                    check(&h, &what);
                    choose_type(&mut h, label);
                    check(&h, &what);
                }
            }
        }
    }

    /// Keep Edges is live for a constant round of the radius asked and greyed for the fillets that
    /// roll past whatever it says (#30612): variable, chord-width, curvature, spline and two
    /// distances, and a reduced or tapered radius.
    #[test]
    fn keep_edges_is_live_only_where_it_has_an_effect() {
        let with = |pairs: &[(&str, &str)]| {
            let mut extra = serde_json::Map::new();
            for (k, v) in pairs {
                extra.insert((*k).into(), json!(v));
            }
            keep_edges_applies(&extra)
        };
        assert!(with(&[]));
        assert!(with(&[("type", "constant"), ("fit", "exact")]));
        for t in ["variable", "chord", "curvature", "spline", "two_distance"] {
            assert!(!with(&[("type", t)]), "{t}");
        }
        for fit in ["reduce", "taper"] {
            assert!(!with(&[("fit", fit)]), "{fit}");
        }
    }

    #[test]
    fn keep_edges_toggle_uses_the_keep_edges_catalog_label() {
        crate::i18n::install();
        let mut h = fillet_harness();
        {
            let _german = solidcraft_ui_text::scope("de");
            h.app.preferences.language = "de".into();
            scenario::clear_handles();
            h.frames(3);
            assert!(scenario::handle_at("dialog:checkbox:Kanten beibehalten").is_some());
            assert!(scenario::handle_at("dialog:checkbox:Keep Edges").is_none());
        }
        h.app.preferences.language = "en".into();
        scenario::clear_handles();
        h.frames(3);
        assert!(scenario::handle_at("dialog:checkbox:Keep edges").is_some());
    }

    /// Owner, 2026-12-17: "when you do something then change the mode, it resets the value and
    /// changes it from radius to equivalent radius". Every type switch keeps the size typed, and
    /// the options of the type left stay out of the command.
    #[test]
    fn fillet_type_switches_keep_the_typed_size_and_hide_inactive_options() {
        let mut extra = serde_json::Map::new();
        extra.insert("corner".into(), json!("g2"));
        assert!(fillet_option_applies(&extra, "corner"));
        for index in [FILLET_CURVATURE, 1, 2, 4, 5, FILLET_CONSTANT] {
            choose_fillet_type(&mut extra, index, "wall_thickness");
            assert_eq!(fillet_type(&extra), index);
            assert_eq!(fillet_option_applies(&extra, "corner"), index == FILLET_CONSTANT, "{index}");
        }
        assert!(extra.keys().all(|k| !k.contains("draft")), "no size kept aside per type: {extra:?}");
    }

    /// Scale Uniform <-> Per axis keeps the factor while it is one factor for all three axes.
    #[test]
    fn a_scale_type_switch_keeps_the_factor_typed() {
        let scale = |factor: &str, per_axis: bool, [x, y, z]: [&str; 3]| Kind::Scale {
            factor: factor.into(),
            per_axis,
            factor_x: x.into(),
            factor_y: y.into(),
            factor_z: z.into(),
        };
        let factors = |kind: &Kind| match kind {
            Kind::Scale { factor, factor_x, factor_y, factor_z, .. } => [factor, factor_x, factor_y, factor_z].map(String::clone),
            _ => Default::default(),
        };
        let mut kind = scale("2.5", true, ["1", "1", "1"]);
        scale_type_switched(&mut kind, false);
        assert_eq!(factors(&kind), ["2.5", "2.5", "2.5", "2.5"], "Uniform -> Per axis");
        let mut kind = scale("2.5", false, ["2.5", "4", "2.5"]);
        scale_type_switched(&mut kind, true);
        assert_eq!(factors(&kind)[0], "2.5", "uneven axes give no uniform factor");
        let mut kind = scale("3", true, ["2.5", "2.5", "2.5"]);
        scale_type_switched(&mut kind, true);
        assert_eq!(factors(&kind), ["3", "2.5", "2.5", "2.5"], "no switch, nothing moves");
        let mut kind = scale("3", false, ["0.5", "0.5", "0.5"]);
        scale_type_switched(&mut kind, true);
        assert_eq!(factors(&kind)[0], "0.5", "Per axis -> Uniform");
    }

    /// Variable and Spline both end at an End Radius: the one typed goes with a switch either
    /// way, and one never typed leaves the other type's own.
    #[test]
    fn a_typed_end_radius_goes_between_variable_and_spline() {
        let mut extra = serde_json::Map::new();
        choose_fillet_type(&mut extra, 2, "3 mm");
        assert_eq!(extra["radius2"], json!("1 mm"));
        choose_fillet_type(&mut extra, 4, "3 mm");
        assert_eq!(extra["radii"], json!(["3 mm", "3 mm", "3 mm", "3 mm"]), "an untyped end is not carried");
        extra.insert("radii".into(), json!(["3 mm", "3 mm", "3 mm", "6 mm"]));
        choose_fillet_type(&mut extra, 2, "3 mm");
        assert_eq!(extra["radius2"], json!("6 mm"), "Spline -> Variable");
        extra.insert("radius2".into(), json!("7 mm"));
        choose_fillet_type(&mut extra, 0, "3 mm");
        choose_fillet_type(&mut extra, 4, "3 mm");
        assert_eq!(extra["radii"], json!(["3 mm", "3 mm", "3 mm", "6 mm"]), "through Constant: nothing typed on the way");
        choose_fillet_type(&mut extra, 2, "3 mm");
        choose_fillet_type(&mut extra, 4, "3 mm");
        assert_eq!(extra["radii"], json!(["3 mm", "3 mm", "3 mm", "6 mm"]));
        extra.insert("radius2".into(), json!("8 mm"));
        choose_fillet_type(&mut extra, 4, "3 mm");
        assert_eq!(extra["radii"], json!(["3 mm", "3 mm", "3 mm", "6 mm"]), "same type: no switch");
        choose_fillet_type(&mut extra, 2, "3 mm");
        assert_eq!(extra["radius2"], json!("6 mm"));
    }

    /// The radius typed stays in the field, labelled Radius, at Curvature (G2) and back, and
    /// through every other type; the command gets it as typed.
    #[test]
    fn a_typed_radius_survives_every_type_and_continuity_switch() {
        for label in FILLET_TYPES.map(|(label, _)| label) {
            let mut h = fillet_harness();
            h.step(&json!({"click":{"handle":"dialog:Radius"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text":"3.5 mm"})).unwrap();
            h.frames(2);
            choose_type(&mut h, label);
            let p = parameters(&h);
            let size = if label == FILLET_TYPES[5].0 { &p["distance"] } else { &p["radius"] };
            assert_eq!(size, &json!("3.5 mm"), "{label}: {p}");
            assert!(scenario::handle_at("dialog:Equivalent Radius").is_none(), "{label}");
            choose_type(&mut h, FILLET_TYPES[FILLET_CONSTANT].0);
            assert_eq!(parameters(&h)["radius"], json!("3.5 mm"), "back from {label}");
        }
    }

    /// The three edges of the sample's corner at (10, 0, 5): top front, top right and upright.
    fn corner_edges(h: &Harness, count: usize) -> Vec<Sel> {
        [Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(10.0, 0.0, 2.5)]
            .into_iter()
            .take(count)
            .map(|p| edge_sel(&h.app.session, p).unwrap())
            .collect()
    }

    fn set_edges(h: &mut Harness, count: usize) {
        let edges = corner_edges(h, count);
        h.app.dialog.as_mut().unwrap().inputs.first_mut().unwrap().items = edges;
        h.frames(3);
    }

    /// #35866: a Chamfer whose picks stand for more edges than one feature takes (the faces of a
    /// plate with very many slots) says so before OK, the count and the limit in the words, and OK
    /// waits; one point more than the limit (4096 since #35335) along one edge reaches the same
    /// refusal cheaply.
    #[test]
    fn a_chamfer_of_more_edges_than_one_feature_takes_says_how_many_before_ok() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        let Some(Sel::Edge { body, index, .. }) = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)) else { panic!("no edge") };
        h.app.session.selection = vec![Sel::Edge { body: body.clone(), index, point: Vec3::new(5.0, 0.0, 5.0) }];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(4);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Fillet { chamfer: true, .. })), "the Chamfer window");
        let limit = solidcraft_engine::schema::MAX_EDGE_PICKS;
        let picks: Vec<Sel> = (0..=limit)
            .map(|i| Sel::Edge { body: body.clone(), index, point: Vec3::new(0.005 + 9.99 * i as f64 / limit as f64, 0.0, 5.0) })
            .collect();
        h.app.dialog.as_mut().unwrap().inputs.first_mut().unwrap().items = picks;
        h.frames(3);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the preview did not finish");
            h.frames(1);
        }
        h.frames(2);
        let shown = h.app.dialog.as_ref().and_then(|d| d.error.clone()).or_else(|| h.app.preview.error.clone()).unwrap_or_default();
        assert!(shown.contains("4097 edges") && shown.contains("at most 4096"), "the count and the limit before OK: {shown:?}");
        assert!(!h.app.viewport.corner_ok, "OK waits for fewer edges");
    }

    /// Corners shows only once three rounded edges meet at a corner; Curvature (a smooth patch) writes
    /// `corner: g2`, its Setback (untouched: the command's 1.5 × radius) goes to that corner as
    /// `setbacks`, and Tangent (a rolling ball) writes neither.
    #[test]
    fn corners_row_follows_the_selection_and_maps_to_corner_and_setbacks() {
        let mut h = fillet_harness();
        for count in [1, 2] {
            set_edges(&mut h, count);
            assert!(scenario::handle_at("dialog:ui.corners").is_none(), "{count} edges: no corner where three rounded edges meet");
        }
        set_edges(&mut h, 3);
        let corners = fillet_corners(&h.app.session, &h.app.dialog.as_ref().unwrap().inputs[0].items);
        assert_eq!(corners.len(), 1, "{corners:?}");
        assert!(corners[0].dist(Vec3::new(10.0, 0.0, 5.0)) < 1e-6, "{corners:?}");
        assert!(scenario::handle_at("dialog:ui.corners").is_some(), "three rounded edges meet at (10, 0, 5)");
        assert!(scenario::handle_at("dialog:ui.fillet_setback").is_none(), "Setback goes with a smooth patch");
        assert!(parameters(&h).get("corner").is_none(), "Ball is the default and writes nothing");
        choose(&mut h, "ui.corners", "Curvature (G2)");
        let p = parameters(&h);
        assert_eq!(p["corner"], json!("g2"));
        assert!(p.get("setbacks").is_none(), "an empty Setback leaves the command's default: {p}");
        assert!(scenario::handle_at("dialog:ui.fillet_setback").is_some());
        if let Some(Dialog { kind: Kind::Fillet { setback, .. }, .. }) = h.app.dialog.as_mut() {
            *setback = Some("3 mm".into());
        }
        assert_eq!(parameters(&h)["setbacks"], json!([{"vertex": [10.0, 0.0, 5.0], "distance": "3 mm"}]));
        choose(&mut h, "ui.corners", "Tangent (G1)");
        let p = parameters(&h);
        assert!(p.get("corner").is_none() && p.get("setbacks").is_none(), "{p}");
        assert!(scenario::handle_at("dialog:ui.fillet_setback").is_none());
        // Other types omit the patch from the command and hide its controls.
        choose(&mut h, "ui.corners", "Curvature (G2)");
        choose(&mut h, "Type", "Chord length");
        let p = parameters(&h);
        assert!(p.get("corner").is_none() && p.get("setbacks").is_none(), "{p}");
        assert!(scenario::handle_at("dialog:ui.corners").is_none());
    }

    /// Corner style (with tangent corners): Auto, the default, writes nothing; Setback and Rolling
    /// ball write `corner: setback` and `corner: rolling_ball`; Curvature replaces it with the G2
    /// patch and hides it, and Tangent brings it back at Auto.
    #[test]
    fn corner_style_row_maps_to_corner() {
        let mut h = fillet_harness();
        set_edges(&mut h, 3);
        assert!(scenario::handle_at("dialog:ui.fillet_corner_style").is_some());
        assert!(parameters(&h).get("corner").is_none());
        choose(&mut h, "ui.fillet_corner_style", "ui.fillet_corner_style_setback");
        assert_eq!(parameters(&h)["corner"], json!("setback"));
        choose(&mut h, "ui.fillet_corner_style", "ui.fillet_corner_style_rolling_ball");
        assert_eq!(parameters(&h)["corner"], json!("rolling_ball"));
        assert!(parameters(&h).get("setbacks").is_none(), "Setback distance goes with the G2 patch");
        choose(&mut h, "ui.fillet_corner_style", "ui.fillet_corner_style_auto");
        assert!(parameters(&h).get("corner").is_none());
        choose(&mut h, "ui.corners", "Curvature (G2)");
        assert_eq!(parameters(&h)["corner"], json!("g2"));
        assert!(scenario::handle_at("dialog:ui.fillet_corner_style").is_none());
        choose(&mut h, "ui.corners", "Tangent (G1)");
        assert!(parameters(&h).get("corner").is_none());
        assert!(scenario::handle_at("dialog:ui.fillet_corner_style").is_some());
    }

    /// #14244: a chamfer's Corners row shows once three chamfered edges meet at a corner. Chamfer
    /// sends `corner: chamfer` and Mitre, the default, nothing; a chamfer of two distances greys
    /// the row and sends none, keeping the choice for when it is equal again; editing a chamfer
    /// keeps its corner.
    #[test]
    fn a_chamfers_corners_row_maps_to_corner() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        let edge = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)).unwrap();
        h.app.session.selection = vec![edge];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(4);
        let chamfer = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            assert_eq!(commands.first().unwrap().0, "solid.chamfer");
            commands.first().unwrap().1.clone()
        };
        let set_type = |h: &mut Harness, to: usize| {
            if let Some(Dialog { kind: Kind::Fillet { ctype, .. }, .. }) = h.app.dialog.as_mut() {
                *ctype = to;
            }
            h.frames(2);
        };
        for count in [1, 2] {
            set_edges(&mut h, count);
            assert!(scenario::handle_at("dialog:ui.corners").is_none(), "{count} edges: no corner where three chamfered edges meet");
        }
        set_edges(&mut h, 3);
        assert!(scenario::handle_at("dialog:ui.corners").is_some(), "three chamfered edges meet at (10, 0, 5)");
        assert!(chamfer(&h).get("corner").is_none(), "Mitre is the default and writes nothing");
        choose(&mut h, "ui.corners", "ui.chamfer_corner_chamfer");
        assert_eq!(chamfer(&h)["corner"], json!("chamfer"));
        set_type(&mut h, 1);
        let p = chamfer(&h);
        assert!(p.get("corner").is_none() && p.get("distance2").is_some(), "two distances are mitred: {p}");
        assert_eq!(h.app.dialog.as_ref().unwrap().extra["corner"], "chamfer", "the choice is kept");
        set_type(&mut h, 0);
        assert_eq!(chamfer(&h)["corner"], json!("chamfer"), "equal again, it is sent again");
        choose(&mut h, "ui.corners", "ui.chamfer_corner_mitre");
        assert!(chamfer(&h).get("corner").is_none());
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        // Editing keeps the chamfer's own corner.
        let edges: Vec<[f64; 3]> = vec![[5.0, 0.0, 5.0], [10.0, 5.0, 5.0], [10.0, 0.0, 2.5]];
        for (corner, sent) in [(None, None), (Some("chamfer"), Some("chamfer"))] {
            let mut p = json!({"edges": edges, "distance": "1", "tangent_chain": false});
            if let Some(c) = corner {
                p["corner"] = json!(c);
            }
            h.app.run("solid.chamfer", p).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(saved);
            h.frames(4);
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let (cmd, p) = commands.first().unwrap();
            assert_eq!((cmd.as_str(), &p["command"]), ("timeline.redefine", &json!("solid.chamfer")), "{p}");
            assert_eq!(p["params"].get("corner").and_then(Value::as_str), sent, "{corner:?}: {p}");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
            h.app.run("timeline.delete", json!({"features": [saved]})).unwrap();
        }
    }

    /// Decision 168: a chamfer's One Plane row shows once two edges are picked, off for a new chamfer, which
    /// sends nothing; ticked it sends `one_plane: true`. Editing sends the chamfer's own choice, so an
    /// edit never changes it, and unticking it there sends `false`.
    #[test]
    fn a_chamfers_one_plane_row_maps_to_one_plane() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        sample(&mut h);
        let edge = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)).unwrap();
        h.app.session.selection = vec![edge];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(4);
        let sent = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let p = commands.first().unwrap().1.clone();
            p.get("params").unwrap_or(&p).get("one_plane").cloned()
        };
        set_edges(&mut h, 1);
        assert!(scenario::handle_at("dialog:ui.chamfer_one_plane").is_none(), "one edge has no other to meet");
        set_edges(&mut h, 2);
        assert!(scenario::handle_at("dialog:ui.chamfer_one_plane").is_some());
        assert_eq!(sent(&h), None, "off for a new chamfer");
        h.step(&json!({"widget":"ui.chamfer_one_plane"})).unwrap();
        h.frames(2);
        assert_eq!(sent(&h), Some(json!(true)));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        for one_plane in [false, true] {
            let edges = [[5.0, 0.0, 5.0], [10.0, 5.0, 5.0]];
            h.app.run("solid.chamfer", json!({"edges": edges, "distance": "1", "one_plane": one_plane})).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(saved);
            h.frames(4);
            assert_eq!(sent(&h), Some(json!(one_plane)));
            h.step(&json!({"widget":"ui.chamfer_one_plane"})).unwrap();
            h.frames(2);
            assert_eq!(sent(&h), Some(json!(!one_plane)));
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
            h.app.run("timeline.delete", json!({"features": [saved]})).unwrap();
        }
    }

    /// Editing a chamfer sends its own `overflow` back, so an edit never changes whether it keeps
    /// the far edge of a face it is bigger than (#36390); a new chamfer sends none.
    #[test]
    fn editing_a_chamfer_keeps_its_overflow() {
        let mut h = Harness::new();
        sample(&mut h);
        let edge = edge_sel(&h.app.session, Vec3::new(5.0, 0.0, 5.0)).unwrap();
        h.app.session.selection = vec![edge];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(4);
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(commands.first().unwrap().1.get("overflow").is_none(), "{commands:?}");
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        for overflow in ["keep_edges", "roll_past"] {
            h.app.run("solid.chamfer", json!({"edges": [[5.0, 0.0, 5.0]], "distance": "1", "overflow": overflow})).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(saved);
            h.frames(4);
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let (cmd, p) = commands.first().unwrap();
            assert_eq!((cmd.as_str(), &p["command"]), ("timeline.redefine", &json!("solid.chamfer")), "{p}");
            assert_eq!(p["params"]["overflow"], json!(overflow), "{p}");
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
            h.app.run("timeline.delete", json!({"features": [saved]})).unwrap();
        }
    }

    /// Decision 214: Keep Edges is live for several edges too. Editing a fillet from before that sends no
    /// `overflow`, so OK alone leaves it marked; its toggle shows on, and off and on again asks for today's
    /// rule.
    #[test]
    fn a_fillet_of_several_edges_can_keep_edges_and_an_older_one_only_when_asked() {
        let mut h = fillet_harness();
        let sent = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let p = commands.first().unwrap().1.clone();
            p.get("params").unwrap_or(&p).get("overflow").cloned()
        };
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        h.app.run("solid.fillet", json!({"edges": [[5.0, 0.0, 5.0], [5.0, 10.0, 5.0]], "radius": "1"})).unwrap();
        let saved = h.app.session.doc.features.last().unwrap().id;
        let mark = |h: &Harness| super::keeps_alone(&h.app.session.doc.features.last().unwrap().kind);
        assert!(!mark(&h));
        // as a design saved before reads
        let f = h.app.session.doc_mut().features.last_mut().unwrap();
        let FeatureKind::Fillet { keeps_alone, .. } = &mut f.kind else { panic!("{f:?}") };
        *keeps_alone = true;
        h.app.edit_feature(saved);
        h.frames(4);
        assert_eq!(sent(&h), None);
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(4);
        assert!(mark(&h), "OK alone keeps the mark");
        h.app.edit_feature(saved);
        h.frames(4);
        for word in ["roll_past", "keep_edges"] {
            h.step(&json!({"widget":"Keep edges"})).unwrap();
            h.frames(2);
            assert_eq!(sent(&h), Some(json!(word)));
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(4);
        assert!(!mark(&h), "chosen afresh");
    }

    /// Decision 182: a fillet's Round's End row sends nothing for a new fillet, whose rounds end on the tangent
    /// plane, and the word of the choice made. Editing sends the fillet's own choice, so an edit never
    /// changes it. A fillet saved before the choice has none: it sends nothing, and OK alone leaves it so.
    #[test]
    fn a_fillets_curved_end_row_maps_to_curved_end() {
        let mut h = fillet_harness();
        set_edges(&mut h, 1);
        let sent = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let p = commands.first().unwrap().1.clone();
            p.get("params").unwrap_or(&p).get("curved_end").cloned()
        };
        assert_eq!(sent(&h), None);
        choose(&mut h, "ui.fillet_curved_end", "ui.fillet_curved_end_follow");
        assert_eq!(sent(&h), Some(json!("follow")));
        choose(&mut h, "ui.fillet_curved_end", "ui.fillet_curved_end_tangent");
        assert_eq!(sent(&h), Some(json!("tangent")));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        for word in [Some("tangent"), Some("follow"), None] {
            h.app.run("solid.fillet", json!({"edges": [[5.0, 0.0, 5.0]], "radius": "1", "curved_end": word})).unwrap();
            let saved = h.app.session.doc.features.last().unwrap().id;
            if word.is_none() {
                // as a design saved before the choice reads
                let f = h.app.session.doc_mut().features.last_mut().unwrap();
                let FeatureKind::Fillet { curved_end, .. } = &mut f.kind else { panic!("{f:?}") };
                *curved_end = solidcraft_engine::doc::FilletEnd::missing();
            }
            h.app.edit_feature(saved);
            h.frames(4);
            assert_eq!(sent(&h), word.map(|word| json!(word)));
            if word.is_none() {
                h.step(&json!({"widget":"OK"})).unwrap();
                h.frames(4);
                let kept = |h: &Harness| match &h.app.session.doc.feature(saved).unwrap().kind {
                    FeatureKind::Fillet { curved_end, .. } => curved_end.word(),
                    other => panic!("{other:?}"),
                };
                assert_eq!(kept(&h), None, "OK alone writes no choice");
                h.app.edit_feature(saved);
                h.frames(4);
                // the row shows Follow the Face, so Tangent is a change, and picking either writes it
                choose(&mut h, "ui.fillet_curved_end", "ui.fillet_curved_end_tangent");
                assert_eq!(sent(&h), Some(json!("tangent")));
                choose(&mut h, "ui.fillet_curved_end", "ui.fillet_curved_end_follow");
                assert_eq!(sent(&h), Some(json!("follow")));
            }
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
            h.app.run("timeline.delete", json!({"features": [saved]})).unwrap();
        }
    }

    /// Decision 206: a chamfer's Ends row is there only where the preview found an end that has a choice,
    /// its words go to the command, one end can have its own, and editing sends the saved ones back.
    #[test]
    fn a_fillets_ends_row_shows_where_an_end_has_a_choice() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        // sides at x 0 and 20 that turn in by about 5 degrees past y 5 and y 15
        let m = 0.4375;
        let outline = [[m, 0.0], [20.0 - m, 0.0], [20.0, 5.0], [20.0, 15.0], [20.0 - m, 20.0], [m, 20.0], [0.0, 15.0], [0.0, 5.0], [m, 0.0]];
        h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
        h.app.run("sketch.line", json!({"points": outline})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "B"})).unwrap();
        let sent = |h: &Harness| {
            let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let p = commands.first().unwrap().1.clone();
            let p = p.get("params").unwrap_or(&p).clone();
            (p.get("ends").cloned(), p.get("end_styles").cloned())
        };
        let row = |h: &mut Harness| h.step(&json!({"click":{"handle":"dialog:ui.blend_ends"}})).is_ok();
        // an upright edge ends with the part at both ends: no choice, no row
        h.app.session.selection = vec![edge_sel(&h.app.session, Vec3::new(0.0, 5.0, 10.0)).unwrap()];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        h.frames(8);
        assert_eq!(h.app.preview.blend_ends.as_ref().map(Vec::len), Some(0), "{:?}", h.app.preview.error);
        assert!(!row(&mut h), "no end has a choice");
        assert_eq!(sent(&h), (None, None));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);

        h.app.session.selection = vec![edge_sel(&h.app.session, Vec3::new(0.0, 10.0, 20.0)).unwrap()];
        h.step(&json!({"start":"solid.chamfer"})).unwrap();
        if let Some(Dialog { kind: Kind::Fillet { chain, .. }, .. }) = h.app.dialog.as_mut() {
            *chain = false;
        }
        h.frames(8);
        assert_eq!(h.app.preview.blend_ends.as_ref().map(Vec::len), Some(2), "{:?}", h.app.preview.error);
        choose(&mut h, "ui.blend_ends", "ui.blend_end_run_on");
        assert_eq!(sent(&h), (Some(json!("run_on")), None));
        choose(&mut h, "ui.blend_ends", "ui.blend_end_stop");
        assert_eq!(sent(&h), (Some(json!("square")), None));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);

        let one = json!([{"vertex": [0.0, 15.0, 20.0], "end": "run_on"}]);
        h.app
            .run("solid.chamfer", json!({"edges": [[0, 10, 20]], "distance": "2", "tangent_chain": false, "ends": "square", "end_styles": one}))
            .unwrap();
        let saved = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(saved);
        h.frames(4);
        assert_eq!(sent(&h), (Some(json!("square")), Some(one)));
        h.step(&json!({"widget":"Cancel"})).unwrap();

        // At a step to a wider part there is no choice now (scx PF12622): the window still shows what is saved.
        h.app.run("solid.box", json!({"corner": [50, 0, 0], "length": 20, "width": 10, "height": 20, "body_name": "Step"})).unwrap();
        h.app
            .run("solid.box", json!({"corner": [45, 10, 0], "length": 30, "width": 10, "height": 20, "operation": "join", "targets": ["Step"]}))
            .unwrap();
        let one = json!([{"vertex": [50.0, 10.0, 20.0], "end": "run_on"}]);
        for (ends, styles) in [(Some(json!("run_on")), None), (Some(json!("square")), Some(one))] {
            let mut p = json!({"edges": [[50, 5, 20]], "distance": "2", "tangent_chain": false, "ends": ends});
            if let Some(styles) = &styles {
                p["end_styles"] = styles.clone();
            }
            h.app.run("solid.chamfer", p).unwrap();
            let id = h.app.session.doc.features.last().unwrap().id;
            h.app.edit_feature(id);
            h.frames(4);
            let tree = h.output.accesskit_update.as_ref().unwrap();
            let shown = tree.nodes.iter().any(|(_, n)| [n.label(), n.value()].into_iter().flatten().any(|t| t.contains("own setting (Run On)")));
            assert_eq!(shown, styles.is_some(), "the end's own setting");
            assert!(row(&mut h), "the row for all ends");
            h.step(&json!({"key":"Escape"})).unwrap();
            assert_eq!(sent(&h), (ends, styles));
            h.step(&json!({"widget":"Cancel"})).unwrap();
            h.frames(2);
            h.app.run("timeline.delete", json!({"features": [id]})).unwrap();
        }
    }

    /// Decision 216: the row says Stop or Run On, whichever is built, and Automatic only where neither says it:
    /// where nothing was chosen and the ends differ, or one has a shape of its own.
    #[test]
    fn a_blend_ends_row_says_what_is_built_there() {
        use solidcraft_engine::doc::BlendEnd;
        use solidcraft_engine::kernel::{EndStyle, OfferedEnd};
        let end = |at_wall, before| OfferedEnd { at: Vec3::ZERO, along: Vec3::new(0.0, 1.0, 0.0), at_wall, before };
        // an opening that widens behind the wall, at a size that doesn't fit on its front
        let widens = end(true, Some(EndStyle::RunOn));
        // beside a rounded upright edge, beside a straight side turned in, and beside a bent face
        let (round, straight, bent) = (end(false, Some(EndStyle::RunOn)), end(false, Some(EndStyle::Square)), end(false, None));
        let (stop, on, neither) = (Some(0), Some(1), None);
        for (ends, new, before) in [
            (vec![widens], stop, on),
            (vec![round], on, on),
            (vec![widens, straight], stop, neither),
            (vec![widens, round], neither, on),
            (vec![bent], neither, neither),
            (vec![], stop, neither),
        ] {
            assert_eq!(blend_end_shown(BlendEnd::StopAtWall, &ends), new, "{ends:?}");
            assert_eq!(blend_end_shown(BlendEnd::AsBefore, &ends), before, "{ends:?}");
            assert_eq!(blend_end_shown(BlendEnd::Square, &ends), stop, "{ends:?}");
            assert_eq!(blend_end_shown(BlendEnd::RunOn, &ends), on, "{ends:?}");
        }
    }

    /// Decision 216: where an opening widens behind the wall that ends the edge, a new chamfer's row says Stop
    /// without anyone choosing it, a size typed asks again, and a plain opening has no row.
    #[test]
    fn a_new_chamfers_ends_row_says_stop_over_an_opening_that_widens() {
        for widens in [true, false] {
            let mut h = Harness::new();
            h.call("ui.resize", json!({"width":1400,"height":1000}));
            let far = if widens { 20 } else { 15 };
            let outline = [[-1, -15], [4, -15], [4, far], [1, far], [1, 15], [-1, 15], [-1, -15]];
            h.app.run("solid.box", json!({"corner": [0, -80, -15], "length": 3, "width": 160, "height": 60, "body_name": "B"})).unwrap();
            h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
            let outline: Vec<_> = if widens { outline.to_vec() } else { vec![[-1, -15], [4, -15], [4, 15], [-1, 15], [-1, -15]] };
            h.app.run("sketch.line", json!({"points": outline})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            h.app.run("solid.extrude", json!({"sketch": "S", "distance": 30, "operation": "cut"})).unwrap();
            h.app.session.selection = vec![edge_sel(&h.app.session, Vec3::new(0.0, 0.0, 30.0)).unwrap()];
            h.step(&json!({"start":"solid.chamfer"})).unwrap();
            for size in ["2.5", "3.1"] {
                if let Some(Dialog { kind: Kind::Fillet { radius, .. }, .. }) = h.app.dialog.as_mut() {
                    *radius = size.into();
                }
                h.frames(8);
                // the preview is made on a thread of its own
                for _ in 0..500 {
                    if h.app.preview.blend_ends.is_some() || h.app.preview.error.is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    h.frames(1);
                }
                let ends = h.app.preview.blend_ends.clone().unwrap_or_default();
                assert_eq!(ends.len(), usize::from(widens), "{size}: {:?}", h.app.preview.error);
                if let [end] = &ends[..] {
                    assert!(end.at_wall && end.at.dist(Vec3::new(0.0, 15.0, 30.0)) < 1e-6, "{end:?}");
                    // the rule before stopped where it fits on the front alone
                    let before = if size == "2.5" { solidcraft_engine::kernel::EndStyle::Square } else { solidcraft_engine::kernel::EndStyle::RunOn };
                    assert_eq!(end.before, Some(before), "{size}");
                }
                assert_eq!(h.step(&json!({"click":{"handle":"dialog:ui.blend_ends"}})).is_ok(), widens, "{size}");
                if widens {
                    h.step(&json!({"key":"Escape"})).unwrap();
                    assert_eq!(blend_end_shown(solidcraft_engine::doc::BlendEnd::NEW, &ends), Some(0));
                }
            }
        }
    }

    /// Setback shows the command's default as an editable length that follows the radius until
    /// one is typed (and sends none), keeps a typed one through radius changes, and flags one at
    /// or below the least setback the kernel takes there (the radius, at this square corner)
    /// before OK; a setback past it builds.
    #[test]
    fn setback_shows_its_default_keeps_a_typed_value_and_flags_one_too_small() {
        let mut h = fillet_harness();
        set_edges(&mut h, 3);
        choose(&mut h, "ui.corners", "Curvature (G2)");
        let radius = |h: &mut Harness, r: &str| {
            if let Some(Dialog { kind: Kind::Fillet { radius, .. }, .. }) = h.app.dialog.as_mut() {
                *radius = r.into();
            }
            h.frames(3);
        };
        let shown = |h: &Harness| {
            let tree = h.output.accesskit_update.as_ref().unwrap();
            let label = solidcraft_ui_text::tr_label("ui.fillet_setback");
            tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).and_then(|(_, n)| n.value()).unwrap_or_default().to_string()
        };
        let typed = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
            Kind::Fillet { setback, .. } => setback.clone(),
            other => panic!("{other:?}"),
        };
        let flagged = || scenario::rect_of("dialog:caption:ui.fillet_setback").is_some();
        let type_setback = |h: &mut Harness, text: &str| {
            h.step(&json!({"click":{"handle":"dialog:ui.fillet_setback"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text": text})).unwrap();
            h.frames(3);
        };
        radius(&mut h, "2 mm");
        assert_eq!((shown(&h), typed(&h)), ("3 mm".to_string(), None), "the default, 1.5 × the radius, as a length");
        assert!(!flagged() && parameters(&h).get("setbacks").is_none(), "an untouched default sends none");
        radius(&mut h, "3 mm");
        assert_eq!(shown(&h), "4.5 mm", "untouched, it follows the radius");
        radius(&mut h, "2 mm");
        type_setback(&mut h, "1.5 mm");
        assert_eq!(typed(&h).as_deref(), Some("1.5 mm"));
        radius(&mut h, "2.5 mm");
        assert_eq!(shown(&h), "1.5 mm", "typed, it stays as typed");
        radius(&mut h, "2 mm");
        assert!(flagged(), "1.5 mm is not past the least, the 2 mm radius");
        let mut copy = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        let refused = copy.execute("solid.fillet", &parameters(&h)).unwrap_err().to_string();
        assert!(refused.contains("setback must be more than 2 mm"), "the kernel refuses what the field flags: {refused}");
        assert_eq!(
            crate::dialogs::fillet_plain_error(&refused, true),
            Some(crate::dialogs::FilletRefusal::InField),
            "the field says it, not again under the dialog"
        );
        let least = crate::dialogs::fillet_least_setback(
            &h.ctx,
            &h.app.session,
            &h.app.dialog.as_ref().unwrap().inputs[0].items,
            &[Vec3::new(10.0, 0.0, 5.0)],
            2.0,
        );
        assert!(least.is_some_and(|l| (l - 2.0).abs() < 1e-9), "{least:?}");
        assert_eq!(crate::length_input::shown(&h.app.session.doc, least.unwrap()), "2 mm", "the message's least");
        type_setback(&mut h, "2 mm");
        assert!(flagged(), "the least itself is refused too");
        type_setback(&mut h, "3 mm");
        assert!(!flagged(), "past the least");
        let p = parameters(&h);
        assert_eq!(p["setbacks"], json!([{"vertex": [10.0, 0.0, 5.0], "distance": "3 mm"}]));
        let mut copy = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        copy.execute("solid.fillet", &p).unwrap();
        let st = crate::open_meshing::session_world(&copy);
        assert!(st.bodies.iter().all(|b| b.body.validity().is_empty()), "a 3 mm setback on 2 mm rounds builds");
    }

    /// The fillet's continuity choices are the shared continuity picker: the round's Continuity and
    /// the Corners rows name each level by its word and then its code ("Curvature (G2)", owner's
    /// decision of 2026-12-06), and the Type row lists the section types only. Every section open,
    /// the corner row shown.
    #[test]
    fn fillet_continuity_rows_name_the_level_then_its_code() {
        crate::i18n::install();
        let shown_types: Vec<&str> = FILLET_SHOWN_TYPES.iter().map(|k| fillet_choices().nth(*k).unwrap().0).collect();
        assert!(!shown_types.contains(&FILLET_TYPES[FILLET_CURVATURE].0), "{shown_types:?}");
        // solidcore's levels (the default kernel): the round's and the corners' alike.
        assert_eq!(fillet_levels(1).labels(), &["Tangent (G1)", "Curvature (G2)"]);
        assert_eq!(fillet_corner_levels(1).labels(), &["Tangent (G1)", "Curvature (G2)"]);
        for (g, tip) in FILLET_CORNERS {
            assert!(solidcraft_ui_text::tr_by_id(tip).contains(g.code()), "the hover text keeps the code: {tip}");
        }
        let tip = fillet_corner_tip(fillet_corner_levels(1));
        assert!(tip.contains("rolling") && tip.contains("1.5") && tip.contains("Setback"), "what each corner builds: {tip}");
        let mut h = fillet_harness();
        set_edges(&mut h, 3);
        choose(&mut h, "ui.corners", "Curvature (G2)");
        h.frames(3);
        assert!(scenario::handle_at("dialog:ui.fillet_setback").is_some() && scenario::handle_at("dialog:ui.fillet_fit").is_some());
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let labels: Vec<String> = tree.nodes.iter().flat_map(|(_, node)| [node.label(), node.value()]).flatten().map(str::to_string).collect();
        assert!(labels.iter().any(|l| l == "Curvature (G2)"), "{labels:?}");
        assert!(labels.iter().any(|l| l == "Tangent (G1)"), "the round's Continuity row: {labels:?}");
    }

    /// A smooth-patch fillet reopens with its corner and setback, and OK writes them as saved; a
    /// setback list the dialog cannot show as one distance is kept as it is.
    /// A setback too short for the kernel's corner fill (past the least the field flags) is refused by
    /// the kernel naming the smallest that builds; the dialog says it in plain words, that length
    /// in them.
    #[test]
    fn a_setback_too_short_for_the_corner_says_the_least_that_builds() {
        crate::i18n::install();
        let refused = format!(
            "invalid parameters for `solid.fillet`: the setback is too short for its corner: {}5.9620 mm (the corner's patch is convex only from there)",
            solidcraft_engine::kernel::SETBACK_AT_LEAST
        );
        match crate::dialogs::fillet_plain_error(&refused, true) {
            Some(crate::dialogs::FilletRefusal::Plain(plain)) => assert!(plain.contains("5.9620 mm"), "{plain}"),
            other => panic!("{other:?}"),
        }
        // A blend too large for its faces keeps its own words.
        assert_eq!(
            crate::dialogs::fillet_plain_error("the fillet is larger than the faces beside its edges allow", true),
            Some(crate::dialogs::FilletRefusal::Plain(solidcraft_ui_text::tr_by_id("ui.fillet_error_too_large").to_string()))
        );
        // One that no smaller radius builds either is not told to try a smaller radius: the kernel
        // tried them down to its least.
        let none = "too large: the fillet is larger than the faces beside its edges allow; no smaller radius builds either \
                    (down to 0.001 mm: too large: the fillet is larger than the faces beside its edges allow)";
        assert_eq!(
            crate::dialogs::fillet_plain_error(none, false),
            Some(crate::dialogs::FilletRefusal::Plain(solidcraft_ui_text::tr_by_id("ui.fillet_error_no_radius").to_string()))
        );
        // #28674: a corner the kernel refuses at any size (a convex and a concave round meeting at a
        // vertex, #10876) or a face that narrows to a point is not told to try another radius either.
        for any_size in [
            "invalid input: not supported yet: a convex and a concave round meeting at a vertex of four edges are not supported \
             unless one continues the other across a tangent seam: they lie on opposite sides of their faces there and have no \
             crossing to mitre on, at any size (#10876)",
            "body `Body1`: the operation failed: SMLib fillet: a face beside its edge narrows to a point at (-33.000, -13.000, \
             12.000), where the edge touches another edge of that face tangentially, so no blend of any size fits there",
        ] {
            assert_eq!(
                crate::dialogs::fillet_plain_error(any_size, false),
                Some(crate::dialogs::FilletRefusal::Plain(solidcraft_ui_text::tr_by_id("ui.fillet_error_no_radius").to_string())),
                "{any_size}"
            );
        }
        // The kernel's own words already name the point, so the dialog shows them as they are.
        let narrows = "invalid input: the fillet cannot be built: a face beside its edge narrows to a point at (-33.000, -13.000, \
                       12.000), where the edge touches another edge of that face tangentially, so no fillet of any size fits there";
        assert_eq!(crate::dialogs::fillet_plain_error(narrows, false), None);
        // Decision 38: each kind of the kernel's answer begins with its own words, and each is still
        // told as the kernel's: a refusal of the geometry in scx's words, a step scx does not build.
        let failed = Some(crate::dialogs::FilletRefusal::Plain(solidcraft_ui_text::tr_by_id("ui.fillet_error_failed").to_string()));
        for kernel in [
            "body `Body1`: refused: the fillet cannot be built on the faces beside its edge: the edge is a knife edge: no first \
             station can be seeded (trace_knife_edge)",
            "unported (adapter ScxRefuses): scx refuses the fillet (trace_roll_on): a chain of ask 0: the rail along the edge \
             crosses the boundary edge and rolls on onto the face: the roll-on piece is not built",
        ] {
            assert_eq!(crate::dialogs::fillet_plain_error(kernel, false), failed, "{kernel}");
        }
        assert_eq!(
            crate::dialogs::fillet_plain_error("too large: the fillet is larger than the faces beside its edges allow", false),
            Some(crate::dialogs::FilletRefusal::Plain(solidcraft_ui_text::tr_by_id("ui.fillet_error_too_large").to_string()))
        );
    }

    /// #10849: an oversized fillet refusal carrying the kernel's largest fitting size names that size
    /// in the Fillet dialog and offers a button to use it; clicking the button updates the radius
    /// field, clears the refusal, and applying the resulting command builds cleanly.
    ///
    /// Test change (sc-911 G1 [196], gate 947; decision 39 / rule B): the oversized fillet was the
    /// 14 x 6 x 10 bar's four uprights at 3.5 (fit 3). Rule B builds 3.5 there (each 6 mm end a
    /// pointed arch, `840 − 2 · 10 · crossing_corners(3.5, 6)` = 735.083930, asserted below with
    /// the Full check), so it names no fit. The dialog's flow is kept on a fillet still too large
    /// under rule B: the two floor edges of a slot 6 wide and 5 deep across a 30 x 30 x 10 block
    /// (x 12 to 18, z 5 up), whose concave rounds' balls rest on the floor and their own wall and
    /// must clear the other wall 6 away, so the fit is 3; at 3 the floor is a half round, adding
    /// `2 · 9 (1 − π/4)` of section along the slot's 30 mm. Planes and cylinders, integrated
    /// exactly: each volume to 1e-9.
    #[test]
    fn a_too_large_fillet_names_the_fit_size_and_asks_whether_to_use_it() {
        crate::i18n::install();
        assert_eq!(
            crate::dialogs::fillet_plain_error(
                "too large: the fillet is larger than the faces beside its edges allow; the largest radius that fits is 3 mm",
                false
            ),
            Some(crate::dialogs::FilletRefusal::FitSize { size_mm: 3.0 })
        );
        // At a narrow bump (#36318) the dialog says where it is and what helps, not a radius.
        let bump = "The flat side at (2.840, 0.000, 5.000) has a narrow bump, which is in the way. Straighten the spline that side was drawn with there, \
                    or leave that side out";
        assert_eq!(
            crate::dialogs::fillet_plain_error(
                &format!("not supported yet: the fillet is larger than the faces beside its edges allow. {bump}"),
                false
            ),
            Some(crate::dialogs::FilletRefusal::Plain(bump.to_string()))
        );
        // Beside it, a radius too large for the body says the size that fits, as on a plain side.
        assert_eq!(
            crate::dialogs::fillet_plain_error(
                "not supported yet: the fillet is larger than the faces beside its edges allow, at the edge at (8.000, 0.000, 5.000): the round or chamfer \
                 runs past its faces and keeps none of its edge; it builds at a radius of 3.99 mm",
                false
            ),
            Some(crate::dialogs::FilletRefusal::FitSize { size_mm: 3.99 })
        );
        assert_eq!(
            crate::dialogs::fillet_plain_error(
                "too large: the chord fillet is larger than the faces beside its edges allow; the largest chord width that fits is 1.5 mm",
                false
            ),
            Some(crate::dialogs::FilletRefusal::FitSize { size_mm: 1.5 })
        );
        assert_eq!(
            crate::dialogs::fillet_plain_error(
                "the round of radius 7 mm on the edge at (0.000, 32.000, 42.000) would cut through the material behind it into the hollow at (0.000, 30.000, 40.000) and open the part; the largest radius that fits is 6.828427 mm",
                false
            ),
            Some(crate::dialogs::FilletRefusal::FitSize { size_mm: 6.828427 })
        );

        let pi = std::f64::consts::PI;
        let volume = |s: &mut solidcraft_engine::Session| s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let full_check_clean = |s: &solidcraft_engine::Session| {
            for b in &s.model.state().bodies {
                let v = solidcraft_engine::kernel::validity(&b.body);
                assert!(v.ok(), "{}: {v:?}", b.name);
            }
        };
        // Rule B: the bar's four uprights at 3.5 build, each 6 mm end a pointed arch
        // (`crossing_corners`, the engine's `tests::crossing_corners`).
        let mut bar = solidcraft_engine::Session::default();
        bar.execute("solid.box", &json!({"length": 14, "width": 6, "height": 10, "corner": [14, 0, 0]})).unwrap();
        bar.execute("solid.fillet", &json!({"edges": [[14, 0, 5], [28, 0, 5], [14, 6, 5], [28, 6, 5]], "radius": 3.5})).unwrap();
        full_check_clean(&bar);
        let (r, half) = (3.5_f64, 3.0_f64);
        let f = |u: f64| 0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).clamp(-1.0, 1.0).det_asin());
        let u0 = (r * r - (r - half) * (r - half)).sqrt();
        let crossing = 2.0 * r * r * (1.0 - pi / 4.0) - (2.0 * (r - half) * (r - u0) - 2.0 * (f(r) - f(u0)));
        let arch = 840.0 - 2.0 * 10.0 * crossing;
        assert!((volume(&mut bar) - arch).abs() < 1e-9 * arch, "{} vs {arch}", volume(&mut bar));

        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 30, "width": 30, "height": 10, "body_name": "Block"})).unwrap();
        h.app.run("solid.box", json!({"corner": [12, -1, 5], "length": 6, "width": 32, "height": 6, "operation": "cut"})).unwrap();
        let picks = [edge_sel(&h.app.session, Vec3::new(12.0, 15.0, 5.0)).unwrap(), edge_sel(&h.app.session, Vec3::new(18.0, 15.0, 5.0)).unwrap()];
        h.app.session.selection = picks.to_vec();
        h.step(&json!({"start": "solid.fillet"})).unwrap();
        h.frames(3);
        if let Some(Dialog { kind: Kind::Fillet { radius, .. }, .. }) = h.app.dialog.as_mut() {
            *radius = "3.5 mm".into();
        }
        let mut copy = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        let refused = copy.execute("solid.fillet", &parameters(&h)).unwrap_err();
        // the slot's two floor rounds fit up to half its 6 mm width: a half-round floor at 3
        let Some(solidcraft_engine::kernel::BlendFit::Radius(fit)) = refused.largest_fit() else { panic!("no fit named: {refused}") };
        assert!((fit - 3.0).abs() < 1e-9, "{fit}: {refused}");
        let refused = refused.to_string();
        let mut dialog = h.app.dialog.take().unwrap();
        dialog.refuse(&h.app, refused);
        h.app.dialog = Some(dialog);
        h.frames(3);

        assert!(scenario::handle_at("dialog:use_fit_size").is_some(), "Fillet dialog should offer a button to use the kernel's fit size");
        h.step(&json!({"click": {"handle": "dialog:use_fit_size"}})).unwrap();
        h.frames(3);

        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(&d.kind, Kind::Fillet { radius, .. } if radius == "3 mm"), "{:?}", d.kind);
        assert!(d.error.is_none(), "clicking Use 3 mm should clear the refusal: {:?}", d.error);
        for (command, params) in apply_commands(&h.app, d).unwrap() {
            h.app.run(&command, params).unwrap();
        }
        let st = crate::open_meshing::session_world(&h.app.session);
        assert!(st.bodies.iter().all(|b| b.body.validity().is_empty()), "applying the offered fit size builds a valid body");
        let mut applied = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        full_check_clean(&applied);
        let floor = 9000.0 - 6.0 * 30.0 * 5.0 + 2.0 * 9.0 * (1.0 - pi / 4.0) * 30.0;
        assert!((volume(&mut applied) - floor).abs() < 1e-9 * floor, "{} vs {floor}", volume(&mut applied));
    }

    #[test]
    fn a_saved_smooth_patch_reopens_with_its_setback() {
        for (setbacks, field) in [
            (json!([{"vertex": [0, 0, 0], "distance": 7}]), Some("7")),
            // Named near the vertex, as the command allows, rather than at it.
            (json!([{"vertex": [0.1, 0.1, 0], "distance": 7}]), None),
        ] {
            let mut h = Harness::new();
            // The command's own smooth-patch corner: a 20 mm box, its three edges at the origin.
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
            let edges = json!([[10, 0, 0], [0, 10, 0], [0, 0, 10]]);
            h.app.run("solid.fillet", json!({"edges": edges, "radius": 4, "corner": "g2", "setbacks": setbacks})).unwrap();
            let id = h.app.session.doc.features.last().unwrap().id;
            let corner_of = |h: &Harness| match &h.app.session.doc.feature(id).unwrap().kind {
                FeatureKind::Fillet { corner, setbacks, .. } => (*corner, setbacks.clone()),
                other => panic!("{other:?}"),
            };
            let saved = corner_of(&h);
            assert!(!saved.0.is_auto() && saved.1.len() == 1, "{saved:?}");
            h.app.edit_feature(id);
            h.frames(3);
            let d = h.app.dialog.as_ref().unwrap();
            assert!(matches!(&d.kind, Kind::Fillet { setback, .. } if setback.as_deref() == field), "{:?}", d.kind);
            assert_eq!(d.extra.get("corner"), Some(&json!("g2")));
            for (command, params) in apply_commands(&h.app, d).unwrap() {
                crate::dialogs::roll_marker(&mut h.app, None).unwrap();
                h.app.run(&command, params).unwrap();
            }
            assert_eq!(corner_of(&h), saved, "OK keeps the corner and its setbacks");
        }
    }

    /// Two rounds turning about an edge left sharp (D65) offer the corner style without a corner
    /// of three rounded edges: Setback writes `corner: setback` and builds another body than
    /// Auto's mitre there, and a Rolling ball, refused there, names the corner and offers Setback
    /// in the dialog's words (t2 1218zz29).
    #[test]
    fn a_two_edge_turn_offers_the_corner_style_and_a_refused_ball_names_its_corner() {
        let mut h = fillet_harness();
        set_edges(&mut h, 2);
        assert!(scenario::handle_at("dialog:ui.corners").is_none(), "no corner of three rounded edges");
        assert!(scenario::handle_at("dialog:ui.fillet_corner_style").is_some(), "two picked edges turn at (10, 0, 5)");
        choose(&mut h, "ui.fillet_corner_style", "ui.fillet_corner_style_setback");
        let setback = parameters(&h);
        assert_eq!(setback["corner"], json!("setback"));
        choose(&mut h, "ui.fillet_corner_style", "ui.fillet_corner_style_rolling_ball");
        let err = h.app.run("solid.fillet", parameters(&h)).unwrap_err().to_string();
        assert!(err.contains("rolling_ball_sharp_edge") && err.contains("(10.000, 0.000, 5.000)"), "{err}");
        match crate::dialogs::fillet_plain_error(&err, true) {
            Some(crate::dialogs::FilletRefusal::Plain(words)) => {
                assert!(words.contains("(10.000, 0.000, 5.000)") && words.contains("Setback"), "{words}")
            }
            other => panic!("{other:?}"),
        }
        let mut auto = setback.clone();
        auto["corner"] = json!("auto");
        let measure = |h: &mut Harness, params: Value| {
            h.app.run("solid.fillet", params).unwrap();
            let m = h.app.session.world_state().unwrap().body("Body1").unwrap().measure().unwrap();
            h.app.run("edit.undo", json!({})).unwrap();
            m
        };
        let (set, mitre) = (measure(&mut h, setback), measure(&mut h, auto));
        let differs = (set.area - mitre.area).abs() > 1e-9 * mitre.area || (set.volume - mitre.volume).abs() > 1e-9 * mitre.volume;
        assert!(differs, "Setback at the turn builds its patch, not Auto's mitre: {set:?} vs {mitre:?}");
    }

    /// Use Auto (decision 93, Brett D90): the corner's picks, named by their indices, are cleared
    /// under an Auto fillet, other picks stay; under a fillet-wide Setback the first becomes Auto
    /// where it stands and a second at the same corner is cleared; a refused fillet-wide style
    /// with no pick at the corner gets Auto as the corner's own pick at the vertex.
    #[test]
    fn use_auto_clears_the_corners_pick_and_keeps_the_fillets_style_elsewhere() {
        let mut extra = serde_json::Map::new();
        let picks = json!([{"vertex": [0.0, 0.0, 0.0], "corner": "setback"}, {"vertex": [20.0, 0.0, 0.0], "corner": "rolling_ball"}]);
        extra.insert("corner_styles".into(), picks);
        corner_set_auto(&mut extra, [0.0, 0.0, 0.0], &[0]);
        assert_eq!(extra["corner_styles"], json!([{"vertex": [20.0, 0.0, 0.0], "corner": "rolling_ball"}]));
        corner_set_auto(&mut extra, [20.0, 0.0, 0.0], &[0]);
        assert!(extra.get("corner_styles").is_none(), "no pick left: {extra:?}");
        extra.insert("corner".into(), json!("setback"));
        corner_set_auto(&mut extra, [0.0, 0.0, 0.0], &[]);
        assert_eq!(extra["corner_styles"], json!([{"vertex": [0.0, 0.0, 0.0], "corner": "auto"}]));
        let twice = json!([{"vertex": [0.2, 0.0, 0.0], "corner": "rolling_ball"}, {"vertex": [0.0, 0.3, 0.0], "corner": "rolling_ball"}]);
        extra.insert("corner_styles".into(), twice);
        corner_set_auto(&mut extra, [0.0, 0.0, 0.0], &[0, 1]);
        assert_eq!(extra["corner_styles"], json!([{"vertex": [0.2, 0.0, 0.0], "corner": "auto"}]));
    }

    /// Use Auto at a pick off its vertex, shown in another frame (peer review of PF5892): the
    /// kernel matches a pick to the nearest vertex within its pick tolerance and names it by its
    /// index, so a Setback picked at (50.5, 0, 0) on a part moved 50 along X (refused at the
    /// part's corner, shown at (50, 0, 0)) is cleared by index whatever its point. A pick at
    /// another corner stays; under a fillet-wide Setback the pick turns Auto where it stands.
    #[test]
    fn use_auto_clears_a_pick_the_kernel_matched_off_the_vertex() {
        let mut extra = serde_json::Map::new();
        let picks = json!([{"vertex": [70.0, 0.0, 0.0], "corner": "rolling_ball"}, {"vertex": [50.5, 0.0, 0.0], "corner": "setback"}]);
        extra.insert("corner_styles".into(), picks.clone());
        corner_set_auto(&mut extra, [50.0, 0.0, 0.0], &[1]);
        assert_eq!(extra["corner_styles"], json!([{"vertex": [70.0, 0.0, 0.0], "corner": "rolling_ball"}]));
        extra.insert("corner_styles".into(), picks);
        extra.insert("corner".into(), json!("setback"));
        corner_set_auto(&mut extra, [50.0, 0.0, 0.0], &[1]);
        assert_eq!(
            extra["corner_styles"],
            json!([{"vertex": [70.0, 0.0, 0.0], "corner": "rolling_ball"}, {"vertex": [50.5, 0.0, 0.0], "corner": "auto"}])
        );
    }

    /// Use Auto on a moved part (peer review of PF5892): a box of 20 in a component moved 50
    /// along X, its two bottom edges at the part's corner rounded r 4 under the Mitre turn, with
    /// a Setback picked off the corner in the world, at (50.5, 0, 0). The pick is taken into the
    /// part's frame and refused there by name (`explicit_turn`); the refusal shows the corner in
    /// the world, (50, 0, 0), and names the pick by its index. Use Auto clears it from the
    /// world-frame list the dialog holds, and the fillet then builds the plain mitre, closed form
    /// V = 8000 - 640 (1 - π/4) + 320/3 - 32π with 8 faces (engine test
    /// `setback_at_a_turn_under_the_default_turn_is_the_swept_patch_not_the_mitre`), saved with
    /// no corner style.
    #[test]
    fn use_auto_on_a_moved_part_clears_its_pick() {
        let mut s = solidcraft_engine::Session::default();
        for (id, p) in [
            ("component.create", json!({"name": "Part", "grounded": false})),
            ("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})),
            ("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let mut p = json!({"edges": [[60, 0, 0], [50, 10, 0]], "radius": 4, "turn": "mitre", "corner_styles": [{"vertex": [50.5, 0, 0], "corner": "setback"}]});
        let err = s.execute("solid.fillet", &p).unwrap_err();
        let c = err.failure_location().and_then(|l| l.corner.clone()).unwrap_or_else(|| panic!("no named corner: {err}"));
        assert_eq!((c.name.as_str(), c.picks.as_slice()), ("explicit_turn", &[0][..]), "{err}");
        assert!(c.vertex.iter().zip([50.0, 0.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-9), "shown in the world: {:?}", c.vertex);
        corner_set_auto(p.as_object_mut().unwrap(), c.vertex, &c.picks);
        assert!(p.get("corner_styles").is_none(), "the pick is cleared: {p}");
        s.execute("solid.fillet", &p).unwrap_or_else(|e| panic!("Auto there builds: {e}"));
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let pi = std::f64::consts::PI;
        let mitre_v = 8000.0 - 640.0 * (1.0 - pi / 4.0) + 320.0 / 3.0 - 32.0 * pi;
        let v = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((v - mitre_v).abs() < 1e-6 * mitre_v, "{v} vs {mitre_v}");
        match &s.doc.features.last().unwrap().kind {
            FeatureKind::Fillet { corner_styles, .. } => assert!(corner_styles.is_empty(), "{corner_styles:?}"),
            other => panic!("{other:?}"),
        }
    }

    /// Lets a dialog's preview settle.
    fn settle_preview(h: &mut Harness) {
        let began = std::time::Instant::now();
        h.frames(2);
        while h.app.preview.busy {
            h.frame();
            assert!(began.elapsed() < std::time::Duration::from_secs(300), "the preview never settled");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(3);
    }

    /// A component `Part` holding a 20 mm box `B` at its origin, filleted by 4 on `edges` (or by
    /// `faces`) with `styles` while the part is at home, the part then placed by `place`: a saved
    /// corner style as a version before decision 93's mapping wrote it on a moved part, its
    /// point as given. The fillet's id.
    fn placed_fillet(h: &mut Harness, picks: Value, styles: Value, place: Value) -> u64 {
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
        let mut p = json!({"radius": 4, "corner_styles": styles});
        for (k, v) in picks.as_object().unwrap() {
            p[k] = v.clone();
        }
        h.app.run("solid.fillet", p).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let mut place = place;
        place["occurrence"] = json!("Part:1");
        h.app.run("occurrence.move", place).unwrap();
        id
    }

    /// The fillet's saved corner styles: each point (in its body's frame) and style.
    fn saved_styles(h: &Harness, id: u64) -> Vec<([f64; 3], solidcraft_engine::doc::CornerStyle)> {
        match &h.app.session.doc.feature(id).unwrap().kind {
            FeatureKind::Fillet { corner_styles, .. } => {
                corner_styles.iter().map(|c| ([c.vertex.0.x, c.vertex.0.y, c.vertex.0.z], c.corner)).collect()
            }
            other => panic!("{other:?}"),
        }
    }

    /// The design saved and opened again.
    fn reopen(h: &mut Harness) {
        let bytes = solidcraft_engine::io::write_design_container(&h.app.session.doc).unwrap();
        h.app.session = solidcraft_engine::Session::new(solidcraft_engine::io::read_design(&bytes).unwrap());
        h.frames(2);
    }

    /// The unused corner picks the feature's own result names.
    fn unused_on_feature(h: &Harness, id: u64) -> Vec<usize> {
        h.app.session.model.result(id).and_then(|r| r.location.as_ref()).map(|l| l.unused_corner_picks.clone()).unwrap_or_default()
    }

    /// Edit Fillet opened on `id` with its preview settled: the corner styles as the dialog
    /// shows them (each its point in the world and its body) and the preview's unused picks.
    fn open_edit(h: &mut Harness, id: u64) -> (Vec<([f64; 3], String)>, Vec<usize>) {
        h.app.edit_feature(id);
        settle_preview(h);
        let d = h.app.dialog.as_ref().unwrap();
        let shown = d
            .extra
            .get("corner_styles")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .map(|c| {
                        let v = &c["vertex"];
                        ([0, 1, 2].map(|k| v[k].as_f64().unwrap()), c["body"].as_str().unwrap_or("").to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let unused = h.app.preview.unused_corner_picks.clone().unwrap_or_else(|| d.corner_unused.clone());
        (shown, unused)
    }

    /// OK on the open Edit Fillet.
    fn ok_edit(h: &mut Harness) {
        let d = h.app.dialog.as_ref().unwrap();
        for (command, params) in apply_commands(&h.app, d).unwrap() {
            crate::dialogs::roll_marker(&mut h.app, None).unwrap();
            h.app.run(&command, params).unwrap();
        }
        h.app.dialog = None;
    }

    fn near3(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    /// A corner style saved in the world on a moved part by a version before decision 93's mapping
    /// (t2 1220zzKU): a Setback at (50, 0, 0), meant for the box's corner (0, 0, 0) shown there,
    /// written as given, on the part then at home and moved 50 along X. Opening the design leaves
    /// it as saved and it rebuilds as saved: it styles no corner (it is 50 from every vertex of
    /// the box), the feature says so and names it by its index 0. Edit Fillet shows it where the
    /// part puts its saved point, (100, 0, 0), naming its body, lists it with Replace and Remove,
    /// and OK unchanged saves it as it was.
    #[test]
    fn a_saved_world_pick_on_a_moved_part_opens_and_edits_unchanged() {
        use solidcraft_engine::doc::CornerStyle;
        let mut h = Harness::new();
        let id = placed_fillet(
            &mut h,
            json!({"edges": [[10, 0, 0], [0, 10, 0]]}),
            json!([{"vertex": [50, 0, 0], "corner": "setback"}]),
            json!({"translate": [50, 0, 0]}),
        );
        let saved = vec![([50.0, 0.0, 0.0], CornerStyle::Setback)];
        assert_eq!(saved_styles(&h, id), saved);
        reopen(&mut h);
        assert_eq!(saved_styles(&h, id), saved, "opening leaves the pick as saved");
        let warning = h.app.session.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default();
        assert!(warning.contains("no rounded edge ends"), "it rebuilds as saved, unused: {warning}");
        assert_eq!(unused_on_feature(&h, id), vec![0]);
        let (shown, unused) = open_edit(&mut h, id);
        assert_eq!(shown.len(), 1);
        assert!(near3(shown[0].0, [100.0, 0.0, 0.0]) && !shown[0].1.is_empty(), "{shown:?}");
        assert_eq!(unused, vec![0], "the preview names it");
        assert!(scenario::handle_at("dialog:fi_replace_corner_0").is_some(), "Replace is offered");
        assert!(scenario::handle_at("dialog:fi_remove_corner_0").is_some(), "Remove is offered");
        ok_edit(&mut h);
        assert_eq!(saved_styles(&h, id), saved, "an unchanged edit keeps it");
    }

    /// t2's ambiguous box (1220zzKU): a 20 mm box moved +20 along X with a Setback saved at
    /// (20, 0, 0), where two rounded bottom edges turn, as at (0, 0, 0). The saved point could be
    /// a local pick of the far corner or a world pick of the near one; the loader cannot tell, so
    /// it does not move it: opened, it is still (20, 0, 0), styles the far corner (no unused
    /// pick), and the body is the one built at home. Edit Fillet shows it at (40, 0, 0), where the
    /// part shows its far corner, and OK unchanged saves (20, 0, 0).
    #[test]
    fn an_ambiguous_saved_pick_is_not_moved_by_opening_or_editing() {
        use solidcraft_engine::doc::CornerStyle;
        let mut h = Harness::new();
        let id = placed_fillet(
            &mut h,
            json!({"edges": [[10, 0, 0], [0, 10, 0], [20, 10, 0]]}),
            json!([{"vertex": [20, 0, 0], "corner": "setback"}]),
            json!({"translate": [20, 0, 0]}),
        );
        let volume = |h: &mut Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
        let built = volume(&mut h);
        let saved = vec![([20.0, 0.0, 0.0], CornerStyle::Setback)];
        reopen(&mut h);
        assert_eq!(saved_styles(&h, id), saved, "opening leaves the pick as saved");
        assert!(unused_on_feature(&h, id).is_empty());
        assert!((volume(&mut h) - built).abs() < 1e-9 * built, "the body built as saved");
        let (shown, unused) = open_edit(&mut h, id);
        assert!(near3(shown[0].0, [40.0, 0.0, 0.0]), "{shown:?}");
        assert!(unused.is_empty(), "{unused:?}");
        ok_edit(&mut h);
        assert_eq!(saved_styles(&h, id), saved, "an unchanged edit keeps it");
    }

    /// A rotated placement: the part turned 90° about the upright line through (50, 0, 0), so a
    /// point (x, y, z) of the box is shown at (50 - y, x - 50, z). A Setback saved at the far
    /// corner (20, 0, 0) shows at (50, -30, 0), and OK unchanged keeps it. A Setback saved in the
    /// world before decision 93's mapping, at (50, -50, 0) where the part shows its corner
    /// (0, 0, 0), styles no corner and is listed; Replace, then a click on that corner where it is
    /// shown, converts the displayed point into the body's frame: (0, 0, 0) is saved and styles
    /// that corner, nothing unused.
    #[test]
    fn a_rotated_part_keeps_its_saved_pick_and_replace_converts_the_shown_corner() {
        use solidcraft_engine::doc::CornerStyle;
        let turn = json!({"axis": [0, 0, 1], "angle": "90 deg", "origin": [50, 0, 0]});
        let edges = json!({"edges": [[10, 0, 0], [0, 10, 0], [20, 10, 0]]});
        let mut h = Harness::new();
        let id = placed_fillet(&mut h, edges.clone(), json!([{"vertex": [20, 0, 0], "corner": "setback"}]), turn.clone());
        let (shown, unused) = open_edit(&mut h, id);
        assert!(near3(shown[0].0, [50.0, -30.0, 0.0]), "{shown:?}");
        assert!(unused.is_empty(), "{unused:?}");
        ok_edit(&mut h);
        // Through the turn and back: the same point to rounding (4e-15 here).
        let saved = saved_styles(&h, id);
        assert!(saved.len() == 1 && near3(saved[0].0, [20.0, 0.0, 0.0]) && saved[0].1 == CornerStyle::Setback, "{saved:?}");

        let mut h = Harness::new();
        let id = placed_fillet(&mut h, edges, json!([{"vertex": [50, -50, 0], "corner": "setback"}]), turn);
        let (shown, unused) = open_edit(&mut h, id);
        assert_eq!(unused, vec![0], "{shown:?}");
        let body = shown[0].1.clone();
        let d = h.app.dialog.as_mut().unwrap();
        d.corner_repick = Some(0);
        let hit = crate::viewport::Hit::Vertex { body: body.clone(), point: Vec3::new(50.0, -50.0, 0.0) };
        let sel = d.candidate_on(&h.app.session, &hit, None).expect("a corner is taken while Replace waits");
        let edge = crate::viewport::Hit::Edge { body: body.clone(), index: 0, mid: Vec3::new(50.0, -40.0, 0.0), point: Vec3::new(50.0, -40.0, 0.0) };
        assert!(d.candidate_on(&h.app.session, &edge, None).is_none(), "only a corner is taken");
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, sel);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.corner_repick.is_none());
        assert_eq!(d.extra["corner_styles"], json!([{"vertex": [50.0, -50.0, 0.0], "corner": "setback", "body": body}]));
        settle_preview(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(
            h.app.preview.unused_corner_picks.as_ref().is_none_or(Vec::is_empty) && d.corner_unused.is_empty(),
            "the replaced pick styles its corner"
        );
        ok_edit(&mut h);
        let saved = saved_styles(&h, id);
        assert!(saved.len() == 1 && near3(saved[0].0, [0.0, 0.0, 0.0]) && saved[0].1 == CornerStyle::Setback, "{saved:?}");
        assert!(unused_on_feature(&h, id).is_empty());
    }

    /// A fillet by faces on a moved part (no edge picked): its saved corner styles are shown where
    /// the part shows them, as an edge-picked fillet's are, and OK unchanged keeps them. Before,
    /// the dialog placed them by its first picked edge, so with none they were shown as saved,
    /// (20, 20, 20) rather than (70, 20, 20), and OK took that point into the part's frame,
    /// saving (-30, 20, 20). Remove takes the listed unused pick out.
    #[test]
    fn a_fillet_by_faces_on_a_moved_part_keeps_its_saved_picks() {
        use solidcraft_engine::doc::CornerStyle;
        let mut h = Harness::new();
        let styles = json!([{"vertex": [20, 20, 20], "corner": "setback"}, {"vertex": [10, 10, 10], "corner": "rolling_ball"}]);
        let id = placed_fillet(&mut h, json!({"faces": [[10, 10, 20]]}), styles, json!({"translate": [50, 0, 0]}));
        let (shown, unused) = open_edit(&mut h, id);
        assert!(near3(shown[0].0, [70.0, 20.0, 20.0]) && near3(shown[1].0, [60.0, 10.0, 10.0]), "{shown:?}");
        assert_eq!(unused, vec![1], "the box's centre is at no corner");
        let d = h.app.dialog.as_mut().unwrap();
        corner_style_remove(&mut d.extra, 1);
        d.corner_unused.clear();
        ok_edit(&mut h);
        assert_eq!(saved_styles(&h, id), vec![([20.0, 20.0, 20.0], CornerStyle::Setback)]);
        assert!(unused_on_feature(&h, id).is_empty());
    }

    /// A style listed as styling no corner when Edit Fillet opens stops being listed once an
    /// edit makes it apply: a Setback at the box's corner (20, 20, 0) on a fillet of the two
    /// bottom edges through (0, 0, 0) is unused (neither ends there) and listed; with the two
    /// bottom edges that end at that corner added, the settled preview styles it and names no
    /// unused pick, so the row goes and the list kept from the saved fillet is dropped.
    #[test]
    fn a_listed_corner_style_an_edit_makes_apply_is_no_longer_listed() {
        let mut h = Harness::new();
        let id = placed_fillet(
            &mut h,
            json!({"edges": [[10, 0, 0], [0, 10, 0]]}),
            json!([{"vertex": [20, 20, 0], "corner": "setback"}]),
            json!({"translate": [50, 0, 0]}),
        );
        let (_, unused) = open_edit(&mut h, id);
        assert_eq!(unused, vec![0]);
        assert!(scenario::handle_at("dialog:fi_replace_corner_0").is_some(), "it is listed");
        for at in [Vec3::new(70.0, 10.0, 0.0), Vec3::new(60.0, 20.0, 0.0)] {
            let edge = edge_sel(&h.app.session, at).unwrap();
            let session = &h.app.session;
            h.app.dialog.as_mut().unwrap().pick(session, edge);
        }
        settle_preview(&mut h);
        assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
        assert_eq!(h.app.preview.unused_corner_picks, Some(vec![]), "the preview styles the corner");
        assert!(h.app.dialog.as_ref().unwrap().corner_unused.is_empty(), "the saved list is dropped");
        assert!(scenario::handle_at("dialog:fi_replace_corner_0").is_none(), "no stale row");
    }

    /// Remove from the list shifts what comes after it, a waiting Replace too. Three styles that
    /// style no corner (none is at an end of the two rounded edges) are listed 1, 2 and 3. Replace
    /// on the third, then Remove on the first: the second is listed as the first, and the corner
    /// clicked next goes to the style that was the third (now the second), the first unchanged.
    #[test]
    fn remove_shifts_the_listed_styles_and_a_waiting_replace() {
        let mut h = Harness::new();
        let styles = json!([
            {"vertex": [20, 20, 0], "corner": "setback"},
            {"vertex": [20, 20, 20], "corner": "rolling_ball"},
            {"vertex": [0, 20, 20], "corner": "setback"},
        ]);
        let id = placed_fillet(&mut h, json!({"edges": [[10, 0, 0], [0, 10, 0]]}), styles, json!({"translate": [50, 0, 0]}));
        let (shown, unused) = open_edit(&mut h, id);
        assert_eq!(unused, vec![0, 1, 2]);
        let body = shown[0].1.clone();
        crate::test_support::click(&mut h, "dialog:fi_replace_corner_2");
        assert_eq!(h.app.dialog.as_ref().unwrap().corner_repick, Some(2));
        crate::test_support::click(&mut h, "dialog:fi_remove_corner_0");
        settle_preview(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.corner_repick, Some(1), "the waiting Replace follows its style");
        let list = d.extra["corner_styles"].as_array().unwrap().clone();
        assert_eq!(list.len(), 2);
        assert!(
            near3([0, 1, 2].map(|k| list[0]["vertex"][k].as_f64().unwrap()), [70.0, 20.0, 20.0]) && list[0]["corner"] == "rolling_ball",
            "{list:?}"
        );
        assert!(scenario::handle_at("dialog:fi_replace_corner_0").is_some(), "the second is listed as the first");
        assert!(scenario::handle_at("dialog:fi_replace_corner_1").is_none(), "the one being replaced is not listed");
        assert!(scenario::handle_at("dialog:fi_replace_corner_2").is_none());
        let hit = crate::viewport::Hit::Vertex { body: body.clone(), point: Vec3::new(50.0, 20.0, 0.0) };
        let sel = h.app.dialog.as_ref().unwrap().candidate_on(&h.app.session, &hit, None).unwrap();
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, sel);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.corner_repick.is_none());
        assert_eq!(d.extra["corner_styles"][0], list[0], "the first is unchanged");
        assert_eq!(d.extra["corner_styles"][1], json!({"vertex": [50.0, 20.0, 0.0], "corner": "setback", "body": body}));
    }

    /// Saved corner styles on two bodies, one fillet over both (`B` and `C`, 40 apart, in a part
    /// moved +50 along X): each is shown on its own body, where the part shows it, naming that
    /// body; OK says the window edits a fillet of one body, saving nothing. A fillet over bodies of two parts placed differently is
    /// refused by the command ("round each body in a command of its own"), so every body of one
    /// fillet shares its placement.
    #[test]
    fn saved_picks_on_two_bodies_are_each_shown_on_their_own() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
        h.app.run("solid.box", json!({"corner": [40, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "C"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]})).unwrap();
        let styles = json!([{"vertex": [90, 0, 0], "corner": "auto"}, {"vertex": [50, 0, 0], "corner": "auto"}]);
        let both = json!({"edges": [[60, 0, 0], [50, 10, 0], [100, 0, 0], [90, 10, 0]], "radius": 4, "corner_styles": styles});
        h.app.run("solid.fillet", both).unwrap();
        let id = h.app.session.doc.features.last().unwrap().id;
        let saved = saved_styles(&h, id);
        assert!(near3(saved[0].0, [40.0, 0.0, 0.0]) && near3(saved[1].0, [0.0, 0.0, 0.0]), "{saved:?}");
        assert!(unused_on_feature(&h, id).is_empty());
        let (shown, unused) = open_edit(&mut h, id);
        assert!(unused.is_empty(), "{unused:?}");
        assert!(near3(shown[0].0, [90.0, 0.0, 0.0]) && near3(shown[1].0, [50.0, 0.0, 0.0]), "{shown:?}");
        assert_ne!(shown[0].1, shown[1].1, "each names its own body: {shown:?}");
        // The window edits a fillet of one body only: OK says so, and nothing is saved.
        let refused = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
        assert!(refused.contains("one body"), "{refused}");
        assert_eq!(saved_styles(&h, id), saved);
    }

    /// A corner style refused at one corner (Brett D85, decision 93): an r 3 round asked as a
    /// Rolling ball where it meets two r 4 rounds is refused in the preview with the style, the
    /// corner and the refusal's name, the corner marked; "Use Auto at this corner" sets that
    /// corner's own style to Auto (the fillet keeps Rolling ball), the preview builds, OK saves it
    /// and undo takes the fillet away again.
    #[test]
    fn a_refused_corner_style_offers_auto_at_its_corner() {
        let settled = |h: &mut Harness| {
            let began = std::time::Instant::now();
            h.frames(2);
            while h.app.preview.busy {
                h.frame();
                assert!(began.elapsed() < std::time::Duration::from_secs(300), "the preview never settled");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            h.frames(2);
        };
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
        h.app.run("solid.fillet", json!({"edges": [[10, 0, 0], [0, 10, 0]], "radius": 4})).unwrap();
        let features = h.app.session.doc.features.len();
        h.app.session.selection = vec![edge_sel(&h.app.session, Vec3::new(0.0, 0.0, 10.0)).unwrap()];
        h.step(&json!({"start": "solid.fillet"})).unwrap();
        h.frames(3);
        if let Some(Dialog { kind: Kind::Fillet { radius, .. }, extra, .. }) = h.app.dialog.as_mut() {
            *radius = "3 mm".into();
            extra.insert("corner".into(), json!("rolling_ball"));
        }
        settled(&mut h);
        let corner = h.app.preview.error_location.as_ref().and_then(|l| l.corner.clone());
        let corner = corner.unwrap_or_else(|| panic!("no named corner: {:?} at {:?}", h.app.preview.error, h.app.preview.error_location));
        assert_eq!((corner.name.as_str(), corner.vertex), ("rolling_ball_unequal_radii", [0.0, 0.0, 0.0]));
        let words = corner_refusal_words(&h.app.session.doc, &corner);
        assert!(words.contains("Rolling ball") && words.contains("rolling_ball_unequal_radii") && words.contains("(0 mm, 0 mm, 0 mm)"), "{words}");
        assert!(crate::failure_marker::shown(&h.app).is_some_and(|m| m.location.point == Some(corner.vertex)), "the corner is marked");
        // The refusal scrolls into view once shown.
        h.frames(4);
        assert!(
            scenario::handle_at("dialog:use_auto_corner").is_some(),
            "Use Auto at this corner is offered: {:?}, error {:?}, preview {:?}",
            scenario::handles("dialog:").iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            h.app.dialog.as_ref().map(|d| &d.error),
            h.app.preview.error
        );
        h.step(&json!({"click": {"handle": "dialog:use_auto_corner"}})).unwrap();
        settled(&mut h);
        let p = parameters(&h);
        assert_eq!(p["corner"], json!("rolling_ball"), "the fillet keeps its style: {p}");
        assert_eq!(p["corner_styles"], json!([{"vertex": [0.0, 0.0, 0.0], "corner": "auto"}]), "{p}");
        assert!(h.app.preview.error.is_none(), "Auto there builds: {:?}", h.app.preview.error);
        assert!(scenario::handle_at("dialog:use_auto_corner").is_none());
        for (command, params) in apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
            h.app.run(&command, params).unwrap();
        }
        match &h.app.session.doc.features.last().unwrap().kind {
            FeatureKind::Fillet { corner_styles, .. } => {
                assert_eq!(corner_styles.len(), 1, "{corner_styles:?}");
                assert_eq!(corner_styles[0].corner, solidcraft_engine::doc::CornerStyle::Auto);
            }
            other => panic!("{other:?}"),
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features, "undone");
    }

    /// A saved fillet keeps its corner style, its corners' own styles and its setback distances
    /// through a no-op edit (t2 1218zz29): a Setback corner set back 7, an Auto one set back 7 (as
    /// saved before the styles) and a corner set back by its own style; the style row shows for
    /// each, and OK gives the feature its saved fields again.
    #[test]
    fn a_saved_corner_style_keeps_its_setback_distances_through_an_edit() {
        let at7 = json!([{"vertex": [0, 0, 0], "distance": 7}]);
        for extra in [
            json!({"corner": "setback", "setbacks": at7}),
            json!({"setbacks": at7}),
            json!({"corner_styles": [{"vertex": [0, 0, 0], "corner": "setback"}], "setbacks": at7}),
        ] {
            let mut h = Harness::new();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
            let mut p = json!({"edges": [[10, 0, 0], [0, 10, 0], [0, 0, 10]], "radius": 4});
            if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(extra.clone());
            }
            h.app.run("solid.fillet", p).unwrap();
            let id = h.app.session.doc.features.last().unwrap().id;
            let saved_of = |h: &Harness| match &h.app.session.doc.feature(id).unwrap().kind {
                FeatureKind::Fillet { corner, setbacks, corner_styles, .. } => (*corner, setbacks.clone(), corner_styles.clone()),
                other => panic!("{other:?}"),
            };
            let saved = saved_of(&h);
            assert_eq!(saved.1.len(), 1, "{extra}: {saved:?}");
            h.app.edit_feature(id);
            h.frames(3);
            assert!(scenario::handle_at("dialog:ui.fillet_corner_style").is_some(), "{extra}");
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(fillet_corner_styled(&d.extra), extra.get("corner").is_some() || extra.get("corner_styles").is_some(), "{extra}");
            let again = redefined(&h);
            assert_eq!(again["setbacks"].as_array().map(Vec::len), Some(1), "{extra}: {again}");
            for (command, params) in apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
                crate::dialogs::roll_marker(&mut h.app, None).unwrap();
                h.app.run(&command, params).unwrap();
            }
            assert_eq!(saved_of(&h), saved, "{extra}: OK keeps the corner, its styles and its setbacks");
        }
    }

    #[test]
    fn variable_controls_toggle_keep_mid_radii_and_preview_is_ui_only() {
        let mut h = fillet_harness();
        let original = parameters(&h);
        h.step(&json!({"click":{"handle":"dialog:Preview"}})).unwrap();
        h.frames(3);
        assert!(!h.app.dialog.as_ref().unwrap().preview_enabled);
        assert!(!h.app.preview.active && !h.app.preview.busy);
        assert_eq!(parameters(&h), original);
        h.step(&json!({"click":{"handle":"dialog:Preview"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().preview_enabled);
        assert_eq!(parameters(&h), original);
        assert!(scenario::handle_at("dialog:End Radius").is_none());
        choose(&mut h, "Type", "Variable radius");
        assert!(scenario::handle_at("dialog:End Radius").is_some(), "the section shows, open, once its type is chosen");
        assert!(
            scenario::handle_at("dialog:ui.fillet_smooth_radius").is_some(),
            "Smooth radius change is a supported variable-radius option even before adding a middle radius"
        );
        h.step(&json!({"widget":"Add Mid Radius"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ui.fillet_smooth_radius"}})).unwrap();
        let saved = parameters(&h);
        assert_eq!(saved["mid"].as_array().unwrap().len(), 1);
        assert_eq!(saved["smooth"], json!(true));
        h.step(&json!({"click":{"handle":"dialog:section:Variable Radius"}})).unwrap();
        h.frames(2);
        assert!(scenario::handle_at("dialog:Mid Radius").is_none());
        assert_eq!(parameters(&h), saved, "folding keeps all values and commands");
        assert!(scenario::handle_at("dialog:section:Setbacks").is_none());
        assert!(scenario::handle_at("dialog:Result").is_none());
    }

    #[test]
    fn edges_field_paints_zero_one_and_many_and_footer_follows_validity() {
        fn contains_text(shape: &egui::Shape, expected: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.job.text == expected,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_text(shape, expected)),
                _ => false,
            }
        }
        let mut h = fillet_harness();
        let picks: Vec<_> = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(0.0, 5.0, 5.0), Vec3::new(10.0, 5.0, 5.0)]
            .into_iter()
            .map(|p| edge_sel(&h.app.session, p).unwrap())
            .collect();
        for (count, text) in [(0, "Select edges"), (1, "1 selected"), (3, "3 selected")] {
            h.app.dialog.as_mut().unwrap().inputs.first_mut().unwrap().items = picks.iter().take(count).cloned().collect();
            h.frames(3);
            if count <= 1 {
                let tree = h.output.accesskit_update.as_ref().unwrap();
                let disabled = tree
                    .nodes
                    .iter()
                    .find_map(|(_, node)| (node.role() == egui::accesskit::Role::Button && node.label() == Some("Done")).then(|| node.is_disabled()))
                    .unwrap();
                assert_eq!(disabled, count == 0, "Done follows the actual required edge selection");
            }
            let mut output = h.ctx.run_ui(
                egui::RawInput {
                    time: Some(h.ctx.input(|input| input.time)),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1000.0))),
                    ..Default::default()
                },
                |ui| h.app.ui(ui),
            );
            let painted = output.shapes.iter().any(|shape| contains_text(&shape.shape, text));
            output.textures_delta.clear();
            assert!(painted, "the actual field must paint {text}");
            let field = scenario::rect_of("dialog:field:Edges").unwrap();
            assert!(
                (field.width() - scenario::rect_of("dialog:control:Edges").unwrap().width()).abs() < 0.02,
                "clear is inside the full field (allow egui subpixel rounding)"
            );
            assert!(h.widget("Done").is_some());
            if count == 0 {
                h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
                assert!(h.app.dialog.is_some(), "invalid OK stays disabled");
            }
        }
    }

    #[test]
    fn degrees_reads_the_angle_of_stepped_text() {
        assert!((degrees("360 deg").unwrap() - 360.0).abs() < 1e-9);
        assert!((degrees("0,5 deg").unwrap() - 0.5).abs() < 1e-9);
        assert!((degrees("6.283185307179586 rad").unwrap() - 360.0).abs() < 1e-9);
        assert_eq!(degrees("a / 2"), None);
        assert_eq!(degrees(""), None);
    }
}

#[cfg(test)]
#[path = "dialogs_all_tests.rs"]
mod all_tests;

#[cfg(test)]
#[path = "dialogs_sketch_tests.rs"]
mod sketch_tests;
