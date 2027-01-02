//! Rib, Web, Emboss, Dome, Replace Face, Align and Remove.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::coil_ends::{CLOSED_PITCH, ClosedTurns, GROUND_LEVEL};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{AlignFrame, FeatureKind, RibEndMode, RibGrowth, RibThicknessAt, RibThicknessSide};
use solidcraft_doc::{BodyName, Expr, SketchId};
use solidcraft_doc::{Dir, DomeShape, FacePick, Position};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use super::features::{
    add_face_feature, add_feature, append_reply_warning, axis_expr_param, built_length, check_expr, feature_sketch, length_operands, optional_expr,
    plane_param, point_param, typed_length_unit,
};
use crate::params::{bad, bool_, expr, expr_problem, req_expr, str_, string_list, vec3};
use crate::schema::align::AlignParams;
use crate::schema::features::FeatureResult;
use crate::schema::features_more::{BoundaryFillParams, CoilParams, DomeParams, EmbossParams, RemoveParams, ReplaceFaceParams, RibParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

/// Rib and Web take the same keys.
const RIB_CONTRACT: TypedContract<RibParams> = TypedContract::new();
const ALIGN_CONTRACT: TypedContract<AlignParams> = TypedContract::new();
const REMOVE_CONTRACT: TypedContract<RemoveParams> = TypedContract::new();
const BOUNDARY_FILL_CONTRACT: TypedContract<BoundaryFillParams> = TypedContract::new();
const COIL_CONTRACT: TypedContract<CoilParams> = TypedContract::new();
const EMBOSS_CONTRACT: TypedContract<EmbossParams> = TypedContract::new();
const DOME_CONTRACT: TypedContract<DomeParams> = TypedContract::new();
const REPLACE_FACE_CONTRACT: TypedContract<ReplaceFaceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("solid.boundary_fill", "Boundary Fill", crate::checked!("solid.boundary_fill", boundary_fill)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("boundary_fill")
        .contract(&BOUNDARY_FILL_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "tools: [bodies]; cells: [[x,y,z] a point inside each cell to fill (a cell: inside some tools, outside the rest)]; operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started); remove_tools?: bool",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.coil", "Coil", crate::checked!("solid.coil", coil)).begins_edit().at("SOLID", "CREATE").icon("coil").contract(&COIL_CONTRACT).output(output_schema_for::<FeatureResult>).params(concat!(
        "diameter (optional when axis is a circular edge, a cylinder face or a flat end face with a round outline: it then follows that circle); two of revolutions (or turns), height, pitch; height_measure?: center_line|overall (what height measures: the helix's centre line, the default, or end to end; overall with square ends needs pitch); section_size (a circle's diameter, a square's or an equilateral triangle's side); section?: circular|square|triangle (a triangle points at the axis); section_position?: inside|center|outside; \
         base?: [x,y,z] (numbers in mm or length expressions; default: the origin); axis?: X|Y|Z|[x,y,z]|revolve axis reference|{face: [x,y,z]} on a flat end face (the coil starts at the face's centre, or its round outline's, and grows along its outward normal; reversed grows into the body) (default Z; use {type: sketch_axis, axis: x|y} for the profile sketch's axis; picked references supply their base and stay linked); start_angle?; clockwise?: bool; reversed?: bool (grow against the axis; the hand set by clockwise is kept); \
         end_cut?: axial|square (the wire's ends in a plane through the axis, the default, or square to the wire); \
         closed_start?, closed_end?: number (closed end turns, counted among the revolutions: that many turns at that end climb only the section size and a hundredth, so they lie against each other, and over the turn beside them the pitch grows to `pitch`; default 0; need a pitch greater than that, axial ends and no `sketch`; `height` counts them), ground_ends?: bool (each closed end cut flat across the axis, a quarter of the section left at the tip; default false); \
         sketch? (a sketch; its plane is the section plane, so its placement sets the radius and start phase), profiles? (default: all; one closed profile without holes); \
         operation?: new|join|cut|intersect|new_component (new_component: the new body in a new component under the active one, which stays active; the feature belongs to that component), component_name?: string (with new_component: the component's name; default Component1, Component2…), new_component?: bool (true: as operation new_component; false, in timeline.redefine: take the feature out of the component it started), keep_removed?: bool (a cut only: each body the cut takes material from also gives a new body of that material; default false), targets?",
        feature_common_doc!(all_bodies_touched),
    )),
    CommandSpec::new("solid.rib", "Rib", crate::checked!("solid.rib", rib)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("rib")
        .contract(&RIB_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("operation?: join (default) or new (keep fitted walls separate); sketch, curves: [open curve ids, in order]; thickness (across the sketch plane, or across the curves when normal); depth? (default: to the next face); fillet? (root radius where each wall meets the part, default 0, only with operation join); draft?: angle (default zero, positive narrows both wall faces along the pull); pull?: X|Y|Z|[x,y,z] (default against growth); thickness_at?: sketch (default) or support (where a drafted wall has its thickness: where it is drawn, or on the face it grows onto, which must be flat and square to the pull); flip?: bool (fill to the other side); direction?: in_plane|normal|custom; growth?: [x,y,z] (unitless), {axis: name}, {edge: [x,y,z]} or {sketch, curve} (required with custom, one straight run, no extend or symmetric, thickness perpendicular to wall); extend?: bool (in_plane only: run the curves' open ends on to the body; default false); start_mode?, end_mode?: auto (follow extend), sketch, distance, support; start_offset?, end_offset?: trim along the path in distance mode (negative extends), optional gap in support mode; whole_curves?: bool (default true: in the plane, the wall's side along the curves follows them exactly, one face per spline or ellipse, and the far side too with a depth the body does not cut short; along the normal, both sides are the curves' exact offsets, one face per spline or ellipse on each side; false: they follow samples of the curves, as ribs saved before it keep); symmetric?: bool (grow to both sides of the curves, or of the sketch plane with direction normal; default false); thickness_side?: center|side1|side2 (where the thickness sits relative to the curve or sketch plane; default center, not with direction custom); copies_keep_side?: bool (default true: with direction normal, a mirrored or patterned copy of a one-sided wall grows to the side of the sketch the wall took; false: each copy decides again, as ribs saved before it keep)", feature_common_doc!())),
    CommandSpec::new("solid.web", "Web", crate::checked!("solid.web", web)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("web")
        .contract(&RIB_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("operation?: join (default) or new (keep fitted walls separate); sketch, curves: [open curve ids] (one wall each); thickness; depth? (default: to the next face); fillet? (root radius where each wall meets the part, default 0, only with operation join); draft?: angle (default zero, positive narrows both wall faces along the pull); pull?: X|Y|Z|[x,y,z] (default against growth); thickness_at?: sketch (default) or support (as solid.rib, each wall on the face it grows onto itself); flip?: bool; direction?: in_plane|normal|custom; growth?: vector or reference as solid.rib (required with custom, straight lines only, no extend or symmetric); extend?: bool (in_plane only, as solid.rib; default false); start_mode?, end_mode?: auto (follow extend), sketch, distance, support; start_offset?, end_offset?: trim along the path in distance mode (negative extends), optional gap in support mode; whole_curves?: bool (default true, as solid.rib); symmetric?: bool (grow to both sides of the curves, or of the sketch plane with direction normal; default false); thickness_side?: center|side1|side2 (where the thickness sits relative to the curve or sketch plane; default center, not with direction custom); copies_keep_side?: bool (default true: with direction normal, a mirrored or patterned copy of a one-sided wall grows to the side of the sketch the wall took; false: each copy decides again, as ribs saved before it keep)", feature_common_doc!())),
    CommandSpec::new("solid.emboss", "Emboss", crate::checked!("solid.emboss", emboss)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("emboss")
        .contract(&EMBOSS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("sketch, profiles?; depth; mode?: emboss|deboss; targets?; face?: world point [x,y,z] on the face to emboss: planar, a cylinder wall (on a partial outside wall, a profile running past the wall's edge carries on onto the face there when that face is a rectangle tangent to the wall; the profile must lie within the wall and those faces) or another curved face (inferred when exactly one supported tangent cylinder matches the selected profiles); a point on a ring of faces tangent to each other (a side of flats and rounds) stands for the ring: when the profiles lie on another face of it, that face is taken; offset_x?, offset_y?: length expr (a shift of the profiles along the sketch's x and y before they are laid on the face; the sketch is not changed); angle?: angle expr (a turn of the profiles, counter-clockwise in the sketch, about the middle of their bounds; the offsets are not turned with them)", feature_common_doc!())),
    CommandSpec::new("solid.dome", "Dome", crate::checked!("solid.dome", dome)).begins_edit()
        .at("SOLID", "CREATE")
        .icon("dome")
        .contract(&DOME_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .from_selection(super::model_selection::body_faces)
        .params(concat!(
            "face: [x,y,z] on a planar face, or a face name from model.faces; height: expr (along the face's outward normal); shape?: elliptical|spherical (default elliptical: a quarter ellipse, on a circle a half ellipsoid; spherical: the sphere through the rim and the apex, on a circle); reverse?: bool (cut into the body: not supported yet, refused); body? (the face's body when the name alone does not say)",
            feature_common_doc!(),
        )),
    CommandSpec::new("solid.replace_face", "Replace Face", crate::checked!("solid.replace_face", replace_face)).begins_edit()
        .contract(&REPLACE_FACE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .at("SOLID", "MODIFY")
        .icon("replace_face")
        .params(concat!("faces: [[x,y,z] points on planar faces, or face names from model.faces]; target: plane (XY|XZ|YZ|construction plane|{origin, normal}) | target_face: [x,y,z] on a parallel planar face; body?", feature_common_doc!())),
    CommandSpec::new("solid.align", "Align", crate::checked!("solid.align", align)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("align")
        .contract(&ALIGN_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("bodies: [names]; from: [x,y,z] | \"origin\" | {snap: vertex|edge_mid|face_center|circle_center, at: [x,y,z]} | from_face: [x,y,z] | from_plane: XY|XZ|YZ|plane name or id|{origin, normal} | from_frame: a joint origin as joint.create takes one, or {sketch, point|curve}; to, to_face, to_plane, to_frame: the same (a plane or frame is found again when the design changes: the bodies follow it); a face or face_center faces along its normal, a circle_center along its axis out of its body, a plane or frame along its normal or z, a point, vertex or edge_mid no way; flip?: bool (two facing sides meet, or point the same way; one: flip turns the bodies half round about an axis square to its way; none: flip refused); match_axes?: [tx, ty, tz, rx, ry, rz] (six booleans to match both frames along selected local directions of the From frame); axes?: [x, y, z] (two points only: the world axes the move keeps); angle?: expr (a turn about the target's direction); coaxial?: bool (two round sides, circle_center snaps or frames: the bodies come onto the target's axis, turning the least way, and keep their place along it)", feature_common_doc!())),
    CommandSpec::new("solid.remove", "Remove", crate::checked!("solid.remove", remove)).begins_edit()
        .at("SOLID", "MODIFY")
        .icon("delete")
        .contract(&REMOVE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("bodies: [names] (removed from here on in the timeline)", feature_common_doc!())),
];

fn coil(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.coil", coil_body)
}

fn coil_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.coil";
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let profile_mode = given("sketch");
    if profile_mode {
        if let Some(k) =
            ["diameter", "section_size", "section", "section_position", "start_angle", "end_cut", "closed_start", "closed_end", "ground_ends"]
                .into_iter()
                .find(|k| given(k))
        {
            return Err(bad(cmd, format!("`{k}` does not apply with `sketch`: the section comes from the sketch")));
        }
    } else if given("profiles") {
        return Err(bad(cmd, "`profiles` needs `sketch`"));
    }
    let sketch = if profile_mode { Some(solidcraft_doc::SketchId(super::features::sketch_id(s, p.get("sketch"), cmd, "sketch")?)) } else { None };
    let profiles = match sketch {
        Some(SketchId(id)) => super::features::sketch_profiles(s, p, id, cmd)?,
        None => solidcraft_doc::ProfileSel::All,
    };
    let base = point_param(s, p, "base", cmd)?.unwrap_or_else(|| solidcraft_doc::point_expr(Vec3::ZERO));
    let reference = p.get("axis").is_some_and(|v| {
        super::features::axis_dir_form(v).is_err()
            && (v.as_str().is_some_and(|name| !name.trim().is_empty())
                || v.is_object() && ["origin", "dir", "curve", "edge", "face", "type"].iter().any(|key| v.get(*key).is_some()))
    });
    let (axis, axis_ref) = if let Some(geo) = coil_placed_edge(s, p.get("axis"), cmd)? {
        (solidcraft_doc::dir_expr(Vec3::Z), Some(solidcraft_doc::AxisRef::Model { geo }))
    } else if reference {
        (solidcraft_doc::dir_expr(Vec3::Z), Some(super::features::axis_param(s, sketch.map_or(0, |id| id.0), p, cmd)?))
    } else {
        (axis_expr_param(s, p, cmd)?.0, None)
    };
    // A circular edge, a cylinder or a flat end face picked as the axis gives the diameter when
    // none is typed; the coil then follows it as the model changes.
    let typed_diameter = p.get("diameter").filter(|v| !v.is_null() && v.as_str().is_none_or(|t| !t.trim().is_empty()));
    let picked_diameter = match (&axis_ref, profile_mode || typed_diameter.is_some()) {
        (Some(solidcraft_doc::AxisRef::Model { geo }), false) => coil_picked_diameter(s, geo, cmd)?,
        _ => None,
    };
    let diameter = if profile_mode || picked_diameter.is_some() {
        None
    } else {
        let d = req_expr(cmd, p, "diameter")?;
        check_expr(s, &d, Kind::Length, cmd, "diameter")?;
        Some(d)
    };
    // What the overall height works out from: the typed diameter, else the picked one now.
    let sized;
    let p = match picked_diameter {
        Some(d) => {
            let mut with = p.clone();
            with["diameter"] = serde_json::json!(format!("{d} mm"));
            sized = with;
            &sized
        }
        None => p,
    };
    let turns = match coil_expr(p, "revolutions", cmd)? {
        Some(n) => Some(n),
        None => coil_expr(p, "turns", cmd)?,
    };
    let (height, pitch) = (coil_expr(p, "height", cmd)?, coil_expr(p, "pitch", cmd)?);
    // Each one given is read here: with all three given, a height that can't be read would be
    // dropped without a word.
    for (value, kind, what) in [(&turns, Kind::Unitless, "revolutions"), (&height, Kind::Length, "height"), (&pitch, Kind::Length, "pitch")] {
        if let Some(value) = value {
            check_expr(s, value, kind, cmd, what)?;
        }
    }
    // Closed end turns climb less than the pitch, which the height counts.
    let closed_start = closed_turns(s, p, "closed_start", cmd)?;
    let closed_end = closed_turns(s, p, "closed_end", cmd)?;
    let ground_ends = bool_(p, "ground_ends").unwrap_or(false);
    let has_closed = closed_start.is_some() || closed_end.is_some();
    if has_closed && str_(p, "end_cut").is_some_and(|c| c.eq_ignore_ascii_case("square")) {
        return Err(bad(cmd, "`closed_start` and `closed_end` need axial ends: they do not go with `end_cut: square`"));
    }
    if ground_ends && !has_closed {
        return Err(bad(cmd, "`ground_ends` needs closed turns at an end: give `closed_start` or `closed_end`"));
    }
    let closed_size = if has_closed {
        let size = req_expr(cmd, p, "section_size")?;
        check_expr(s, &size, Kind::Length, cmd, "section_size")?;
        Some(size)
    } else {
        None
    };
    // The height as typed and which of the three were given, kept with the feature so an edit
    // reopens the coil as it was sized (#31021); the overall measure works the height out below.
    let (typed_height, has_turns, has_pitch) = (height.clone(), turns.is_some(), pitch.is_some());
    let height = overall_height(s, p, cmd, profile_mode, height.clone(), pitch.as_ref())?.or(height);
    // The pitch or the revolutions from the height keep the units the lengths were given in.
    let unit = typed_length_unit(s);
    // All three given: the turns and the pitch build the coil, so a height that is not their
    // product would be dropped without a word. Refused when the numbers can be read now.
    // The lengths are read as the feature will build them, a bare number in the design's units
    // (`with_design_unit`), and `height_measure` as `overall_height` reads it, in any letter case.
    if let (Some(n), Some(h), Some(pt)) = (&turns, &height, &pitch)
        && p.get("height_measure").and_then(Value::as_str).is_none_or(|m| matches!(m.to_ascii_lowercase().as_str(), "center_line" | "centre_line"))
        && let (Ok(n), Ok(h), Ok(pt)) = (
            crate::cmd::features::typed_value(&s.doc, n, Kind::Unitless),
            built_length(s, &s.doc.with_design_unit(h, Kind::Length)),
            built_length(s, &s.doc.with_design_unit(pt, Kind::Length)),
        )
        && let Some(climb) = coil_climb(s, n, pt, closed_size.as_ref(), [&closed_start, &closed_end])
        && (climb - h).abs() > 1e-6 * h.abs().max(climb.abs()).max(1e-9)
    {
        let less = if has_closed { ", less what the closed turns climb short of it," } else { "" };
        return Err(bad(
            cmd,
            format!(
                "`revolutions` {n} times `pitch` {pt} mm{less} is {climb} mm, not the `height` {h} mm: give two of `revolutions`, `height` and `pitch`"
            ),
        ));
    }
    // The turns that climb as closed ones do, and how far they climb.
    let closed_climb = closed_size.as_ref().map(|size| {
        let text = |e: &Option<Expr>| e.as_ref().map_or_else(|| "0".to_owned(), |e| solidcraft_doc::expr::without_formula_marker(e).to_string());
        let closed = ClosedTurns::closed_text(&text(&closed_start), &text(&closed_end));
        let [size] = length_operands(s, [(size, &unit)]);
        let climbed = format!("{CLOSED_PITCH} * ({size}) * {closed}");
        (closed, climbed)
    });
    let mut from_height = None;
    let (turns, pitch) = match (turns, height, pitch) {
        (Some(n), _, Some(pt)) => (n, pt),
        (Some(n), Some(h), None) => {
            let [h] = length_operands(s, [(&h, &unit)]);
            let turns = solidcraft_doc::expr::without_formula_marker(&n);
            let pitch = match &closed_climb {
                None => format!("({h}) / ({turns})"),
                Some((closed, climbed)) => format!("(({h}) - {climbed}) / (({turns}) - {closed})"),
            };
            (n.clone(), pitch.into())
        }
        (None, Some(h), Some(pt)) => {
            from_height = Some((h.clone(), pt.clone()));
            let [h, by] = length_operands(s, [(&h, &unit), (&pt, &unit)]);
            let turns = match &closed_climb {
                None => format!("({h}) / ({by})"),
                Some((closed, climbed)) => format!("(({h}) - {climbed}) / ({by}) + {closed}"),
            };
            (turns.into(), pt)
        }
        _ => return Err(bad(cmd, "give two of `revolutions`, `height` and `pitch`")),
    };
    check_expr(s, &turns, Kind::Unitless, cmd, "revolutions")?;
    check_expr(s, &pitch, Kind::Length, cmd, "pitch")?;
    if let Some((h, pt)) = from_height {
        coil_height_refusal(s, p, cmd, &turns, &h, &pt)?;
    }
    // The Size by mode, the height as typed and the measure, kept with the feature so editing
    // reopens the coil as it was made (#31021); absent when revolutions and pitch sized it.
    let size_by = match (typed_height.is_some(), has_turns, has_pitch) {
        (true, false, true) => Some("height_pitch".to_owned()),
        (true, true, false) => Some("height_revolutions".to_owned()),
        _ => None,
    };
    let height_measure = str_(p, "height_measure").is_some_and(|m| m.eq_ignore_ascii_case("overall")).then(|| "overall".to_owned());
    // A bare height means the design's units as it was typed, so it is stored with that unit
    // written in: an edit's field reads a bare number as millimetres otherwise, and would
    // re-derive the turns from a height ten times too small in a cm design.
    let typed_height = typed_height.map(|h| s.doc.with_design_unit(h.as_ref(), Kind::Length).into());
    let sizing =
        (size_by.is_some() || height_measure.is_some()).then_some(solidcraft_doc::CoilSizing { size_by, height: typed_height, height_measure });
    let section_size = if profile_mode {
        None
    } else {
        let size = req_expr(cmd, p, "section_size")?;
        check_expr(s, &size, Kind::Length, cmd, "section_size")?;
        Some(size)
    };
    let section = match str_(p, "section").map(str::to_ascii_lowercase).as_deref() {
        None | Some("circular" | "circle") => solidcraft_doc::CoilSection::Circular,
        Some("square") => solidcraft_doc::CoilSection::Square,
        Some("triangle" | "triangular") => solidcraft_doc::CoilSection::Triangle,
        Some(o) => return Err(bad(cmd, format!("unknown section `{o}` (circular, square or triangle)"))),
    };
    let position = match str_(p, "section_position").map(str::to_ascii_lowercase).as_deref() {
        None | Some("center" | "on" | "on_center") => 0,
        Some("inside") => -1,
        Some("outside") => 1,
        Some(o) => return Err(bad(cmd, format!("unknown section position `{o}` (inside, center or outside)"))),
    };
    let start_angle = coil_expr(p, "start_angle", cmd)?;
    if let Some(a) = &start_angle {
        check_expr(s, a, Kind::Angle, cmd, "start_angle")?;
    }
    let clockwise = bool_(p, "clockwise").unwrap_or(false);
    let end_cut = match str_(p, "end_cut").map(str::to_ascii_lowercase).as_deref() {
        None | Some("axial") => solidcraft_doc::CoilEndCut::Axial,
        Some("square") => solidcraft_doc::CoilEndCut::Square,
        Some(o) => return Err(bad(cmd, format!("unknown end cut `{o}` (axial or square)"))),
    };
    let operation = super::features::operation(p, cmd)?;
    let target_features = super::features::feature_body_refs(s, p, "target_features", cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::Coil {
            base,
            axis,
            axis_ref,
            reversed: super::reversed_param(p, "reversed", cmd)?,
            sketch,
            profiles,
            diameter,
            pitch,
            turns,
            section_size,
            section,
            position,
            start_angle,
            clockwise,
            end_cut,
            closed_start,
            closed_end,
            ground_ends,
            sizing,
            operation,
            targets: string_list(cmd, p, "targets")?.into_iter().map(BodyName).collect(),
            target_features,
        },
    )
}

/// A Coil's closed turns at one end, `key`: a number or an expression, `None` where it is left out or
/// a plain 0.
fn closed_turns(s: &Session, p: &Value, key: &str, cmd: &str) -> Result<Option<Expr>> {
    let Some(turns) = coil_expr(p, key, cmd)? else { return Ok(None) };
    check_expr(s, &turns, Kind::Unitless, cmd, key)?;
    let n = s.doc.eval(&turns, Kind::Unitless).map_err(|e| bad(cmd, format!("{key}: {e}")))?;
    if !(n >= 0.0) {
        return Err(bad(cmd, format!("`{key}` must be 0 or more turns (it was {n})")));
    }
    Ok((n > 0.0 || !solidcraft_doc::expr::is_literal(&turns)).then_some(turns))
}

/// How far a coil of `turns` at `pitch` climbs, its `closed` turns at the start and the end (`size`
/// the section they are closed on) counted as they climb. `None` where a value can't be read now.
fn coil_climb(s: &Session, turns: f64, pitch: f64, size: Option<&Expr>, closed: [&Option<Expr>; 2]) -> Option<f64> {
    let Some(size) = size else { return Some(turns * pitch) };
    let size = built_length(s, &s.doc.with_design_unit(size, Kind::Length)).ok()?;
    let [start, end] = closed.map(|e| e.as_ref().map_or(Some(0.0), |e| s.doc.eval(e, Kind::Unitless).ok()));
    Some(ClosedTurns { start: start?, end: end? }.climb(turns, pitch, size))
}

/// A coil whose revolutions come from its height and pitch is refused when they work out to none:
/// the cause is the height (or its sign against the pitch), not a count the user never gave.
fn coil_height_refusal(s: &Session, p: &Value, cmd: &str, turns: &Expr, height: &Expr, pitch: &Expr) -> Result<()> {
    // The lengths as the coil reads them: a bare number is in the design's units, as in the turns above.
    let unit = typed_length_unit(s);
    let [height, pitch] = length_operands(s, [(height, &unit), (pitch, &unit)]);
    let (Ok(n), Ok(h), Ok(pt)) = (s.doc.eval(turns, Kind::Unitless), built_length(s, &height), built_length(s, &pitch)) else { return Ok(()) };
    if n > 0.0 {
        return Ok(());
    }
    let overall = str_(p, "height_measure").is_some_and(|m| m.eq_ignore_ascii_case("overall"));
    let square = str_(p, "end_cut").is_some_and(|c| c.eq_ignore_ascii_case("square"));
    Err(bad(
        cmd,
        match (h > 0.0, overall) {
            (false, false) => format!("the coil's height must be more than 0 mm (`height` is {h} mm)"),
            (false, true) if square => format!(
                "the coil's overall height must be more than the section's extent along the axis, which square ends and the pitch decide (the overall height less that extent, the height its turns climb, is {h} mm)"
            ),
            (false, true) => format!(
                "the coil's overall height must be more than its section size (the overall height less the section size, the height its turns climb, is {h} mm)"
            ),
            (true, _) => format!("`height` ({h} mm) and `pitch` ({pt} mm) must have the same sign: their quotient is the revolutions, here {n}"),
        },
    ))
}

/// A Coil's optional expression `k`: left out, null or blank text is none; any other value that is
/// not a number in range or an expression is refused, naming `k`, rather than taken as left out.
fn coil_expr(p: &Value, k: &str, cmd: &str) -> Result<Option<Expr>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.trim().is_empty() => Ok(None),
        given => expr(p, k).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` {}", expr_problem(given)))),
    }
}

fn curves_param(p: &Value, cmd: &str) -> Result<Vec<String>> {
    let c = string_list(cmd, p, "curves")?;
    if c.is_empty() || c.len() > 1000 {
        return Err(bad(cmd, "`curves` must list 1…1000 sketch curve ids"));
    }
    Ok(c)
}

fn rib_like(s: &mut Session, p: &Value, cmd: &str, web: bool) -> Result<Value> {
    let sketch = feature_sketch(s, p, cmd)?;
    let curves = curves_param(p, cmd)?;
    {
        let st = s.model.state();
        let ss = st.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
        if let Some(c) = curves.iter().find(|c| ss.sketch.curve_index(c).is_none()) {
            return Err(bad(cmd, format!("no curve `{c}` in the sketch")));
        }
    }
    let thickness = req_expr(cmd, p, "thickness")?;
    check_expr(s, &thickness, Kind::Length, cmd, "thickness")?;
    // Given as no number or expression (past 1e9, `true`, a list), it is refused, never read as left out.
    let depth = optional_expr(p, "depth", cmd)?;
    let fillet = optional_expr(p, "fillet", cmd)?;
    if let Some(e) = &fillet {
        check_expr(s, e, Kind::Length, cmd, "fillet")?;
    }
    if let Some(d) = &depth {
        check_expr(s, d, Kind::Length, cmd, "depth")?;
    }
    let draft = optional_expr(p, "draft", cmd)?;
    if let Some(d) = &draft {
        check_expr(s, d, Kind::Angle, cmd, "draft")?;
    }
    let pull = p
        .get("pull")
        .filter(|v| !v.is_null())
        .map(super::axis_dir_form)
        .transpose()
        .map_err(|_| bad(cmd, crate::schema::features_more::RIB_PULL_MESSAGE))?
        .map(Dir);
    if pull.is_some() && draft.is_none() {
        return Err(bad(cmd, "a pull direction needs a draft angle"));
    }
    let thickness_at = match p.get("thickness_at").filter(|v| !v.is_null()) {
        None => RibThicknessAt::Sketch,
        Some(v) => match v.as_str() {
            Some("sketch") => RibThicknessAt::Sketch,
            Some("support") => RibThicknessAt::Support,
            _ => return Err(bad(cmd, "`thickness_at` must be sketch or support")),
        },
    };
    let flip = bool_(p, "flip").unwrap_or(false);
    let direction = str_(p, "direction").map(str::to_ascii_lowercase);
    let normal = direction.as_deref() == Some("normal");
    let growth = match direction.as_deref() {
        Some("custom") => {
            let raw = p
                .get("growth")
                .filter(|v| !v.is_null())
                .ok_or_else(|| bad(cmd, "a custom direction needs `growth`: [x,y,z], a straight edge, a sketch line or an axis"))?;
            Some(if raw.is_array() || ["x", "y", "z"].iter().any(|key| raw.get(*key).is_some()) {
                let dir = crate::params::direction3(raw).ok_or_else(|| bad(cmd, "`growth` must be a direction [x, y, z] of numbers"))?;
                RibGrowth::Vector { dir: Dir(dir) }
            } else {
                let state = s.world_state()?;
                let line = super::construct::geo_in(s, Some(raw), cmd, "growth", &state)?;
                RibGrowth::Reference { line: solidcraft_doc::ObjectRef(line) }
            })
        }
        None | Some("in_plane" | "plane" | "normal") => {
            if p.get("growth").is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, "`growth` requires `direction: custom`"));
            }
            None
        }
        Some(o) => return Err(bad(cmd, format!("unknown direction `{o}` (in_plane, normal or custom)"))),
    };
    // Opt-in (#13019): without `extend` a rib ends where its curves end, as before.
    let extend = bool_(p, "extend").unwrap_or(false);
    let symmetric = bool_(p, "symmetric").unwrap_or(false);
    let thickness_side = match str_(p, "thickness_side").map(str::to_ascii_lowercase).as_deref() {
        None | Some("center" | "centre" | "centered" | "centred" | "symmetric") => RibThicknessSide::Center,
        Some("side1" | "side_1" | "one_side") => RibThicknessSide::Side1,
        Some("side2" | "side_2" | "other_side") => RibThicknessSide::Side2,
        Some(o) => return Err(bad(cmd, format!("unknown thickness side `{o}` (center, side1 or side2)"))),
    };
    let whole_curves = match p.get("whole_curves").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`whole_curves` must be true or false"))?,
    };
    let end = |mode_key: &str, offset_key: &str| -> Result<_> {
        let mode = match p.get(mode_key) {
            None => RibEndMode::Auto,
            Some(v) => match v.as_str() {
                Some("auto") => RibEndMode::Auto,
                Some("sketch") => RibEndMode::Sketch,
                Some("distance") => RibEndMode::Distance,
                Some("support") => RibEndMode::Support,
                _ => return Err(bad(cmd, format!("`{mode_key}` must be auto, sketch, distance or support"))),
            },
        };
        let offset = optional_expr(p, offset_key, cmd)?;
        if let Some(value) = &offset {
            if !matches!(mode, RibEndMode::Distance | RibEndMode::Support) {
                return Err(bad(cmd, format!("`{offset_key}` needs distance or support mode")));
            }
            check_expr(s, value, Kind::Length, cmd, offset_key)?;
        } else if mode == RibEndMode::Distance {
            return Err(bad(cmd, format!("distance mode needs `{offset_key}`")));
        }
        Ok((mode, offset))
    };
    let (start_mode, start_offset) = end("start_mode", "start_offset")?;
    let (end_mode, end_offset) = end("end_mode", "end_offset")?;
    let copies_keep_side = match p.get("copies_keep_side").filter(|v| !v.is_null()) {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`copies_keep_side` must be true or false"))?,
    };
    let new_body = match p.get("operation") {
        None => false,
        Some(Value::String(op)) if op.eq_ignore_ascii_case("join") => false,
        Some(Value::String(op)) if op.eq_ignore_ascii_case("new") => true,
        Some(Value::String(op)) => return Err(bad(cmd, format!("unknown operation `{}` (join or new)", op.to_ascii_lowercase()))),
        Some(_) => return Err(bad(cmd, "operation must be join or new")),
    };
    let mut reply = add_feature(
        s,
        p,
        FeatureKind::Rib {
            new_body,
            draft,
            pull,
            thickness_at,
            sketch: SketchId(sketch),
            curves,
            thickness,
            depth,
            fillet,
            flip,
            web,
            normal,
            growth,
            extend,
            start_mode,
            start_offset,
            end_mode,
            end_offset,
            whole_curves,
            symmetric,
            thickness_side,
            copies_keep_side,
        },
    )?;
    // Said here, not by the feature: designs saved from the window can hold `extend` on a rib along
    // the normal, from a switch the window hides there.
    if normal && extend {
        append_reply_warning(
            &mut reply,
            "`extend` not used: the wall grows along the sketch's normal, and only one with direction in_plane runs its ends on",
        );
    }
    Ok(reply)
}

fn rib(s: &mut Session, p: &Value) -> Result<Value> {
    rib_like(s, p, "solid.rib", false)
}

fn web(s: &mut Session, p: &Value) -> Result<Value> {
    rib_like(s, p, "solid.web", true)
}

/// `solid.dome`: a dome on one planar face of a body (#19532). The face is a point on it or a
/// name, found on the body as `solid.shell`'s faces are.
fn dome(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.dome";
    let raw = p.get("face").ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on the face or a face name"))?;
    let face = super::face::face_ref(s, raw, str_(p, "body"), cmd)?;
    let picked = super::face::faces_body(s, p, std::slice::from_ref(raw), &[face]);
    let height = req_expr(cmd, p, "height")?;
    check_expr(s, &height, Kind::Length, cmd, "height")?;
    let shape = match str_(p, "shape").map(str::to_ascii_lowercase).as_deref() {
        None | Some("elliptical") => DomeShape::Elliptical,
        Some("spherical") => DomeShape::Spherical,
        Some(m) => return Err(bad(cmd, format!("unknown shape `{m}` (elliptical or spherical)"))),
    };
    let reverse = bool_(p, "reverse").unwrap_or(false);
    add_face_feature(&picked, s, p, FeatureKind::Dome { face: FacePick(face), height, shape, reverse, body: picked.body.clone().map(BodyName) })
}

fn emboss(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.emboss";
    let sketch = feature_sketch(s, p, cmd)?;
    let profiles = super::features::sketch_profiles(s, p, sketch, cmd)?;
    let depth = req_expr(cmd, p, "depth")?;
    check_expr(s, &depth, Kind::Length, cmd, "depth")?;
    // #20386: where the profiles go, apart from where the sketch has them.
    let placement = EmbossPlacement {
        offset_x: placement_expr(s, p, "offset_x", Kind::Length)?,
        offset_y: placement_expr(s, p, "offset_y", Kind::Length)?,
        angle: placement_expr(s, p, "angle", Kind::Angle)?,
    };
    let deboss = match str_(p, "mode").map(str::to_ascii_lowercase).as_deref() {
        None | Some("emboss") => false,
        Some("deboss") => true,
        Some(m) => return Err(bad(cmd, format!("unknown mode `{m}` (emboss or deboss)"))),
    };
    let mut targets = string_list(cmd, p, "targets")?;
    let mut target_features = super::features::feature_body_refs(s, p, "target_features", cmd)?;
    let search_targets = super::features::resolved_body_names(s, &targets, &target_features);
    if !target_features.is_empty() && search_targets.is_empty() {
        return Err(bad(cmd, "selected target features currently have no bodies"));
    }
    // Why the round the text lies on refused it, when the picked face is kept instead (#21423).
    let mut round_refusal = None;
    let face = if let Some(value) = p.get("face") {
        let local = vec3(value).ok_or_else(|| bad(cmd, "`face` must be a finite point [x,y,z]"))?;
        let at = solidcraft_doc::apply_point(&s.active_component_frame(), local);
        let state = s.world_state()?;
        let (selected, index) = emboss_face_at(&state.bodies, &search_targets, at, local, cmd)?;
        let name = selected.definition_name();
        let body = &selected.body;
        if targets.len() > 1 {
            return Err(bad(cmd, "an emboss on a selected face needs one target body"));
        }
        // Viewport picks lie on tessellated chords: certify their distance and store the point
        // on the exact surface for later replay.
        let at = solidcraft_feature_plastic::emboss::emboss_anchor(body, index, at).map_err(|e| bad(cmd, e.to_string()))?;
        let at = match ring_face_under_text(s, sketch, &profiles, &placement, &depth, deboss, selected, index)? {
            RingPick::Under(under) => under,
            RingPick::Keep => at,
            RingPick::Refused(why) => {
                round_refusal = Some(why);
                at
            }
        };
        let face = emboss_selection(s, selected, at)?;
        check_emboss_positions(s, sketch, selected, &face)?;
        targets = vec![name.to_owned()];
        target_features.clear();
        Some(face)
    } else {
        let inferred = infer_emboss_selection(s, sketch, &profiles, &placement, &depth, deboss, &search_targets)?;
        if let Some(face) = &inferred {
            targets = vec![face.body.0.clone()];
            target_features.clear();
        }
        inferred
    };
    let EmbossPlacement { offset_x, offset_y, angle } = placement;
    let built = add_feature(
        s,
        p,
        FeatureKind::Emboss {
            sketch: SketchId(sketch),
            profiles,
            depth,
            deboss,
            targets: targets.into_iter().map(BodyName).collect(),
            target_features,
            face,
            offset_x,
            offset_y,
            angle,
        },
    );
    let checked = built.and_then(|reply| {
        if let Some(made) = reply.get("feature").and_then(Value::as_u64) {
            // An edit runs this command beside the Emboss it edits.
            let old = s.redefining.and_then(|id| s.doc.feature(id)).cloned();
            refuse_emboss_apart(s, made, old)?;
        }
        Ok(reply)
    });
    checked.map_err(|e| with_round_refusal(e, round_refusal))
}

/// Refuses the Emboss `id`, just made or edited and built, whose raised profile stands apart from the
/// bodies it joins (#34357). `old` is the Emboss before the edit: one that already stood apart, as a
/// design saved by an older version may hold, can still have its depth or its text changed.
pub(super) fn refuse_emboss_apart(s: &Session, id: u64, old: Option<solidcraft_doc::Feature>) -> Result<()> {
    let apart = |s: &Session, id: u64| {
        s.doc.feature(id).filter(|f| matches!(f.kind, FeatureKind::Emboss { deboss: false, .. }))?;
        let built = s.model.result(id).filter(|r| r.error.is_none() && !r.skipped)?;
        solidcraft_doc::emboss_apart(&s.model.state_before(id), &built.state)
    };
    let Some(why) = apart(s, id) else { return Ok(()) };
    if let Some(mut old) = old {
        // Built again as it was, at its place: the model shown may not hold the steps before it.
        let old_id = old.id;
        old.suppressed = false;
        let mut before = s.scratch();
        let doc = before.doc_mut();
        doc.features.retain(|f| f.id != id || id == old_id);
        if let Some(slot) = doc.feature_mut(old_id) {
            *slot = old;
        }
        doc.marker = doc.feature_index(old_id).map(|at| at.saturating_add(1));
        before.refresh();
        if apart(&before, old_id).is_some() {
            return Ok(());
        }
    }
    Err(EngineError::Other(why))
}

/// The body and face an Emboss `face` point picks (#23361): the face of a target body nearest the
/// point by exact distance, when it lies within two display chords of it. The dialog sends a
/// point on a displayed triangle, which on a curved face lies up to one chord off the surface;
/// the second chord is the margin. A point farther off is refused naming the nearest face.
fn emboss_face_at<'a>(
    bodies: &'a solidcraft_doc::BodySlice,
    targets: &[String],
    at: Vec3,
    local: Vec3,
    cmd: &str,
) -> Result<(&'a solidcraft_doc::ModelBody, usize)> {
    let mut candidates = Vec::new();
    // The nearest face off the point: (distance, body), for the error when none holds it.
    let mut nearest: Option<(f64, &str)> = None;
    for body in bodies {
        let definition = body.definition_name();
        if !targets.is_empty() && !targets.iter().any(|n| n == definition || n == &body.name) {
            continue;
        }
        // By exact distance (#23361). A mesh body has no faces to emboss: it gives none.
        let closest = body.body.nearest_face(at);
        match closest {
            Some((distance, index)) if distance < 2.0 * (body.body.size() * 1e-3).max(1e-3) => candidates.push((body, index)),
            Some((distance, _)) if nearest.is_none_or(|(d, _)| distance < d) => nearest = Some((distance, body.name.as_str())),
            _ => {}
        }
    }
    // #392: say what is wrong with the point, not only that it picks no single face.
    let point = format!("[{}, {}, {}]", local.x, local.y, local.z);
    match (candidates.as_slice(), nearest) {
        ([], Some((d, body))) => {
            return Err(bad(cmd, format!("`face` {point} lies on no face: the nearest, on `{body}`, is {d:.3} mm away; give a point on the face")));
        }
        ([], None) => return Err(bad(cmd, format!("`face` {point} lies on no face of the target bodies"))),
        ([_], _) => {}
        (more, _) => {
            let names: Vec<&str> = more.iter().map(|(b, _)| b.name.as_str()).collect();
            return Err(bad(cmd, format!("`face` {point} lies on faces of {} bodies ({}): name one in `targets`", names.len(), names.join(", "))));
        }
    }
    candidates.first().copied().ok_or_else(|| bad(cmd, "no target face"))
}

/// An Emboss the picked face refused, said with the reason the round the text lies on gave
/// instead (#21423): the picked face's own refusal ("not fitting") hides the change the text
/// needs. Any other error, a parameter's or the kernel's, is kept as it is.
fn with_round_refusal(e: EngineError, why: Option<String>) -> EngineError {
    let by_face = matches!(e, EngineError::Other(_) | EngineError::Feature(_) | EngineError::RefusedFaces(_))
        && solidcraft_feature_plastic::emboss::refused_by_picked_face(&e.to_string());
    match why {
        Some(why) if by_face => {
            bad("solid.emboss", format!("{why}: the text lies on the round wall its sketch is tangent to, not on the picked face"))
        }
        _ => e,
    }
}

/// Where an Emboss puts its profiles, apart from where their sketch has them (#20386): a shift
/// along the sketch's x and y and a turn about the middle of their bounds, each left out or an
/// expression.
struct EmbossPlacement {
    offset_x: Option<Expr>,
    offset_y: Option<Expr>,
    angle: Option<Expr>,
}

/// An Emboss placement input: an expression of `kind`, or `None` when the call leaves it out or
/// gives `null`. A value given that isn't a number or an expression is refused rather than read
/// as left out.
fn placement_expr(s: &Session, p: &Value, key: &str, kind: Kind) -> Result<Option<Expr>> {
    let Some(given) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let e = expr(p, key).ok_or_else(|| bad("solid.emboss", format!("`{key}` {}", expr_problem(Some(given)))))?;
    check_expr(s, &e, kind, "solid.emboss", key)?;
    Ok(Some(e))
}

impl EmbossPlacement {
    /// `regions` as the feature will lay them on its face (`solidcraft_doc::emboss_placement`),
    /// with the values the inputs give now. A bare length reads in the design's unit, as it is
    /// saved.
    fn place(&self, s: &Session, regions: Vec<cad_values::Region2>) -> Result<Vec<cad_values::Region2>> {
        let cmd = "solid.emboss";
        let now = |e: &Option<Expr>, kind: Kind| match e {
            Some(e) => crate::cmd::features::typed_value(&s.doc, &s.doc.with_design_unit(e, kind), kind).map_err(|err| bad(cmd, err.to_string())),
            None => Ok(0.0),
        };
        let shift = cad_values::Vec2::new(now(&self.offset_x, Kind::Length)?, now(&self.offset_y, Kind::Length)?);
        solidcraft_doc::emboss_placement(regions, shift, now(&self.angle, Kind::Angle)?).map_err(|e| bad(cmd, e.to_string()))
    }
}

fn emboss_selection(s: &Session, selected: &solidcraft_doc::ModelBody, at: Vec3) -> Result<solidcraft_doc::EmbossFace> {
    let cmd = "solid.emboss";
    let name = selected.definition_name();
    let original = s.model.state();
    let owner = s.doc.model_body_component(selected);
    let paths: Vec<_> = s
        .doc
        .placements()
        .into_iter()
        .filter(|(comp, path, _)| *comp == owner && s.doc.world_body_name(&original, name, owner, path) == selected.name)
        .map(|(_, path, _)| path)
        .collect();
    if paths.len() != 1 {
        return Err(bad(cmd, "the selected body's placement is ambiguous"));
    }
    let path = paths.into_iter().next().ok_or_else(|| bad(cmd, "selected placement"))?;
    let author_path = s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component));
    if path.len() > 64 || author_path.len() > 64 {
        return Err(bad(cmd, "the selected placement is too deep"));
    }
    let inverse = solidcraft_doc::mat_inverse(&s.active_component_frame()).ok_or_else(|| bad(cmd, "invalid active frame"))?;
    Ok(solidcraft_doc::EmbossFace { body: name.into(), at: FacePick(solidcraft_doc::apply_point(&inverse, at)), path, author_path })
}

fn check_emboss_positions(s: &Session, sketch: u64, body: &solidcraft_doc::ModelBody, face: &solidcraft_doc::EmbossFace) -> Result<()> {
    let cmd = "solid.emboss";
    let owner = s.doc.model_body_component(body);
    let sketch_owner = s.doc.feature(sketch).map(|f| f.component).ok_or_else(|| bad(cmd, "profile sketch no longer exists"))?;
    let sketch_path = if sketch_owner == owner {
        face.path.clone()
    } else if sketch_owner == s.active_component {
        face.author_path.clone()
    } else {
        s.doc.first_path(sketch_owner)
    };
    if face.path.iter().chain(&face.author_path).chain(&sketch_path).any(|id| s.pending_moves.contains_key(id)) {
        return Err(bad(cmd, "capture pending source, author and profile positions with Capture Position before an emboss on a face"));
    }
    Ok(())
}

/// Where on the picked face's tangent ring the text lies, when that is another face of the ring
/// (#22845): a point on that face, which the Emboss takes as if it had been picked. A part's side
/// is often one ring of faces tangent to each other (flats joined by rounds), and a pick anywhere
/// on it stands for the ring. The face the text lies on is the one an Emboss with no face finds: a
/// flat face holding every profile ([`flat_face_holding_profiles`]), else the cylinder wall the
/// sketch is tangent to ([`solidcraft_feature_plastic::emboss::infer_cylinder_emboss`]); the ring is the kernel's
/// ([`solidcraft_kernel::tangent_face_chain_of_faces`]), across edges smooth within
/// [`solidcraft_geom::TANGENT_CHAIN`], as a tangent chain of faces is shown.
///
/// [`RingPick::Keep`] keeps the pick as it is: the text lies on the picked face, or on a face off
/// its ring, or on none; the picked face is flat and square to the sketch's normal (the text is
/// projected onto it, as before); the body is a mesh. A round the text lies on that refuses it
/// keeps the pick too, so the Emboss is built, or refused, as it was before; only the reason the
/// round gave comes back ([`RingPick::Refused`]), for a refusal on the picked face to say.
#[allow(clippy::too_many_arguments)]
fn ring_face_under_text(
    s: &Session,
    sketch: u64,
    profiles: &solidcraft_doc::ProfileSel,
    placement: &EmbossPlacement,
    depth: &str,
    deboss: bool,
    selected: &solidcraft_doc::ModelBody,
    picked: usize,
) -> Result<RingPick> {
    let cmd = "solid.emboss";
    let body = &selected.body;
    if body.is_mesh() {
        return Ok(RingPick::Keep);
    }
    let world = s.world_state()?;
    let plane = world.sketch(sketch).ok_or_else(|| bad(cmd, "the profile sketch is not displayed"))?.plane;
    if matches!(body.face_square_level(picked, plane.normal(), plane.origin), Ok(Some(_))) {
        return Ok(RingPick::Keep);
    }
    let original = s.model.state();
    let ss = original.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
    let regions = placement.place(s, solidcraft_doc::select_profiles(ss, profiles).map_err(|e| bad(cmd, e.to_string()))?)?;
    let d = built_length(s, &s.doc.with_design_unit(depth, Kind::Length)).map_err(|e| bad(cmd, e.to_string()))?;
    let under = match flat_face_holding_profiles(body, &plane, &regions) {
        Some(found) => Some(found),
        None => match solidcraft_feature_plastic::emboss::infer_cylinder_emboss(body, &plane, &regions, if deboss { -d } else { d }) {
            Ok(found) => found,
            Err(why) => return Ok(RingPick::Refused(why.to_string())),
        },
    };
    let Some((face, at)) = under.filter(|(face, _)| *face != picked) else { return Ok(RingPick::Keep) };
    let ring = solidcraft_kernel::tangent_face_chain_of_faces(body, &[picked], solidcraft_geom::TANGENT_CHAIN).unwrap_or_default();
    Ok(if ring.contains(&face) { RingPick::Under(at) } else { RingPick::Keep })
}

/// What [`ring_face_under_text`] makes of an Emboss's picked face.
enum RingPick {
    /// The pick stays as it is.
    Keep,
    /// A point on the ring's face under the text, taken as if it had been picked.
    Under(Vec3),
    /// The pick stays, and the round the text lies on refused the text for this reason.
    Refused(String),
}

fn infer_emboss_selection(
    s: &Session,
    sketch: u64,
    profiles: &solidcraft_doc::ProfileSel,
    placement: &EmbossPlacement,
    depth: &str,
    deboss: bool,
    targets: &[String],
) -> Result<Option<solidcraft_doc::EmbossFace>> {
    let cmd = "solid.emboss";
    let original = s.model.state();
    let ss = original.sketch(sketch).ok_or_else(|| bad(cmd, "the sketch is not evaluated"))?;
    // The wall is the one the profiles lie on once the Emboss has placed them (#20386).
    let regions = placement.place(s, solidcraft_doc::select_profiles(ss, profiles).map_err(|e| bad(cmd, e.to_string()))?)?;
    let sketch_owner = s.doc.feature(sketch).map(|f| f.component).ok_or_else(|| bad(cmd, "profile sketch no longer exists"))?;
    let d = built_length(s, &s.doc.with_design_unit(depth, Kind::Length)).map_err(|e| bad(cmd, e.to_string()))?;
    let world = s.world_state()?;
    let placed = s.placed_document();
    let mut chosen = None;
    // The rounds the sketch touches on their edge, beside the flat face the profiles run off.
    let mut beside_flat = Vec::new();
    let mut faces = 0usize;
    for selected in &world.bodies {
        let name = selected.definition_name();
        if !targets.is_empty() && !targets.iter().any(|n| n == name || n == &selected.name) {
            continue;
        }
        let raw = original.body(name).ok_or_else(|| bad(cmd, "target definition no longer exists"))?;
        faces = faces.saturating_add(raw.body.face_count());
        if faces > 50_000 {
            return Err(bad(cmd, "cylinder target search exceeds face work limit"));
        }
        if !solidcraft_feature_plastic::emboss::has_cylinder_emboss_wall(&raw.body).map_err(|e| bad(cmd, e.to_string()))? {
            continue;
        }
        let mut face = emboss_selection(s, selected, Vec3::ZERO)?;
        let body_frame = face.body_frame(&placed, raw).map_err(|e| bad(cmd, e.to_string()))?;
        let inverse = solidcraft_doc::mat_inverse(&body_frame).ok_or_else(|| bad(cmd, "invalid cylinder body frame"))?;
        let displayed = world.sketch(sketch).ok_or_else(|| bad(cmd, "the profile sketch is not displayed"))?;
        let plane = cad_values::Plane::new(
            solidcraft_doc::apply_point(&inverse, displayed.plane.origin),
            solidcraft_doc::apply_vector(&inverse, displayed.plane.x),
            solidcraft_doc::apply_vector(&inverse, displayed.plane.y),
        )
        .ok_or_else(|| bad(cmd, "invalid cylinder sketch frame"))?;
        // Profiles drawn on one flat face of this body are raised from it like any emboss with
        // no face, not taken as a wrap onto a round beside it (#21195).
        if flat_face_holding_profiles(&raw.body, &plane, &regions).is_some() {
            continue;
        }
        if let Some((_, at, on_edge)) =
            solidcraft_feature_plastic::emboss::infer_unpicked_cylinder_emboss(&raw.body, &plane, &regions, if deboss { -d } else { d })
                .map_err(|e| bad(cmd, e.to_string()))?
        {
            let ready = face
                .sketch_frame(&placed, s.active_component, sketch_owner, raw)
                .map_err(|e| bad(cmd, e.to_string()))
                .and_then(|_| check_emboss_positions(s, sketch, selected, &face));
            // A round the sketch touches on its edge only is never the reason to refuse: where it
            // cannot be the target, the profiles are raised flat (#21420).
            if on_edge {
                if ready.is_ok() {
                    beside_flat.push((face, body_frame, at));
                }
                continue;
            }
            ready?;
            let author_inverse = solidcraft_doc::mat_inverse(&s.active_component_frame()).ok_or_else(|| bad(cmd, "invalid author frame"))?;
            face.at = FacePick(solidcraft_doc::apply_point(&solidcraft_doc::mat_mul(&author_inverse, &body_frame), at));
            if chosen.is_some() {
                return Err(bad(cmd, "multiple tangent cylinders match the selected profiles; select a target face or body"));
            }
            chosen = Some(face);
        }
    }
    if chosen.is_none() && beside_flat.len() == 1 {
        for (mut face, body_frame, at) in beside_flat {
            let author_inverse = solidcraft_doc::mat_inverse(&s.active_component_frame()).ok_or_else(|| bad(cmd, "invalid author frame"))?;
            face.at = FacePick(solidcraft_doc::apply_point(&solidcraft_doc::mat_mul(&author_inverse, &body_frame), at));
            chosen = Some(face);
        }
    }
    Ok(chosen)
}
/// Points along the profiles' outlines and holes checked by [`flat_face_holding_profiles`],
/// at most: past this the profiles are left to the wall search, as before #21195.
const FLAT_FACE_POINTS_MAX: usize = 20_000;

/// The flat face of `body` that holds every profile, with a point of a profile on it: a face in
/// the sketch's `plane` (the kernel's [`solidcraft_kernel::Body::face_square_level`], at the
/// face's own tolerance) that every sampled point of every profile's outline and holes lies on
/// (one call of [`solidcraft_kernel::Body::classify_points_with_normals`] naming that face). The
/// kernel decides both; this only chooses which face to ask about. A stopgap until Emboss chooses
/// its target in one place (#21423).
///
/// Only the outlines and holes are sampled, not the area inside them: a profile whose outline
/// lies on the face while its inside crosses a hole in the face is still taken.
fn flat_face_holding_profiles(body: &solidcraft_kernel::Body, plane: &cad_values::Plane, regions: &[cad_values::Region2]) -> Option<(usize, Vec3)> {
    use solidcraft_kernel::points::{ClassifiedPoint, PointNormalFace};
    if body.is_mesh() {
        return None;
    }
    let mut points = Vec::new();
    for region in regions {
        for ring in std::iter::once(&region.outer).chain(&region.holes) {
            for p in ring.polyline(1e-4) {
                if points.len() >= FLAT_FACE_POINTS_MAX {
                    return None;
                }
                points.push(plane.to_world(p));
            }
        }
    }
    let first = *points.first()?;
    (0..body.face_count())
        .find(|&face| {
            // In the sketch's plane: square to its normal, at no distance from its origin.
            let Ok(Some(level)) = body.face_square_level(face, plane.normal(), plane.origin) else { return false };
            if level.level.abs() > level.tolerance {
                return false;
            }
            // A point off the face is refused as an argument; any refusal leaves the face out, so
            // the profiles go on to the wall search as before rather than failing here.
            body.classify_points_with_normals(&points, Some(PointNormalFace::Index(face)))
                .is_ok_and(|classes| classes.iter().all(|c| matches!(c, ClassifiedPoint::On { face: f, .. } if *f == face)))
        })
        .map(|face| (face, first))
}

fn face_points(s: &Session, p: &Value, k: &str, cmd: &str) -> Result<Vec<Vec3>> {
    let a = p.get(k).and_then(Value::as_array).ok_or_else(|| bad(cmd, format!("`{k}` must list points [x, y, z] or face names")))?;
    if a.is_empty() || a.len() > 1000 {
        return Err(bad(cmd, format!("`{k}` must list 1…1000 points")));
    }
    a.iter().map(|v| super::face::face_ref(s, v, str_(p, "body"), cmd)).collect()
}

fn replace_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.replace_face";
    let faces = face_points(s, p, "faces", cmd)?;
    let refs = p.get("faces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    // The body first: a face flush with another body's is looked up on that body alone.
    let picked = super::face::faces_body(s, p, refs, &faces);
    for (i, f) in faces.iter().enumerate() {
        if super::face::face_normal_in(s, *f, picked.lookup()).is_none() {
            if super::face::no_face_at(s, *f, picked.lookup()) {
                let on = picked.lookup().map_or_else(|| "a body".to_string(), |b| format!("`{b}`"));
                // The point as the caller gave it: a pick on a placed part was mapped into its frame.
                let nth = faces[..i].iter().filter(|q| **q == *f).count();
                let at = crate::frames::picked_world(*f, nth).unwrap_or(*f);
                return Err(bad(cmd, format!("no face of {on} at {at}")));
            }
            return Err(bad(cmd, "not supported yet: replacing a face that is not planar"));
        }
    }
    let target = match p.get("target_face").and_then(vec3) {
        Some(tp) => {
            let n = super::face::target_face_normal(s, tp, picked.lookup()).map_err(|why| bad(cmd, why))?;
            face_plane(None, Some((tp, n))).ok_or_else(|| bad(cmd, "the target face's plane"))?
        }
        None => plane_param(s, p.get("target"), cmd)?,
    };
    let body = picked.body.clone().map(BodyName);
    super::features::add_face_feature(&picked, s, p, FeatureKind::ReplaceFace { faces: faces.into_iter().map(FacePick).collect(), target, body })
}

/// What `solid.align` says when `axes` is not three booleans, or when none is true.
pub(crate) const AXES_SHAPE: &str = "`axes` must be [x, y, z] booleans";
pub(crate) const AXES_NONE: &str = "`axes` must enable at least one of X, Y and Z";

/// `axes` as `solid.align` reads it: three booleans, one per world axis, at least one of them
/// true; the message is the handler's.
pub(crate) fn axes_mask(v: &Value) -> std::result::Result<[bool; 3], &'static str> {
    let a = v.as_array().filter(|a| a.len() == 3).ok_or(AXES_SHAPE)?;
    let mut mask = [false; 3];
    for (slot, v) in mask.iter_mut().zip(a) {
        *slot = v.as_bool().ok_or(AXES_SHAPE)?;
    }
    if !mask.iter().any(|on| *on) {
        return Err(AXES_NONE);
    }
    Ok(mask)
}

/// `axes`: three booleans, one per world axis, for a point-to-point Align.
/// `None` when the call does not restrict the move.
fn axes_param(p: &Value, cmd: &str) -> Result<Option<[bool; 3]>> {
    let Some(v) = p.get("axes").filter(|v| !v.is_null()) else { return Ok(None) };
    let mask = axes_mask(v).map_err(|why| bad(cmd, why))?;
    Ok((mask != [true; 3]).then_some(mask))
}

/// The kinds of snap point an Align side takes.
/// `coaxial` takes two round sides.
pub(crate) const COAXIAL_NEEDS: &str = "`coaxial` lines up two round picks: give each side as a circle_center snap or a frame";

pub(crate) const SNAP_KINDS: [&str; 4] = ["vertex", "edge_mid", "face_center", "circle_center"];

/// An Align side given as a point (`from` or `to`), as the handler reads it.
pub(crate) enum SidePoint {
    /// The text `origin` (any case): the world origin.
    Origin,
    /// `{snap?, at}`: the nearest `snap` (vertex unless the object says another) to `at`.
    Snap { at: Vec3, kind: String },
    /// `[x, y, z]`.
    Point(Vec3),
}

/// The side `pk` (`from` or `to`) as a point, with the handler's message when it is none of the
/// forms; `fk` is the face key beside it (`from_face`).
pub(crate) fn side_point(v: Option<&Value>, pk: &str, fk: &str) -> std::result::Result<SidePoint, String> {
    // `[x, y, z]`, which reads no coordinate 1e9 mm or more out: that is said, not taken for no point.
    let point = |v: &Value| {
        let far = v.as_array().is_some_and(|a| a.len() == 3 && a.iter().any(|c| c.as_f64().is_some_and(|c| c.abs() >= 1e9)));
        if far { Err(format!("`{pk}` must lie within 1e9 mm of the origin")) } else { Ok(vec3(v)) }
    };
    // The origin point.
    if v.and_then(Value::as_str).is_some_and(|o| o.eq_ignore_ascii_case("origin")) {
        return Ok(SidePoint::Origin);
    }
    // A snap point: {snap: vertex|edge_mid|face_center|circle_center, at: [x,y,z]}.
    if let Some(o) = v.filter(|v| v.is_object()) {
        let at = o.get("at").map(point).transpose()?.flatten().ok_or_else(|| format!("`{pk}.at` must be [x, y, z]"))?;
        let kind = o.get("snap").and_then(Value::as_str).unwrap_or("vertex").to_string();
        if !SNAP_KINDS.contains(&kind.as_str()) {
            return Err(format!("`{pk}.snap` must be {}", SNAP_KINDS.join(", ")));
        }
        return Ok(SidePoint::Snap { at, kind });
    }
    v.map(point)
        .transpose()?
        .flatten()
        .map(SidePoint::Point)
        .ok_or_else(|| format!("give `{pk}`, `{fk}` or `{pk}_plane` ([x, y, z], \"origin\", or a plane)"))
}

/// `solid.align`. Welded parts move as one (#24180): the bodies welded to those aligned move
/// with them, and a target on one of those is refused, since aligning onto it would pull it
/// away from its weld.
fn align(s: &mut Session, p: &Value) -> Result<Value> {
    let Some((with, note)) = super::features::with_welded(s, p, "aligned") else { return align_as_given(s, p) };
    let bodies = super::features::moved_body_names(s, p).unwrap_or_default();
    let target = p.get("to_face").and_then(vec3).or_else(|| p.get("to").and_then(|v| vec3(v).or_else(|| v.get("at").and_then(vec3))));
    if let Some(at) = target {
        let world = s.world_state()?;
        let on = super::face::bodies_on_boundary(&world, at);
        if let Some((b, id)) = s.doc.welded_to(&bodies).into_iter().find(|(b, _)| on.contains(b)) {
            let weld = s.doc.welds.iter().find(|w| w.id == id).map(|w| w.name()).unwrap_or_default();
            return Err(bad(
                "solid.align",
                format!("the target is on `{b}`, which {weld} welds to the bodies aligned: they move as one, so pick a target on another part"),
            ));
        }
    }
    let mut reply = align_as_given(s, &with)?;
    super::features::add_note(&mut reply, &note);
    Ok(reply)
}

fn align_as_given(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.align";
    let bodies = string_list(cmd, p, "bodies")?;
    let body_features = super::features::feature_body_refs(s, p, "body_features", cmd)?;
    if bodies.is_empty() && body_features.is_empty() {
        return Err(bad(cmd, "`bodies` must list the bodies to move"));
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(b) = bodies.iter().find(|b| !seen.insert(b.as_str())) {
        return Err(bad(cmd, format!("`bodies` lists `{b}` twice")));
    }
    {
        let st = s.model.state();
        if let Some(b) = bodies.iter().find(|b| st.body(b).is_none()) {
            return Err(bad(cmd, format!("no body `{b}`")));
        }
    }
    let resolved = super::features::resolved_body_names(s, &bodies, &body_features);
    // Picks and snaps are where the view shows them (the world); the feature moves the bodies
    // in their component's frame, so both ends go into the first moved body's frame. A body
    // picked in another placed component (aligning two imported parts) is found where it
    // is shown, not where its own frame has it.
    let body_frames = s.placed_document().body_frames_with_source(&s.model.state());
    let find_frame = |name: &str| body_frames.iter().find(|(world, own, ..)| world == name || own == name).map(|(.., m)| *m);
    let frame = resolved.first().and_then(|first| find_frame(first));
    super::features::check_feature_body_frames(s, cmd, &bodies, &body_features, "aligned")?;
    let inverse = frame.and_then(|m| solidcraft_doc::mat_inverse(&m)).unwrap_or(solidcraft_doc::IDENTITY);
    // A side is a plane (`from_plane`/`to_plane`: XY|XZ|YZ, a construction or offset plane, or
    // {origin, normal}), kept as a plane so the bodies follow it when it moves; or a point and, for
    // a face, its normal.
    // A plane given in the world goes into the first moved body's frame, as the points do.
    let plane = |s: &Session, key: &str| -> Result<Option<solidcraft_doc::PlaneRef>> {
        let found = p.get(key).map(|_| super::features::plane_param(s, p.get(key), cmd)).transpose()?;
        Ok(found.map(|mut plane| {
            solidcraft_doc::map_plane_ref(&inverse, &mut plane);
            plane
        }))
    };
    let (from_plane, to_plane) = (plane(s, "from_plane")?, plane(s, "to_plane")?);
    // Or a frame (#6257), found again when the feature is evaluated.
    let (from_frame, to_frame) = (align_frame(s, p, "from", &resolved)?, align_frame(s, p, "to", &resolved)?);
    let match_axes = frame_axes_match(p, cmd)?;
    // A target on the bodies that move would move away with them: it must be found the same
    // without them.
    if let Some(fr @ AlignFrame::Origin { .. }) = &to_frame {
        let st = s.model.state();
        let mut rest = (*st).clone();
        rest.bodies.retain(|b| !resolved.contains(&b.name));
        let same = |(a, n): (Vec3, Vec3), (b, m): (Vec3, Vec3)| a.dist(b) <= 1e-9 * (1.0 + a.len()) && n.dot(m) > 1.0 - 1e-12;
        let independent = if match_axes.is_some() {
            matches!((fr.placement(&s.doc,&st),fr.placement(&s.doc,&rest)),(Ok(a),Ok(b)) if a==b)
        } else {
            matches!((fr.resolve(&s.doc, &st), fr.resolve(&s.doc, &rest)), (Ok(a), Ok(b)) if same(a, b))
        };
        if !independent {
            return Err(bad(cmd, on_moving("to_frame")));
        }
    }
    // Worked out from the plane or the frame when the feature is evaluated.
    let held = |plane: &Option<solidcraft_doc::PlaneRef>, frame: &Option<AlignFrame>| plane.is_some() || frame.is_some();
    // The bodies that move, by the names picks find them under in the world.
    let moved: Vec<String> = {
        let frames = s.placed_document().body_frames_with_source(&s.model.state());
        let picked = frames.into_iter().filter(|(world, own, ..)| bodies.contains(world) || bodies.contains(own));
        picked.map(|(world, ..)| world).chain(bodies.clone()).collect()
    };
    // A face or snap picked for the start lies on a body that moves, and for the target on one that
    // does not; a typed point is a coordinate, wherever it lies.
    let mine = |from: bool| {
        let moved = &moved;
        move |b: &solidcraft_doc::ModelBody| moved.contains(&b.name) == from
    };
    // The planar normal of the face of the side of `key` that the first of `at` on one lies on
    // (the pick and where it snaps to): `Err` when they lie only on faces of the other bodies.
    let side_face = |st: &solidcraft_doc::ModelState, key: &str, at: &[Vec3]| -> Result<Option<Vec3>> {
        let from = key.starts_with("from");
        let Some((b, ..)) = at.iter().find_map(|&q| face_pick(st, q)) else { return Ok(None) };
        if let Some((.., n)) = at.iter().find_map(|&q| face_pick_on(st, q, mine(from))) {
            return Ok(n);
        }
        if from {
            Err(bad(cmd, format!("`{key}` is on `{}`, which is not moved: pick the start on a body in `bodies`", b.name)))
        } else {
            Err(bad(cmd, on_moving(key)))
        }
    };
    let mesh_target = std::cell::Cell::new(false);
    let world_pick = |s: &Session, pk: &str, fk: &str, held: bool| -> Result<(Vec3, Option<Vec3>)> {
        if held {
            if p.get(pk).is_some() || p.get(fk).is_some() {
                return Err(bad(cmd, format!("give `{pk}_plane` or `{pk}`/`{fk}`, not both")));
            }
            return Ok((Vec3::ZERO, None));
        }
        let world = s.world_state()?;
        let st = &*world;
        if let Some(fp) = p.get(fk).and_then(vec3) {
            let mut n = side_face(st, fk, &[fp])?;
            // The target may be a mesh body's facet, which only its triangles give a normal for.
            if n.is_none()
                && fk == "to_face"
                && face_pick(st, fp).is_none()
                && let Some((body, normal)) = super::face::mesh_facet(st, fp)
            {
                if moved.contains(&body) {
                    return Err(bad(cmd, on_moving(fk)));
                }
                mesh_target.set(true);
                n = Some(normal);
            }
            let n = n.ok_or_else(|| bad(cmd, format!("`{fk}` must be on a planar face of a solid body")))?;
            return Ok((fp, Some(n)));
        }
        let SidePoint::Snap { at: near, kind } = side_point(p.get(pk), pk, fk).map_err(|why| bad(cmd, why))? else {
            return side_pick(st, p.get(pk), pk, fk).map_err(|why| bad(cmd, why));
        };
        // A face or circle is taken on the side's own bodies; a vertex or an edge's middle is
        // the same point on whichever body has it, of the solid bodies the check reads.
        let (side, solid) = (mine(pk == "from"), |b: &solidcraft_doc::ModelBody| !b.body.is_mesh());
        let keep: &dyn Fn(&solidcraft_doc::ModelBody) -> bool = match kind.as_str() {
            "face_center" | "circle_center" => &side,
            _ => &solid,
        };
        let got = snap_pick(st, &kind, near, keep).map_err(|why| bad(cmd, why))?;
        side_face(st, pk, &std::iter::once(near).chain(got.map(|g| g.0)).collect::<Vec<_>>())?;
        got.ok_or_else(|| bad(cmd, format!("no {kind} to snap to near `{pk}`")))
    };
    let pick = |s: &Session, pk: &str, fk: &str, held: bool| -> Result<(Vec3, Option<Vec3>)> {
        let (at, n) = world_pick(s, pk, fk, held)?;
        if held {
            return Ok((at, n));
        }
        Ok((solidcraft_doc::apply_point(&inverse, at), n.and_then(|n| solidcraft_doc::apply_vector(&inverse, n).normalized())))
    };
    let (from, from_normal) = pick(s, "from", "from_face", held(&from_plane, &from_frame))?;
    let (to, to_normal) = pick(s, "to", "to_face", held(&to_plane, &to_frame))?;
    // Coaxial only (a round side face picked, Gabe): two round sides, each a circle centre or a
    // frame (a circle's, found again when the design changes); worked out when evaluated.
    let coaxial = bool_(p, "coaxial").unwrap_or(false);
    let round = |key: &str, frame: &Option<AlignFrame>| {
        frame.is_some() || p.get(key).and_then(|v| v.get("snap")).and_then(Value::as_str) == Some("circle_center")
    };
    if coaxial && !(round("from", &from_frame) && round("to", &to_frame)) {
        return Err(bad(cmd, COAXIAL_NEEDS));
    }
    // A turn about the target's direction after the move.
    // Given as no number or expression (past 1e9, `true`, a list), it is refused, never read as left out.
    let angle = match p.get("angle") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.trim().is_empty() => None,
        given => Some(expr(p, "angle").ok_or_else(|| bad(cmd, format!("`angle` {}", expr_problem(given))))?),
    };
    if let Some(a) = &angle {
        check_expr(s, a, Kind::Angle, cmd, "angle")?;
        if to_normal.is_none() && !held(&to_plane, &to_frame) {
            return Err(bad(cmd, "`angle` turns about the target's direction: give `to_frame`, `to_face` or `to_plane`"));
        }
    }
    let axes = axes_param(p, cmd)?;
    let facing = from_normal.is_some() || to_normal.is_some() || held(&from_plane, &from_frame) || held(&to_plane, &to_frame);
    if axes.is_some() && facing {
        return Err(bad(
            cmd,
            "`axes` applies to point-to-point alignment: leave out faces, face and circle centres, `from_plane`, `to_plane`, `from_frame` and `to_frame`",
        ));
    }
    let flip = bool_(p, "flip").unwrap_or(false);
    if flip && !facing {
        return Err(bad(cmd, FLIP_NEEDS));
    }
    // A held side stores no way, so a start that faces none takes none from the face (#21331).
    // A mesh body's facet has no exact plane: it is mated as a point facing its normal, as before.
    let face = to_plane.is_none() && p.get("to_face").is_some() && !mesh_target.get();
    let to_plane = face_plane(to_plane, face.then_some(to).zip(to_normal));
    let to_normal = to_normal.filter(|_| !face);
    let st = s.model.state();
    let (vals, _) = s.doc.param_values();
    let way = |plane: &Option<solidcraft_doc::PlaneRef>, frame: &Option<AlignFrame>| held_way(&s.doc, &vals, &st, s.active_component, plane, frame);
    let (from_normal, to_normal) = mate_ways(from_normal, to_normal, way(&from_plane, &from_frame)?, way(&to_plane, &to_frame)?);
    // The directions are stored in the same frame as `from`/`to` (the first moved body's frame).
    let axes = axes.map(|mask| {
        mask.into_iter()
            .zip([Vec3::X, Vec3::Y, Vec3::Z])
            .filter(|&(on, _)| on)
            .map(|(_, world)| Dir(solidcraft_doc::apply_vector(&inverse, world).normalized().unwrap_or(world)))
            .collect::<Vec<_>>()
    });
    add_feature(
        s,
        p,
        FeatureKind::Align {
            bodies: bodies.into_iter().map(BodyName).collect(),
            body_features,
            from: Position(from),
            to: Position(to),
            from_normal: from_normal.map(Dir),
            to_normal: to_normal.map(Dir),
            flip,
            flip_moves_only: false,
            coaxial,
            from_plane,
            to_plane,
            axes: match_axes.map(|match_axes| solidcraft_doc::AlignAxes::Frame { match_axes }).or_else(|| axes.map(solidcraft_doc::AlignAxes::World)),
            from_frame,
            to_frame,
            angle,
        },
    )
}

/// A side of an Align that `timeline.edit` picks again: a point as `from` takes one, or a point
/// on a planar face (`from_face`).
pub(crate) enum AlignPick {
    Point(Value),
    Face(Value),
}

/// `timeline.edit` of an Align (#21331): its `from`, `to`, `from_face` and `to_face` are picks,
/// read as `solid.align` reads them, so they are taken out of `set` before it is merged into the
/// stored feature.
pub(crate) fn take_align_picks(set: &mut Value) -> Result<[Option<AlignPick>; 2]> {
    let mut take = |k: &str| set.as_object_mut().and_then(|o| o.remove(k)).filter(|v| !v.is_null());
    let mut side = |k: &str| match (take(k), take(&format!("{k}_face"))) {
        (Some(_), Some(_)) => Err(bad("timeline.edit", format!("give `{k}` or `{k}_face`, not both"))),
        (point, face) => Ok(face.map(AlignPick::Face).or(point.map(AlignPick::Point))),
    };
    Ok([side("from")?, side("to")?])
}

/// Forgets a picked point that is the one `old` stores (`timeline.inspect` prints `from` and `to`):
/// sent back, it is the pick the side has, not a new bare point, which would face no way. That is
/// when no pick in `set` differs, or when the side's stored way or plane comes back with the point,
/// as in a whole printed definition with another side changed.
pub(crate) fn keep_saved_align_points(old: &FeatureKind, before: &Value, set: &Value, picks: &mut [Option<AlignPick>; 2]) {
    let FeatureKind::Align { from, to, .. } = old else { return };
    let saved = |pick: &Option<AlignPick>, at: &Position| matches!(pick, Some(AlignPick::Point(v)) if matches!(side_point(Some(v), "from", "from_face"), Ok(SidePoint::Point(p)) if p.dist(at.0) < 1e-9));
    let same = [saved(&picks[0], from), saved(&picks[1], to)];
    let changed = picks.iter().zip(same).any(|(pick, same)| pick.is_some() && !same);
    for ((pick, same), side) in picks.iter_mut().zip(same).zip(["from", "to"]) {
        let way_back = ["normal", "plane"].iter().any(|k| {
            let key = format!("{side}_{k}");
            set.get(&key).is_some_and(|v| !v.is_null() && before.get(&key) == Some(v))
        });
        if same && (!changed || way_back) {
            *pick = None;
        }
    }
}

/// The keys of an Align's `timeline.edit` besides its picks that decide the stored ways again.
pub(crate) const ALIGN_WAY_KEYS: [&str; 5] = ["from_plane", "to_plane", "from_frame", "to_frame", "flip"];

/// The edited Align `new` (`old` before the edit, feature `id` in `component`) with the sides
/// `picks` gives picked again in the model before it ([`side_pick`]), and both stored ways worked
/// out again ([`mate_ways`]), so none is left from an old pick, plane or frame. A side not picked
/// again keeps its stored way; one that was stored as the exact opposite of the side picked again
/// may have been taken from it, so then the new pick must face as the old one did, or both sides
/// are asked for; a side `sent` as its saved point counts as given. `flip` with no side that faces a way is refused. An edit of an Align from an
/// older design takes this build's reading of `flip` (`flip_moves_only` is cleared).
pub(crate) fn repick_align(
    s: &Session,
    id: u64,
    component: u64,
    old: &FeatureKind,
    new: &mut FeatureKind,
    picks: [Option<AlignPick>; 2],
    sent: [bool; 2],
) -> Result<()> {
    let cmd = "timeline.edit";
    let (
        FeatureKind::Align { from_normal: was_from, to_normal: was_to, .. },
        FeatureKind::Align { from, to, from_normal, to_normal, flip, flip_moves_only, from_plane, to_plane, from_frame, to_frame, axes, .. },
    ) = (old, new)
    else {
        return Ok(());
    };
    let st = s.model.state_before(id);
    let vals = s.doc.evaluation_values();
    let held = |plane: &Option<solidcraft_doc::PlaneRef>, frame: &Option<AlignFrame>| held_way(&s.doc, &vals, &st, component, plane, frame);
    let way = |n: &Option<Dir>| n.as_ref().map(|d| d.0);
    let (mut from_way, mut to_way) = (way(from_normal), way(to_normal));
    let [from_pick, to_pick] = picks;
    let repick = |v: &AlignPick,
                  key: &str,
                  held: bool,
                  at: &mut Position,
                  mine: &mut Option<Vec3>,
                  was: Option<Vec3>,
                  other: Option<Vec3>,
                  other_given: bool|
     -> Result<()> {
        if held {
            return Err(bad(cmd, format!("`{key}` is a plane or a frame here: set `{key}_plane` or `{key}_frame` instead")));
        }
        let (p, n) = match v {
            AlignPick::Point(v) => side_pick(&st, Some(v), key, &format!("{key}_face")).map_err(|why| bad(cmd, why))?,
            AlignPick::Face(v) => {
                let fp = vec3(v).ok_or_else(|| bad(cmd, format!("`{key}_face` must be [x, y, z]")))?;
                let facet =
                    || (key == "to").then(|| super::face::mesh_facet(&st, fp)).flatten().filter(|_| face_pick(&st, fp).is_none()).map(|(_, n)| n);
                (
                    fp,
                    Some(
                        planar_face_normal(&st, fp)
                            .or_else(facet)
                            .ok_or_else(|| bad(cmd, format!("`{key}_face` must be on a planar face of a solid body")))?,
                    ),
                )
            }
        };
        let opposite = matches!((was, other), (Some(a), Some(b)) if a * -1.0 == b);
        if opposite && !other_given && n != was {
            return Err(bad(
                cmd,
                "this Align's two sides face opposite ways, so one may have taken its way from the other: give both `from` and `to`",
            ));
        }
        (*at, *mine) = (Position(p), n);
        Ok(())
    };
    let [given_from, given_to] = sent;
    if let Some(v) = &from_pick {
        repick(v, "from", from_plane.is_some() || from_frame.is_some(), from, &mut from_way, way(was_from), way(was_to), given_to)?;
    }
    if let Some(v) = &to_pick {
        let custom = matches!(to_plane, Some(solidcraft_doc::PlaneRef::Custom { .. }));
        repick(v, "to", (to_plane.is_some() && !custom) || to_frame.is_some(), to, &mut to_way, way(was_to), way(was_from), given_from)?;
        let on_mesh = matches!(v, AlignPick::Face(f) if vec3(f).is_some_and(|fp| face_pick(&st, fp).is_none()));
        let face = (matches!(v, AlignPick::Face(_)) && !on_mesh).then_some(to.0).zip(to_way);
        *to_plane = face_plane(None, face);
    }
    let (from_held, to_held) = (held(&*from_plane, &*from_frame)?, held(&*to_plane, &*to_frame)?);
    from_way = from_way.filter(|_| from_held.is_none());
    to_way = to_way.filter(|_| to_held.is_none());
    let facing = from_way.is_some() || to_way.is_some() || from_held.is_some() || to_held.is_some();
    if *flip && !facing {
        return Err(bad(cmd, FLIP_NEEDS));
    }
    if axes.is_some() && facing && (from_pick.is_some() || to_pick.is_some()) {
        return Err(bad(cmd, "`axes` applies to point-to-point alignment: pick two points, or set `axes` to null"));
    }
    let (f, t) = mate_ways(from_way, to_way, from_held, to_held);
    (*from_normal, *to_normal, *flip_moves_only) = (f.map(Dir), t.map(Dir), false);
    Ok(())
}

/// An Align's target plane: `plane` as given, or the plane of the target face picked at `face`
/// (its point and normal, in the bodies' frame). A face stands for its plane: the bodies come
/// onto it along its normal and keep where they are across it (#21331).
fn face_plane(plane: Option<solidcraft_doc::PlaneRef>, face: Option<(Vec3, Vec3)>) -> Option<solidcraft_doc::PlaneRef> {
    match (plane, face) {
        (None, Some((at, n))) => cad_values::Plane::from_normal(at, n).map(|plane| solidcraft_doc::PlaneRef::Custom { plane }),
        (plane, _) => plane,
    }
}

/// The longest sketch point or curve id an Align frame takes.
pub(crate) const MAX_SKETCH_ID: usize = 256;

/// The point or curve of an Align `{sketch, point|curve}` frame: an id of 1 to
/// [`MAX_SKETCH_ID`] characters. `None` when the frame gives both, neither or an id that is not
/// one.
pub(crate) enum SketchFrameId {
    Point(String),
    Curve(String),
}

pub(crate) fn sketch_frame_id(v: &Value) -> Option<SketchFrameId> {
    let id = |k: &str| str_(v, k).filter(|n| !n.is_empty() && n.chars().count() <= MAX_SKETCH_ID).map(str::to_string);
    match (id("point"), id("curve")) {
        (Some(point), None) => Some(SketchFrameId::Point(point)),
        (None, Some(curve)) => Some(SketchFrameId::Curve(curve)),
        _ => None,
    }
}

/// An explicit local filter also requests matching the two frames' X directions.
pub(crate) fn frame_axes_match(p: &Value, cmd: &str) -> Result<Option<[bool; 6]>> {
    let Some(value) = p.get("match_axes") else { return Ok(None) };
    let axes: [bool; 6] = serde_json::from_value(value.clone()).map_err(|_| bad(cmd, "`match_axes` needs six booleans for movement and rotation"))?;
    if !axes.contains(&true) {
        return Err(bad(cmd, "enable at least one local move or turn"));
    }
    if ["from_frame", "to_frame"].iter().any(|key| p.get(key).is_none_or(Value::is_null))
        || ["from", "to", "from_face", "to_face", "from_plane", "to_plane", "axes"].iter().any(|key| p.get(key).is_some())
        || bool_(p, "coaxial").unwrap_or(false)
    {
        return Err(bad(cmd, "`match_axes` needs only `from_frame` and `to_frame`, without point, plane or coaxial restrictions"));
    }
    Ok(Some(axes))
}

/// An Align side's frame (#6257), `<key>_frame`: a joint origin as `joint.create` takes one, or a
/// sketch point or the centre of a sketch circle, arc or ellipse (`{sketch, point|curve}`), on the
/// moved bodies' component (all of them on one, placed once). It takes the place of `<key>`,
/// `<key>_face` and `<key>_plane`, and is checked to resolve now.
fn align_frame(s: &Session, p: &Value, key: &str, bodies: &[String]) -> Result<Option<AlignFrame>> {
    let cmd = "solid.align";
    let fk = format!("{key}_frame");
    let Some(v) = p.get(&fk).filter(|v| !v.is_null()) else { return Ok(None) };
    if let Some(other) = [key.to_string(), format!("{key}_face"), format!("{key}_plane")].into_iter().find(|k| p.get(k).is_some()) {
        return Err(bad(cmd, format!("give `{fk}` or `{other}`, not both")));
    }
    let st = s.model.state();
    let (frame, on) = match v.get("sketch") {
        Some(sk) => {
            let sketch = super::features::sketch_id(s, Some(sk), cmd, &fk)?;
            let frame = match sketch_frame_id(v) {
                Some(SketchFrameId::Point(point)) => AlignFrame::SketchPoint { sketch: SketchId(sketch), point },
                Some(SketchFrameId::Curve(curve)) => AlignFrame::SketchCurve { sketch: SketchId(sketch), curve },
                None => return Err(bad(cmd, format!("`{fk}`: a sketch frame takes `point` or `curve` (an id of 1 to {MAX_SKETCH_ID} characters)"))),
            };
            (frame, s.doc.feature(sketch).map_or(0, |f| f.component))
        }
        None => {
            // On its part, in the part's own coordinates: the same in every copy of a
            // sub-assembly the part is in, wherever it was picked.
            let picked = super::joints::origin_param(s, Some(v), cmd)?;
            let origin = solidcraft_doc::joints::JointOrigin::new(picked.part(), picked.snap);
            let on = super::joints::component_of(s, origin.occurrence);
            (AlignFrame::Origin { origin: Box::new(origin) }, on)
        }
    };
    // The move is worked out in that component's coordinates: every body must be in it, and a
    // component placed twice would not say which placement the picks were made in.
    if bodies.iter().any(|b| st.body(b).map_or(0, |b| s.doc.model_body_component(b)) != on) {
        return Err(bad(cmd, format!("not supported yet: `{fk}` on another component than the bodies")));
    }
    if on != 0 && s.doc.occurrences.iter().filter(|o| o.component == on).count() != 1 {
        return Err(bad(cmd, format!("not supported yet: `{fk}` on a component placed more than once")));
    }
    if p.get("match_axes").is_some() {
        frame.placement(&s.doc, &st).map_err(|e| bad(cmd, format!("`{fk}`: {e}")))?;
    } else {
        frame.resolve(&s.doc, &st).map_err(|e| bad(cmd, format!("`{fk}`: {e}")))?;
    }
    Ok(Some(frame))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.remove";
    let bodies = string_list(cmd, p, "bodies")?;
    let body_features = super::features::feature_body_refs(s, p, "body_features", cmd)?;
    if bodies.is_empty() && body_features.is_empty() {
        return Err(bad(cmd, "`bodies` must list bodies"));
    }
    let st = s.model.state();
    if let Some(b) = bodies.iter().find(|b| st.body(b).is_none()) {
        return Err(bad(cmd, format!("no body `{b}`")));
    }
    add_feature(s, p, FeatureKind::Remove { bodies: bodies.into_iter().map(BodyName).collect(), body_features })
}

#[cfg(test)]
#[path = "features_more_tests.rs"]
mod tests;

/// What `flip` says when neither side of an Align faces a way.
pub(crate) const FLIP_NEEDS: &str =
    "flip needs a face, a face centre, a circle centre, a plane or a frame on one side: two points face no way to turn over";

/// An Align side given as a point (`from` or `to`) in the model `st`: where it lands and the way
/// the pick faces, decided by what it picks (#21331). A circle's centre faces along the circle's
/// axis out of its body, a face's centre as the face does; a vertex, an edge's middle, the
/// origin and a bare point face no way. `fk` is the face key beside it, for the message.
pub(crate) fn side_pick(st: &solidcraft_doc::ModelState, v: Option<&Value>, pk: &str, fk: &str) -> std::result::Result<(Vec3, Option<Vec3>), String> {
    match side_point(v, pk, fk)? {
        SidePoint::Origin => Ok((Vec3::ZERO, None)),
        SidePoint::Point(v) => Ok((v, None)),
        SidePoint::Snap { at, kind } => snap_pick(st, &kind, at, &|_| true)?.ok_or_else(|| format!("no {kind} to snap to near `{pk}`")),
    }
}

/// A snap near `at` on the placed model `st` and the way it faces ([`side_pick`]): the nearest
/// vertex or edge midpoint (no way), the centre of the planar face `at` lies on ([`face_pick`]:
/// its outward normal; `Err` for a face that is not planar), or the centre of the circle `at`
/// picks ([`circle_pick`]), on the bodies `keep` takes. `None` when there is none to snap to.
pub(crate) fn snap_pick(
    st: &solidcraft_doc::ModelState,
    kind: &str,
    at: Vec3,
    keep: &dyn Fn(&solidcraft_doc::ModelBody) -> bool,
) -> std::result::Result<Option<(Vec3, Option<Vec3>)>, String> {
    let near = |pts: Vec<Vec3>| pts.into_iter().min_by(|a, b| a.dist(at).total_cmp(&b.dist(at)));
    match kind {
        // The B-rep's own edge ends, not the display mesh's.
        "vertex" => Ok(near(
            st.bodies
                .iter()
                .filter(|b| keep(b))
                .filter_map(|b| b.body.edges(solidcraft_doc::pick_reach(b)).ok())
                .flatten()
                .flat_map(|e| [e.points.first().copied(), e.points.last().copied()])
                .flatten()
                .collect(),
        )
        .map(|q| (q, None))),
        "edge_mid" => Ok(edge_mid(st, at, keep).map(|q| (q, None))),
        "face_center" => {
            let Some((b, i, normal)) = face_pick_on(st, at, keep) else { return Ok(None) };
            let normal = normal.ok_or("face_center snaps to the centre of a planar face: the face there is curved")?;
            let faces = b.body.faces(solidcraft_doc::pick_reach(b)).map_err(|e| e.to_string())?;
            Ok(faces.into_iter().find(|f| f.index == i).map(|f| (f.centroid, Some(normal))))
        }
        "circle_center" => Ok(circle_pick(st, at, keep)?.map(|(centre, axis)| (centre, Some(axis)))),
        _ => Ok(None),
    }
}

/// What Align says when the target `key` is on the bodies it moves.
fn on_moving(key: &str) -> String {
    let instead = if key == "to_frame" {
        "pick the target on another body or on a sketch"
    } else {
        "pick the target on another body, or use `to_frame` for a sketch"
    };
    format!("`{key}` is on a body that moves: {instead}")
}

/// The face a pick at `at` lies on in the placed model `st`, found on the exact geometry, never
/// the display mesh: of the faces within the reach references take picks at (`pick_reach`), the
/// nearest. Its body, its index and, when it is planar, its outward normal.
fn face_pick(st: &solidcraft_doc::ModelState, at: Vec3) -> Option<(&solidcraft_doc::ModelBody, usize, Option<Vec3>)> {
    face_pick_on(st, at, |_| true)
}

/// [`face_pick`] among the bodies `keep` takes.
fn face_pick_on(
    st: &solidcraft_doc::ModelState,
    at: Vec3,
    keep: impl Fn(&solidcraft_doc::ModelBody) -> bool,
) -> Option<(&solidcraft_doc::ModelBody, usize, Option<Vec3>)> {
    use solidcraft_doc::kernel::{FaceSurface, face_surface};
    let mut best: Option<(f64, &solidcraft_doc::ModelBody, usize)> = None;
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh() && keep(b)) {
        let reach = solidcraft_doc::pick_reach(b);
        for f in 0..b.body.face_count() {
            if let Some(d) = b.body.point_lies_on_face(f, at, reach).ok().flatten().map(|q| q.dist(at))
                && best.is_none_or(|(x, ..)| d < x)
            {
                best = Some((d, b, f));
            }
        }
    }
    let (_, b, f) = best?;
    let normal = match face_surface(&b.body, f) {
        Some(FaceSurface::Plane { normal, .. }) => Some(normal.vec()),
        _ => None,
    };
    Some((b, f, normal))
}

/// The outward normal of the planar face a pick at `at` lies on ([`face_pick`]); `None` off the
/// faces or on one that is not planar.
pub(crate) fn planar_face_normal(st: &solidcraft_doc::ModelState, at: Vec3) -> Option<Vec3> {
    face_pick(st, at)?.2
}

/// The circle a pick at `at` stands for in the placed model `st`, by what the pick lies on: a
/// circular edge (on it or at its centre), else the cylindrical face it lies on (that face's
/// nearer rim). Its centre, and its axis pointing out of its body. `None` when the pick lies on
/// neither; `Err` for a circle that faces out of its body neither way (between two walls).
///
/// Asking a body for its circles makes its exact kernel form, so only a body the pick may reach is
/// asked: in a large assembly making every part's took seconds. The bodies left out hold nothing
/// within reach, so the circle found is the one a search of every body finds.
fn circle_pick(
    st: &solidcraft_doc::ModelState,
    at: Vec3,
    keep: &dyn Fn(&solidcraft_doc::ModelBody) -> bool,
) -> std::result::Result<Option<(Vec3, Vec3)>, String> {
    use solidcraft_doc::kernel::{FaceSurface, circle_edge_at, face_edge_indices, face_surface, rim_circle};
    let failed = |e: solidcraft_doc::kernel::KernelError| e.to_string();
    let bodies: Vec<&solidcraft_doc::ModelBody> = st.bodies.iter().filter(|b| !b.body.is_mesh() && keep(b)).collect();
    // A pick lies on what is within the reach references take picks at (`pick_reach`).
    let mut on_edge: Option<(f64, &solidcraft_doc::ModelBody, usize)> = None;
    for &b in bodies.iter().filter(|b| b.body.circle_edges_may_reach(at, solidcraft_doc::pick_reach(b))) {
        if let Some((e, d)) = circle_edge_at(&b.body, at, solidcraft_doc::pick_reach(b), &[]).map_err(failed)?
            && on_edge.is_none_or(|(x, ..)| d < x)
        {
            on_edge = Some((d, b, e));
        }
    }
    let mut found = on_edge.map(|(_, b, e)| (b, e));
    if found.is_none() {
        for &b in bodies.iter().filter(|b| b.body.cylinder_walls_may_reach(at, solidcraft_doc::pick_reach(b))) {
            let walls = solidcraft_doc::appearance::faces_within(b, at, solidcraft_doc::pick_reach(b));
            let walls: Vec<usize> = walls.into_iter().filter(|&f| matches!(face_surface(&b.body, f), Some(FaceSurface::Cylinder { .. }))).collect();
            let rims: Vec<usize> = walls.iter().flat_map(|&f| face_edge_indices(&b.body, f)).collect();
            if rims.is_empty() {
                continue;
            }
            // Of the face's own rims, however far along the wall.
            if let Some((e, _)) = circle_edge_at(&b.body, at, f64::MAX, &rims).map_err(failed)? {
                found = Some((b, e));
                break;
            }
        }
    }
    let Some((b, e)) = found else { return Ok(None) };
    let rim = rim_circle(&b.body, e).map_err(failed)?.ok_or("that circle lies between two round faces and faces out of its body neither way")?;
    Ok(Some((rim.center, rim.axis.vec())))
}

/// The way an Align side held as a plane or a frame faces now, in the frame of `component` (the
/// feature works it out again when it is evaluated). `None` for a side held by neither.
pub(crate) fn held_way(
    doc: &solidcraft_doc::Document,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    st: &solidcraft_doc::ModelState,
    component: u64,
    plane: &Option<solidcraft_doc::PlaneRef>,
    frame: &Option<AlignFrame>,
) -> Result<Option<Vec3>> {
    if let Some(fr) = frame {
        return Ok(Some(fr.resolve(doc, st)?.1));
    }
    let Some(pl) = plane else { return Ok(None) };
    Ok(Some(doc.resolve_plane_in(vals, pl, 0, component, Some(st))?.normal()))
}

/// The stored directions of an Align's two sides, from each pick's own (`from`, `to`), with the
/// sides held as a plane or a frame (`from_held`, `to_held`). A held side is worked out when
/// evaluated, so it stores none. A side that faces no way takes the opposite of the other side's
/// pick, so the bodies keep their turn and `flip` turns them half round about an axis square to
/// it; against a plane or a frame it stores none, and is turned against it when evaluated.
pub(crate) fn mate_ways(from: Option<Vec3>, to: Option<Vec3>, from_held: Option<Vec3>, to_held: Option<Vec3>) -> (Option<Vec3>, Option<Vec3>) {
    let take = |own: Option<Vec3>, held: Option<Vec3>, other: Option<Vec3>| match held {
        Some(_) => None,
        None => own.or(other.map(|b| b * -1.0)),
    };
    (take(from, from_held, to), take(to, to_held, from))
}

/// [`snap_pick`]'s `edge_mid`: the midpoint of the edge whose polyline comes nearest `at` on the
/// bodies `keep` takes, the first in body and edge order among equals.
///
/// The bodies are read nearest edge box first ([`edge_floor`]), and once an edge is found, a
/// body whose boxes lie farther away than it is not sampled, nor a placed copy moved for it
/// (#28212).
///
/// Why the edge is the one every body's edges gave. Those were compared with `min_by` and
/// `total_cmp`, which keeps the earlier of two equals: the edge kept is the least by
/// (distance, body, edge), in that order, and the same three are compared here, so the order
/// the bodies are read in changes nothing. A distance is never NaN (`f64::min` from `f64::MAX`
/// drops a NaN) nor -0.0 (a square root of a sum of squares). A body is left out only when its
/// floor is above the distance kept so far, and the bodies are read by rising floor, so every
/// body after it too: each of their edges lies strictly farther than the edge kept, by
/// `total_cmp` too, so it is neither nearer nor a tie that comes first. A body whose edges
/// cannot be sampled is left out either way. A body with no floor is read first, whatever the
/// distances; with a point that is not finite or past 1e100, no body has one.
fn edge_mid(st: &solidcraft_doc::ModelState, at: Vec3, keep: &dyn Fn(&solidcraft_doc::ModelBody) -> bool) -> Option<Vec3> {
    let d = |e: &solidcraft_doc::kernel::EdgeInfo| e.points.windows(2).map(|w| at.dist_to_segment(w[0], w[1])).fold(f64::MAX, f64::min);
    let mut order: Vec<(f64, usize)> = st.bodies.iter().enumerate().map(|(i, b)| (edge_floor(&b.body, at).unwrap_or(f64::NEG_INFINITY), i)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // The nearest edge so far: its distance, its body and its place among the body's edges, and
    // its midpoint.
    let mut best: Option<(f64, usize, usize, Vec3)> = None;
    for (floor, i) in order {
        if best.is_some_and(|(near, ..)| floor > near) {
            break;
        }
        let Some(b) = st.bodies.get(i).filter(|b| keep(b)) else { continue };
        let Ok(edges) = b.body.edges(solidcraft_doc::pick_reach(b)) else { continue };
        #[cfg(test)]
        tests::count_sampled(edges.len());
        for (k, e) in edges.iter().enumerate() {
            let de = d(e);
            if best.is_none_or(|(near, bi, bk, _)| de.total_cmp(&near).then((i, k).cmp(&(bi, bk))).is_lt()) {
                best = Some((de, i, k, e.mid));
            }
        }
    }
    best.map(|(.., mid)| mid)
}

/// The largest coordinate [`box_floor`] reads: squares and sums of three of them stay far from
/// overflow.
const EDGE_FLOOR_LARGEST: f64 = 1e100;

/// A floor under the distance [`edge_mid`] measures from `at` to each edge of `body`: the lesser
/// of its two boxes' floors ([`solidcraft_doc::kernel::Body::edge_point_bounds`], one of which
/// holds every point its edges are sampled at, so every segment, between two points of one
/// record, lies in one of them). `None` (the body is read) without them or without a floor.
fn edge_floor(body: &solidcraft_doc::kernel::Body, at: Vec3) -> Option<f64> {
    let [moved, own] = body.edge_point_bounds()?;
    Some(box_floor(&moved, at)?.min(box_floor(&own, at)?))
}

/// A floor under the distance from `at` to a polyline whose points `b` holds, as [`edge_mid`]
/// measures it: the distance from `at` to `b`, less a margin. `None` for an empty box, a point
/// or box that is not finite, and coordinates past [`EDGE_FLOOR_LARGEST`].
///
/// Why it is a floor. A polyline's distance is the least over its segments `a`-`c` of
/// `at.dist_to_segment(a, c)`, the distance to the foot `a + (c - a) t`, `t` clamped to [0, 1]
/// (`f64::MAX` with no segment; a NaN is dropped). `a` and `c` lie in the box up to the rounding
/// of evaluating the curve and, on a placed copy not moved yet, of moving it (a circle moved by a
/// turn up to 1e-9 off orthonormal keeps its radius: off the moved box by at most `1e-8 * scale`),
/// so the foot lies in it up to that and its own rounding, and its distance to `at` is at least
/// the box's less those and the rounding of both distances. With every coordinate at most
/// `scale`, the roundings are a few units in the last place of `scale` (about `2e-16 * scale`
/// each); the margin, `1e-6 * scale` and 1e-9 against underflow, is far above their sum.
fn box_floor(b: &solidcraft_geom::Aabb3, at: Vec3) -> Option<f64> {
    if b.is_empty() || !at.is_finite() || !b.min.is_finite() || !b.max.is_finite() {
        return None;
    }
    let scale = [at, b.min, b.max].iter().fold(0.0_f64, |m, v| m.max(v.x.abs()).max(v.y.abs()).max(v.z.abs()));
    if scale > EDGE_FLOOR_LARGEST {
        return None;
    }
    let gap = |lo: f64, hi: f64, x: f64| (lo - x).max(x - hi).max(0.0);
    let (x, y, z) = (gap(b.min.x, b.max.x, at.x), gap(b.min.y, b.max.y, at.y), gap(b.min.z, b.max.z, at.z));
    Some((x * x + y * y + z * z).sqrt() - (scale * 1e-6 + 1e-9))
}

/// Which cell each point of the Boundary Fill `id` of `doc`, just made or edited, picked in `st`, the
/// model it starts from (#45357); a point that `old`, the fill before the edit, has too keeps its
/// cell. `None` for any other feature. For [`keep_fill_cells`], once nothing else reads `s`.
pub(super) fn picked_fill_cells(
    s: &Session,
    doc: &solidcraft_doc::Document,
    st: &solidcraft_doc::ModelState,
    id: u64,
    old: Option<&solidcraft_doc::Feature>,
) -> Option<Vec<solidcraft_doc::FillCell>> {
    let f = doc.feature(id).filter(|f| matches!(f.kind, FeatureKind::BoundaryFill { .. }))?;
    Some(solidcraft_doc::fill_cells(&s.placed_document(), st, f, old))
}

/// Keeps the cells [`picked_fill_cells`] found with their Boundary Fill.
pub(super) fn keep_fill_cells(f: Option<&mut solidcraft_doc::Feature>, picked: Vec<solidcraft_doc::FillCell>) {
    if let Some(FeatureKind::BoundaryFill { cell_sides, .. }) = f.map(|f| &mut f.kind) {
        *cell_sides = picked;
    }
}

fn boundary_fill(s: &mut Session, p: &Value) -> Result<Value> {
    super::extrude_component::construct(s, p, "solid.boundary_fill", boundary_fill_body)
}

fn boundary_fill_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "solid.boundary_fill";
    let tools = string_list(cmd, p, "tools")?;
    let tool_features = super::features::feature_body_refs(s, p, "tool_features", cmd)?;
    let st = s.model.state();
    if (tools.is_empty() && tool_features.is_empty()) || tools.len() > 64 || tools.iter().any(|t| st.body(t).is_none()) {
        return Err(bad(cmd, "`tools` must list 1…64 bodies"));
    }
    let Some(cells) = crate::params::listed_points(p, "cells").filter(|cells| (1..=1000).contains(&cells.len())) else {
        return Err(bad(cmd, "`cells` must list 1…1000 points [x, y, z], one inside each cell"));
    };
    // Planes that also bound the cells: origin planes or construction planes, by name.
    let mut planes = Vec::new();
    for name in string_list(cmd, p, "planes")? {
        planes.push(super::features::plane_param(s, Some(&Value::String(name)), cmd)?);
    }
    if tools.len() + planes.len() > 64 {
        return Err(bad(cmd, "`tools` and `planes` together must list at most 64"));
    }
    let operation = super::features::operation(p, cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::BoundaryFill {
            tools: tools.into_iter().map(BodyName).collect(),
            tool_features,
            planes,
            cells: cells.into_iter().map(Position).collect(),
            // Kept once the feature has its frame (`keep_fill_cells`).
            cell_sides: Vec::new(),
            operation,
            remove_tools: bool_(p, "remove_tools").unwrap_or(false),
        },
    )
}

/// A Coil axis saved as the edge of a picked placement (`{type: placed_edge, …}`), checked to
/// resolve as the Coil reads it; `None` for any other form of `axis`.
/// With `height_measure: overall`, the centre-line height that gives the coil that height end
/// to end (#20736). The section reaches past the helix's centre line at both ends by as much as it
/// reaches along the axis: in a plane through the axis (axial ends) that is the section's size; across
/// the wire (square ends) it is the size times the cosine of the pitch angle, the wire's slope at the
/// section's centre. `None` for the centre-line height, as `height` gives it.
fn overall_height(s: &Session, p: &Value, cmd: &str, profile_mode: bool, height: Option<Expr>, pitch: Option<&Expr>) -> Result<Option<Expr>> {
    match str_(p, "height_measure").map(str::to_ascii_lowercase).as_deref() {
        None | Some("center_line" | "centre_line") => return Ok(None),
        Some("overall") => {}
        Some(o) => return Err(bad(cmd, format!("unknown height measure `{o}` (center_line or overall)"))),
    }
    if profile_mode {
        return Err(bad(cmd, "`height_measure: overall` does not apply with `sketch`: give the sketch's coil its centre-line height"));
    }
    let Some(h) = height else { return Err(bad(cmd, "`height_measure: overall` needs `height`")) };
    let unit = typed_length_unit(s);
    let size = req_expr(cmd, p, "section_size")?;
    let square = str_(p, "end_cut").is_some_and(|c| c.eq_ignore_ascii_case("square"));
    if !square {
        let [h, size] = length_operands(s, [(&h, &unit), (&size, &unit)]);
        // A ground end is cut above the wire's centre there, where another end reaches half the
        // section past it.
        let mut ground = 0.0;
        if bool_(p, "ground_ends").unwrap_or(false) {
            for key in ["closed_start", "closed_end"] {
                ground += f64::from(u8::from(closed_turns(s, p, key, cmd)?.is_some()));
            }
        }
        let past = 1.0 - ground * (0.5 + GROUND_LEVEL);
        return Ok(Some(if ground > 0.0 { format!("({h}) - ({past}) * ({size})").into() } else { format!("({h}) - ({size})").into() }));
    }
    // Square ends: the pitch angle needs the pitch, which with `revolutions` would itself come from
    // the height this works out.
    let Some(pitch) = pitch else {
        return Err(bad(cmd, "`height_measure: overall` with square ends needs `pitch` beside `height`"));
    };
    let diameter = req_expr(cmd, p, "diameter")?;
    let position = match str_(p, "section_position").map(str::to_ascii_lowercase).as_deref() {
        Some("inside") => "-1",
        Some("outside") => "1",
        _ => "0",
    };
    // How far the section reaches across the diameter, as the Coil builds it: a square's or a
    // circle's size, a triangle's height (its point toward the axis).
    let triangle = str_(p, "section").is_some_and(|k| k.eq_ignore_ascii_case("triangle") || k.eq_ignore_ascii_case("triangular"));
    let depth = if triangle { " * sqrt(3) / 2" } else { "" };
    let [h, size, pitch, diameter] = length_operands(s, [(&h, &unit), (&size, &unit), (pitch, &unit), (&diameter, &unit)]);
    // The section's centre runs round a circle of diameter `diameter + position * depth`.
    Ok(Some(format!("({h}) - ({size}) / sqrt(1 + (({pitch}) / (pi * (({diameter}) + {position} * ({size}){depth})))^2)").into()))
}

/// Whether a Coil's sizing record (#31021) still describes the coil: the centre-line height its
/// height and measure give equals the coil's turns times its pitch, as now evaluated. A diameter
/// taken from the picked axis is read from the model as it is now. A record that cannot be checked
/// does not hold. A coil without a record has nothing to hold.
pub fn coil_sizing_holds(s: &Session, kind: &FeatureKind) -> bool {
    use solidcraft_doc::{CoilEndCut, CoilSection};
    let FeatureKind::Coil {
        sizing: Some(sizing),
        sketch,
        axis_ref,
        diameter,
        pitch,
        turns,
        section_size,
        section,
        position,
        end_cut,
        closed_start,
        closed_end,
        ground_ends,
        ..
    } = kind
    else {
        return true;
    };
    let Some(height) = &sizing.height else { return false };
    let mut p = serde_json::json!({
        "height_measure": sizing.height_measure,
        "section_size": section_size,
        "diameter": diameter,
        "end_cut": if *end_cut == CoilEndCut::Square { "square" } else { "axial" },
        "section": if *section == CoilSection::Triangle { "triangle" } else { "circular" },
        "section_position": match position { -1 => "inside", 1 => "outside", _ => "center" },
        "closed_start": closed_start,
        "closed_end": closed_end,
        "ground_ends": ground_ends,
    });
    if sketch.is_none()
        && diameter.is_none()
        && let Some(solidcraft_doc::AxisRef::Model { geo }) = axis_ref
        && let Ok(Some(d)) = coil_picked_diameter(s, geo, "solid.coil")
    {
        p["diameter"] = serde_json::json!(format!("{d} mm"));
    }
    if let Some(object) = p.as_object_mut() {
        object.retain(|_, v| !v.is_null());
    }
    let Ok(centre) = overall_height(s, &p, "solid.coil", sketch.is_some(), Some(height.clone()), Some(pitch)) else { return false };
    let centre = centre.unwrap_or_else(|| height.clone());
    let (Ok(h), Ok(pt), Ok(n)) = (built_length(s, &centre), built_length(s, pitch), s.doc.eval(turns, Kind::Unitless)) else {
        return false;
    };
    let size = section_size.as_ref().filter(|_| closed_start.is_some() || closed_end.is_some());
    coil_climb(s, n, pt, size, [closed_start, closed_end]).is_some_and(|climb| (climb - h).abs() <= 1e-6 * h.abs().max(1.0))
}

/// The diameter a Coil's picked axis gives it now (a circular edge, a cylinder face, a flat end
/// face's round outline), `None` for a pick with no diameter of its own.
fn coil_picked_diameter(s: &Session, geo: &solidcraft_doc::construct::GeoRef, cmd: &str) -> Result<Option<f64>> {
    let found = match geo {
        solidcraft_doc::construct::GeoRef::PlacedEdge { .. } => {
            solidcraft_doc::construct::coil_placed_edge_diameter(&s.placed_document(), &s.model.state(), geo)
        }
        _ => {
            let world = s.world_state()?;
            solidcraft_doc::construct::coil_model_diameter(world.as_ref(), geo)
        }
    };
    Ok(found.map_err(|error| bad(cmd, format!("`axis`: {error}")))?.filter(|d| d.is_finite() && *d > 0.0))
}

pub(crate) fn coil_placed_edge(s: &Session, v: Option<&Value>, cmd: &str) -> Result<Option<solidcraft_doc::construct::GeoRef>> {
    let Some(value) = v.filter(|axis| str_(axis, "type") == Some("placed_edge")) else { return Ok(None) };
    let geo = super::construct::geo(s, Some(value), cmd, "axis")?;
    solidcraft_doc::construct::model_axis_in(Some(&s.placed_document()), &s.model.state(), &geo, s.active_component)
        .map_err(|error| bad(cmd, format!("`axis`: {error}")))?;
    Ok(Some(geo))
}
