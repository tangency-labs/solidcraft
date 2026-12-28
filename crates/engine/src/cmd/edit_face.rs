//! Edit Face (`surface.edit_face`): control points of one face of a body moved in place, kept as
//! an offset field over the face (`kernel::nets::face_field`) that the feature adds again on every
//! evaluation (`kernel::nets::field_face`). The body keeps its name, its faces, edges and their
//! names; the edit is one feature and one undo step. A B-spline face is edited on its own net; an
//! analytic face (plane, cylinder, cone, sphere, torus) on its exact NURBS form
//! (`kernel::nets::edit_net`), which the edited face keeps: the user asked for the conversion.
//! A neighbour follows a moved edge where it can (a spline sharing the edge's row, a plane the
//! edge stays in), and the edit is refused naming the one that can't.
//!
//! The pick goes into the frame of the body under it as Rebuild Surface's do (`frames`), and the
//! moves are displacements in that body's frame.

use serde_json::Value;
use solidcraft_doc::{BodyName, DrivenMove, DrivenPoint, EditFaceBase, EditField, EditKnots, FacePick, FeatureKind, NetCounts, PointExpr};
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::features::add_feature;
use super::net_edits::PickedBody;
use crate::forms_prototype::NetPick;
use crate::kernel::nets::{FieldLocks, PointMove, WeightedMove};
use crate::params::bad;
use crate::schema::control_net::Uv;
use crate::schema::edit_face::{
    BODY, EditFaceInFormParams, EditFaceParams, EditFaceResult, EditMove, FACE, LOCKS, MAX_MOVED_POINTS, MOVES, MoveBy, MoveInFormParams,
    MovedPoints, edit_face_pick, field_locks, point_moves,
};
use crate::schema::net_edits::RebuildFace;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const EDIT_FACE_CONTRACT: TypedContract<EditFaceParams> = TypedContract::new();
const IN_FORM_CONTRACT: TypedContract<EditFaceInFormParams> = TypedContract::new();
const MOVE_IN_FORM_CONTRACT: TypedContract<MoveInFormParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("surface.edit_face", "Edit Face", crate::checked!("surface.edit_face", edit_face))
        .begins_edit()
        .icon("surface_fair")
        .contract(&EDIT_FACE_CONTRACT)
        .output(output_schema_for::<EditFaceResult>)
        .params(concat!(
            "face: [x,y,z] a point on the face | {\"name\": face name from model.faces}; body?: name (narrows the pick to its \
         faces); moves: [{at: [i, j] the point's u and v index in the face's net (inspect.control_net) | row: i every point of a u index | \
         column: j every point of a v index | region: [[i, j], [i, j]] every point between two corners, by: [x,y,z] its \
         displacement in the body's frame, each a number in mm or a length expression (kept, so the edit follows the \
         design's parameters), falloff?: {radius: steps on the net (0…4096), shape?: smooth (default) | linear} the points around \
         move too, less at each step, none that a lock holds}] (1…4096, a point in two of them takes both); locks?: {u_min?, u_max?, v_min?, v_max?: free (default) | g0 \
         (the side's edge stays) | g1 (and the tangent across it) | g2 (and the curvature)}, u_min being net row 0",
            feature_common_doc!(),
            ". Keeps the moves as an offset field over the face, added again whenever the design is evaluated, so the edit \
         follows the face through upstream changes, and fails naming what changed where it cannot (the face gone, \
         split, merged, reversed, trimmed, or its net changed under a moved side another face shares: net_changed). An analytic face \
         (plane, cylinder, cone, sphere, torus) needs freeform: true (Convert to freeform, the user's choice; else \
         refused not_spline) and is then edited on its exact NURBS form (model.control_net with edit: true reads its \
         points), which the face keeps. A face that keeps its offset (surface: offset) is edited on the net model.control_net \
         reads and is a plain spline of its own after, no longer that offset; the reply says so in param_warnings unless \
         freeform: true asked for it. A neighbour follows a moved \
         edge where it can (a spline on the edge's row, a plane the edge stays in); else refused naming it. Refuses a \
         face with no net (not_spline: a blend by its definition), a trimmed spline face (trimmed), a move outside the \
         net or held by a lock. → the feature's result, plus body, face, face_name, degree {u,v}, count {u,v} \
         and largest_move_mm",
        )),
    CommandSpec::new("form.edit_face", "Convert to Freeform", crate::checked!("form.edit_face", open_in_form))
        .begins_edit()
        .noundo()
        .doc_only()
        .icon("surface_fair")
        .at("SURFACE", "FORMS")
        .contract(&IN_FORM_CONTRACT)
        .output(output_schema_for::<crate::schema::forms_prototype::Reply>)
        .params(
            "face: [x,y,z] a point on the face | {\"name\": face name}; body?: name; locks?: as surface.edit_face's; freeform?: true \
             (Convert to freeform: needed for an analytic face, else refused not_spline). Opens Form mode \
             with the face's control net as the cage (an analytic face on its exact NURBS form; a closed face's seam points \
             one point): drag, Smooth and Freeze its points; the cage's topology stays the net's. Finish Form adds the Edit \
             Face (surface.edit_face) with each point's move, the neighbours following; Cancel Form changes nothing",
        ),
    CommandSpec::new("form.edit_face.move", "Move Points by Expression", crate::checked!("form.edit_face.move", move_in_form))
        .noundo()
        .doc_only()
        .icon("move")
        .contract(&MOVE_IN_FORM_CONTRACT)
        .output(output_schema_for::<crate::schema::forms_prototype::Reply>)
        .params(
            "vertices: [point numbers in the Form]; by: [x,y,z] numbers in mm or length expressions, along axes; weights?: 0..1 for each \
             point, how much of the move it takes (1); axes?: three unit directions at right angles, in the world (X, Y, Z); points?: \
             surface (default: the points on the surface, as a drag moves them) | control; positions?: [[x,y,z]] where each point goes \
             first, in the world (a turn or scale made in the same step). Only while Edit Face is open in Form \
             mode: Finish keeps the expressions in the Edit Face, so it follows the design's parameters. One Form undo step",
        ),
];

/// The u and v counts as the design keeps them.
fn net_counts(c: [usize; 2]) -> NetCounts {
    NetCounts { u: u32::try_from(c[0]).unwrap_or(u32::MAX), v: u32::try_from(c[1]).unwrap_or(u32::MAX) }
}

/// `surface.edit_face`: the face at `face` edited by `moves`, its sides held by `locks`.
pub(super) fn edit_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.edit_face";
    // Every parameter is read, and refused with its own message, before the model is.
    let body = crate::schema::control_net::body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = edit_face_pick(p.get("face")).ok_or_else(|| bad(cmd, FACE))?;
    let moves = point_moves(p.get("moves")).ok_or_else(|| bad(cmd, MOVES))?;
    let locks = field_locks(p.get("locks")).ok_or_else(|| bad(cmd, LOCKS))?;
    let (picked, _) = picked_face(s, cmd, body, &face)?;
    let moves = moved_points(cmd, &picked.2, picked.3, moves, locks)?;
    let (fixed, driven) = split_moves(s, cmd, moves)?;
    edit_picked(s, p, picked, &fixed, driven, locks)
}

/// Points of a net, each with how much of a displacement it takes.
type WeightedPoints = Vec<([usize; 2], f64)>;

/// `moves` of face `fi` of `mb`, each with the points it takes on the net: a point, a whole row or
/// column or a region, and those its falloff reaches (none that `locks` hold).
fn moved_points(
    cmd: &str,
    mb: &solidcraft_doc::ModelBody,
    fi: usize,
    moves: Vec<EditMove>,
    locks: FieldLocks,
) -> Result<Vec<(WeightedPoints, MoveBy)>> {
    let single = |m: &EditMove| match m.pick {
        NetPick::Point(at) if m.falloff.is_none() => Some(at),
        _ => None,
    };
    // Single points need no net here: the edit reads it and checks them.
    if let Some(points) = moves.iter().map(single).collect::<Option<Vec<_>>>() {
        return Ok(points.into_iter().zip(moves).map(|(at, m)| (vec![(at, 1.0)], m.by)).collect());
    }
    let net = crate::kernel::nets::edit_net(&mb.body, fi, usize::MAX).map_err(|why| bad(cmd, format!("{why} ({})", why.code())))?;
    let [rows, cols] = net.count;
    let mut total = 0usize;
    moves
        .into_iter()
        .map(|EditMove { pick, by, falloff }| {
            let points = pick.points(net.count, &net.ties).ok_or_else(|| {
                bad(cmd, format!("`moves` names a point, row, column or region outside the face's net, which has {rows} rows and {cols} columns"))
            })?;
            let points: WeightedPoints = match falloff {
                None => points.into_iter().map(|at| (at, 1.0)).collect(),
                Some(falloff) => {
                    let picks: Vec<[usize; 2]> = points.into_iter().collect();
                    crate::kernel::nets::soft_points(net.count, &net.ties, &picks, falloff, locks)
                        .map_err(|why| bad(cmd, format!("{why} ({})", why.code())))?
                }
            };
            total = total.saturating_add(points.len());
            if total > MAX_MOVED_POINTS {
                return Err(bad(cmd, format!("`moves` names more than {MAX_MOVED_POINTS} points in all")));
            }
            Ok((points, by))
        })
        .collect()
}

/// The moves given as numbers, and those given as expressions, points that move by the same
/// expressions together.
fn split_moves(s: &Session, cmd: &str, moves: Vec<(WeightedPoints, MoveBy)>) -> Result<(Vec<PointMove>, Vec<DrivenMove>)> {
    let mut fixed = Vec::new();
    let mut driven: Vec<DrivenMove> = Vec::new();
    let mut places: std::collections::HashMap<[String; 3], usize> = std::collections::HashMap::new();
    for (points, by) in moves {
        match by {
            MoveBy::Fixed(by) => fixed.extend(points.into_iter().map(|(at, weight)| PointMove { at, by: by.map(|c| c * weight) })),
            driven_by @ MoveBy::Driven(_) => {
                let by = driven_by.exprs(&s.doc);
                let points: Option<Vec<DrivenPoint>> = points.into_iter().map(|(at, weight)| driven_point(at, weight)).collect();
                let points = points.ok_or_else(|| bad(cmd, "a moved point is outside the net"))?;
                let place = *places.entry(by.each_ref().map(|e| e.to_string())).or_insert(driven.len());
                match driven.get_mut(place) {
                    Some(group) => group.points.extend(points),
                    None => driven.push(DrivenMove { by, points }),
                }
            }
        }
    }
    Ok((fixed, driven))
}

/// Net point `at` as a driven move keeps it.
fn driven_point(at: [usize; 2], weight: f64) -> Option<DrivenPoint> {
    let [i, j] = at.map(|n| u32::try_from(n).ok());
    Some(DrivenPoint { at: [i?, j?], weight })
}

/// The Edit Face of face `fi` of the model body `mb` (`model_name`, picked at `at` in its own
/// frame), made by `moves` and the `driven` ones given as expressions, held by `locks`:
/// `surface.edit_face` once the face is found, and Finish of Form-mode Edit Face on the face it
/// was opened on.
fn edit_picked(
    s: &mut Session,
    p: &Value,
    (model_name, at, mb, fi): (String, Vec3, solidcraft_doc::ModelBody, usize),
    moves: &[PointMove],
    driven: Vec<DrivenMove>,
    locks: FieldLocks,
) -> Result<Value> {
    let cmd = "surface.edit_face";
    let freeform = p.get("freeform").and_then(Value::as_bool).unwrap_or(false);
    needs_freeform(cmd, &mb, fi, freeform)?;
    // The face's net now (refused for an analytic, trimmed or rational face in its own words), and
    // the field the moves make on it.
    let refusal = |why: &dyn std::fmt::Display, code: &str| bad(cmd, format!("{why} ({code})"));
    let net = crate::kernel::nets::edit_net(&mb.body, fi, usize::MAX).map_err(|why| refusal(&why, why.code()))?;
    // The driven points take part as moves of nothing: a point outside the net or held by a lock is
    // refused whatever its expression comes to now.
    let mut asked = moves.to_vec();
    asked.extend(driven.iter().flat_map(|d| &d.points).map(|p| PointMove { at: p.at.map(|n| n as usize), by: [0.0; 3] }));
    let field = crate::kernel::nets::face_field(&mb.body, fi, &asked, locks).map_err(|why| refusal(&why, why.code()))?;
    // A driven move may come to nothing now and to something once its parameter changes.
    if driven.is_empty() && field.is_zero() {
        return Err(bad(cmd, "the moves move nothing"));
    }
    let now = driven.iter().map(|d| driven_now(s, cmd, d)).collect::<Result<Vec<_>>>()?;
    let whole = crate::kernel::nets::field_plus(&field, &now).map_err(|why| refusal(&why, why.code()))?;
    let largest_move_mm = whole.vectors.iter().map(|v| v.iter().map(|c| c * c).sum::<f64>().sqrt()).fold(0.0, f64::max);
    let kind = FeatureKind::EditFace {
        body: BodyName::from(model_name.clone()),
        face: FacePick(at),
        field: EditField {
            degree: net_counts(field.degree),
            count: net_counts(field.count),
            knots: EditKnots { u: field.knots[0].clone(), v: field.knots[1].clone() },
            vectors: field.vectors.clone(),
        },
        made_on: EditFaceBase { degree: net_counts(net.degree), count: net_counts(net.count), same_sense: net.same_sense },
        freeform,
        keeps_directions: true,
        driven,
    };
    let mut out = add_feature(s, p, kind)?;
    let after = s.model.state();
    let edited = after.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}` after the edit")))?;
    let names = solidcraft_doc::naming::face_names(edited);
    let json = |v: serde_json::Result<Value>| v.map_err(|e| EngineError::Other(e.to_string()));
    if let Some(o) = out.as_object_mut() {
        o.insert("body".into(), Value::String(model_name));
        o.insert("face".into(), json(serde_json::to_value(fi))?);
        o.insert("face_name".into(), json(serde_json::to_value(names.get(fi).filter(|n| !n.is_empty())))?);
        o.insert("degree".into(), json(serde_json::to_value(Uv::from(field.degree)))?);
        o.insert("count".into(), json(serde_json::to_value(Uv::from(field.count)))?);
        o.insert("largest_move_mm".into(), json(serde_json::to_value(largest_move_mm))?);
        super::net_edits::add_warnings(o, &edit_notices(&net, freeform));
    }
    Ok(out)
}

/// A driven move with the value its expressions have now.
fn driven_now(s: &Session, cmd: &str, d: &DrivenMove) -> Result<WeightedMove> {
    let by: &PointExpr = &d.by;
    let v = s.doc.eval_point(by).map_err(|e| bad(cmd, format!("`moves`: {e}")))?;
    Ok(WeightedMove { points: d.points.iter().map(|p| (p.at.map(|n| n as usize), p.weight)).collect(), by: [v.x, v.y, v.z] })
}

/// `form.edit_face.move`: points of the open Edit Face moved by expressions that Finish keeps.
fn move_in_form(s: &mut Session, p: &Value) -> Result<Value> {
    let p: MoveInFormParams = crate::schema::read("", p)?;
    let cmd = "form.edit_face.move";
    let axes = match p.axes {
        None => [Vec3::X, Vec3::Y, Vec3::Z],
        Some(axes) => {
            let axes = axes.map(|[x, y, z]| Vec3::new(x, y, z));
            let frame = crate::doc::forms::Placement { origin: Vec3::ZERO, axes };
            frame.validate().map_err(|_| bad(cmd, "`axes` must be three unit directions at right angles, right-handed"))?;
            axes
        }
    };
    let weights = p.weights.unwrap_or_else(|| vec![1.0; p.vertices.len()]);
    let control = p.points.unwrap_or_default() == MovedPoints::Control;
    let by = p.by.exprs(&s.doc);
    let form = s.forms_prototype.as_deref_mut().ok_or_else(|| bad(cmd, "no Form is being edited"))?;
    form.require_editable()?;
    form.move_by_expressions(&s.doc, &p.vertices, &weights, by, axes, control, p.positions.as_deref())?;
    Ok(form.inspect())
}

/// `form.edit_face`: Form mode opened on face `face`'s control net (Edit Face in Form mode). The
/// cage is the net, one quad between each four neighbouring points; a closed face's tied points
/// (its seam twins) are one cage point. The cage keeps the net's topology: only its points move.
fn open_in_form(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "form.edit_face";
    if s.forms_prototype.is_some() {
        return Err(bad(cmd, "finish or cancel the open Form first"));
    }
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish the active sketch first"));
    }
    let body = crate::schema::control_net::body_name(p.get("body")).ok_or_else(|| bad(cmd, BODY))?;
    let face = edit_face_pick(p.get("face")).ok_or_else(|| bad(cmd, FACE))?;
    let locks = p.get("locks").cloned().unwrap_or(Value::Null);
    field_locks(Some(&locks).filter(|l| !l.is_null())).ok_or_else(|| bad(cmd, LOCKS))?;
    let freeform = p.get("freeform").and_then(Value::as_bool).unwrap_or(false);
    let ((model_name, at, mb, fi), frame) = picked_face(s, cmd, body, &face)?;
    needs_freeform(cmd, &mb, fi, freeform)?;
    // The cage is the net in the body's own frame, placed where the body is shown, so it is drawn
    // on the shown face.
    let frame = match frame {
        Some(m) => crate::doc::forms::Placement::from_matrix(&m)
            .map_err(|_| bad(cmd, "the face's body is placed mirrored or scaled: edit it with surface.edit_face's moves instead"))?,
        None => crate::doc::forms::Placement::default(),
    };
    let refusal = |why: &dyn std::fmt::Display, code: &str| bad(cmd, format!("{why} ({code})"));
    let net = crate::kernel::nets::edit_net(&mb.body, fi, usize::MAX).map_err(|why| refusal(&why, why.code()))?;
    if let Err(why) = &net.editable {
        return Err(refusal(why, why.code()));
    }
    let [rows, cols] = net.count;
    // Each net point's cage point: a group of tied points is one.
    let mut point_of: Vec<usize> = (0..rows * cols).collect();
    for group in &net.ties {
        let ids: Vec<usize> = group.iter().map(|[i, j]| i * cols + j).filter(|&n| n < point_of.len()).collect();
        if let Some(&first) = ids.iter().min() {
            for n in ids {
                if let Some(slot) = point_of.get_mut(n) {
                    *slot = first;
                }
            }
        }
    }
    let mut cage_id = vec![usize::MAX; rows * cols];
    let mut points = Vec::new();
    for &owner in &point_of {
        if cage_id[owner] == usize::MAX {
            let [x, y, z] = net.points[owner];
            cage_id[owner] = points.len();
            points.push(Vec3::new(x, y, z));
        }
    }
    let point_of: Vec<usize> = point_of.iter().map(|&owner| cage_id[owner]).collect();
    let mut faces = Vec::with_capacity(rows.saturating_sub(1) * cols.saturating_sub(1));
    for i in 0..rows.saturating_sub(1) {
        for j in 0..cols.saturating_sub(1) {
            let quad = [point_of[i * cols + j], point_of[(i + 1) * cols + j], point_of[(i + 1) * cols + j + 1], point_of[i * cols + j + 1]];
            if quad.iter().enumerate().any(|(k, a)| quad[k + 1..].contains(a)) {
                return Err(bad(cmd, "the face's net closes to a point (a pole): edit it with surface.edit_face's moves instead"));
            }
            // The cage faces the way the face does.
            let quad = if net.same_sense == Some(false) { [quad[0], quad[3], quad[2], quad[1]] } else { quad };
            faces.push(quad.to_vec());
        }
    }
    let start = points.clone();
    let definition = crate::doc::forms::Definition {
        imported: None,
        pipe: None,
        profile: None,
        matching: None,
        placement: frame.clone(),
        cage: solidcraft_feature_forms::Cage { points, faces, ..Default::default() },
        parameters: solidcraft_feature_forms::primitives::Parameters { kind: "face".into(), ..Default::default() },
        symmetry: None,
        hierarchy: None,
        frozen: Default::default(),
        // Finish makes an Edit Face, not a Form: there is no Solid or Surface to choose.
        result: None,
    };
    let mut form = crate::forms_prototype::Form::from_definition(definition, 2, None).map_err(|e| bad(cmd, e.to_string()))?;
    form.authoring_component = s.active_component;
    form.authoring_path = s.active_occurrence_path.clone();
    form.edit_face = Some(Box::new(crate::forms_prototype::EditFaceSource {
        body: model_name,
        face: at.into(),
        count: [rows, cols],
        point_of,
        start,
        locks,
        freeform,
        frame,
    }));
    let reply = form.inspect();
    s.forms_prototype = Some(Box::new(form));
    Ok(reply)
}

/// Finish Form of an Edit Face opened in Form mode: each cage point's move given to every net
/// point it stands for, added as one Edit Face (`surface.edit_face`). The Form closes when the
/// edit is made; a refusal leaves it open, as it was.
pub(super) fn finish_in_form(s: &mut Session, name: Option<&Value>) -> Result<Value> {
    let form = s.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("no Form is being edited".into()))?;
    let source = form.edit_face.as_ref().ok_or_else(|| EngineError::Other("this Form edits no face".into()))?;
    // As Finish Form: a Form tool's preview is applied or cancelled first, never committed half-made.
    if form.tool_original.is_some() {
        return Err(EngineError::Other("apply or cancel the active Form tool first".into()));
    }
    // Where the points are now, the Form's placement included (a move of every point is kept as
    // the Form's placement, not in its cage), read back in the body's own frame.
    let placed: Vec<Vec3> = form.control_positions().into_iter().map(|p| source.frame.local_point(p)).collect();
    let moves: Vec<PointMove> = source
        .point_of
        .iter()
        .enumerate()
        .filter_map(|(n, &id)| {
            let (now, then) = (placed.get(id)?, source.start.get(id)?);
            // The moves given as expressions are kept as such, below.
            let by = *now - *then - form.driven_offset(id);
            // An unmoved point read back through a turned placement is off by round-off only.
            let moved = by.x.abs().max(by.y.abs()).max(by.z.abs()) > 1e-9;
            moved.then(|| PointMove { at: [n / source.count[1], n % source.count[1]], by: [by.x, by.y, by.z] })
        })
        .collect();
    let driven = form
        .driven
        .iter()
        .map(|shift| {
            // Each net point takes the share of the cage point that stands for it.
            let shares: std::collections::HashMap<usize, f64> = shift.shares.iter().copied().collect();
            let points = source
                .point_of
                .iter()
                .enumerate()
                .filter_map(|(n, id)| driven_point([n / source.count[1], n % source.count[1]], *shares.get(id)?))
                .collect();
            DrivenMove { by: shift.by.clone(), points }
        })
        .collect::<Vec<_>>();
    if moves.is_empty() && driven.is_empty() {
        return Err(bad("form.prototype.commit", "no point of the face was moved: move one, or Cancel"));
    }
    let (body, at) = (source.body.clone(), Vec3::new(source.face[0], source.face[1], source.face[2]));
    let mut params = serde_json::json!({"face": source.face, "body": source.body, "freeform": source.freeform});
    if let Some(map) = params.as_object_mut() {
        if !source.locks.is_null() {
            map.insert("locks".into(), source.locks.clone());
        }
        if let Some(name) = name.filter(|n| !n.is_null()) {
            map.insert("name".into(), name.clone());
        }
    }
    // The face the Form was opened on, in its model body, found again by its point in the body's
    // own frame: never looked up again among the placed bodies, where a moved occurrence puts it
    // somewhere else.
    let locks = field_locks(params.get("locks")).ok_or_else(|| bad("form.prototype.commit", LOCKS))?;
    let model = s.model.state();
    let mb = model.body(&body).ok_or_else(|| bad("form.prototype.commit", format!("no body `{body}`")))?.clone();
    let fi = solidcraft_doc::appearance::one_face_at(&mb, at)
        .map_err(|held| bad("form.prototype.commit", solidcraft_doc::appearance::one_face_problem(&body, at, &held)))?;
    let reply = edit_picked(s, &params, (body, at, mb, fi), &moves, driven, locks)?;
    s.forms_prototype = None;
    Ok(reply)
}

/// The face `face` names (narrowed to `body`), as `surface.edit_face` and Form-mode Edit Face
/// read it: the body's model name, the pick in the body's frame, the model body and the face's
/// index in it, and the frame of the placed body the face was found on (for a part placed more than
/// once not always the first one's, nor the one's that `body` names).
pub(super) fn picked_face(
    s: &Session,
    cmd: &str,
    body: Option<&str>,
    face: &RebuildFace,
) -> Result<((String, Vec3, solidcraft_doc::ModelBody, usize), Option<solidcraft_doc::Mat>)> {
    let world = s.world_state()?;
    let model = s.model.state();
    let scoped = |b: &solidcraft_doc::ModelBody| body.is_none_or(|n| b.name == n || b.definition_name() == n);
    if let Some(name) = body
        && !world.bodies.iter().any(&scoped)
    {
        return Err(bad(cmd, super::no_body(name, world.bodies.iter().map(|b| b.name.as_str()))));
    }
    // A pick the viewport mapping took into the frame of the body under it (the one `body`
    // names, an occurrence included) is already on that body: it is never looked for again among
    // the placed bodies, where another occurrence can have a face at the same point. With no `body`
    // named, the placement it was taken into the frame of must be shown: the pick is on what is
    // shown, so a hidden one is passed over (#41753).
    let under = match face {
        RebuildFace::Point(at) => match body {
            Some(name) => super::net_edits::taken_to(name, *at, 0)
                .and_then(|under| world.bodies.iter().find(|b| b.name == under))
                .map(|b| (b, crate::frames::picked_frame_nth(*at, 0))),
            None => crate::frames::picked_nth(*at, 0).and_then(|bodies| bodies.into_iter().next()).and_then(|under| {
                // `under` is the body's name in its part, the same for every placement of it. The
                // frame is the shown one's: the one the pick was taken into can be a hidden one's,
                // turned about the point picked.
                let seen = crate::frames::picked_world(*at, 0)?;
                let on = |b: &&solidcraft_doc::ModelBody| crate::frames::in_body_frame(s, &b.name, seen) == Some(*at);
                let b = world.bodies.iter().filter(|b| b.definition_name() == under && s.body_visible(&b.name)).find(on)?;
                Some((b, super::net_edits::placed_frame(s, &b.name)))
            }),
        }
        .map(|(b, frame)| PickedBody { shown: b.name.clone(), model_name: b.definition_name().to_owned(), at: *at, frame }),
        RebuildFace::Name(_) => None,
    };
    let PickedBody { shown, model_name, at, frame } = if let Some(under) = under {
        under
    } else {
        match face {
            RebuildFace::Point(at) => super::net_edits::picked_body(s, cmd, &world, &model, body, *at, 0)?,
            RebuildFace::Name(name) => {
                let hit = solidcraft_doc::naming::locate_one(&model, body, name).map_err(|why| bad(cmd, why))?;
                let b = model.bodies.get(hit.body).ok_or_else(|| bad(cmd, format!("no face is named `{name}`")))?;
                let at = solidcraft_doc::naming::named_face_point(&model, Some(b.name.as_str()), name).map_err(|why| bad(cmd, why))?;
                let frame = named_face_frame(s, body, b);
                PickedBody { shown: b.name.clone(), model_name: b.name.clone(), at, frame }
            }
        }
    };
    let mb = model.body(&model_name).ok_or_else(|| bad(cmd, format!("no body `{model_name}`")))?.clone();
    if mb.body.is_mesh() {
        return Err(super::net_edits::mesh_has_no_faces(cmd, &shown));
    }
    let fi = solidcraft_doc::appearance::one_face_at(&mb, at)
        .map_err(|held| bad(cmd, solidcraft_doc::appearance::one_face_problem(&model_name, at, &held)))?;
    Ok(((model_name, at, mb, fi), frame))
}

/// Where a face of the model body `b` given by its name is shown: a face's name says nothing of the
/// placement. It is the placement `body` names, hidden or not; else a shown one before a hidden one,
/// the part's first before the others. One that is mirrored or scaled, which has no cage, is taken
/// only where it is named or there is no other. `None` for a body that isn't placed.
fn named_face_frame(s: &Session, body: Option<&str>, b: &solidcraft_doc::ModelBody) -> Option<solidcraft_doc::Mat> {
    let named = body.map(|n| crate::frames::named_placement(n).unwrap_or_else(|| n.to_owned()));
    let frames = s.body_frames();
    let placements = frames.iter().filter(|(_, own, _)| own == b.definition_name());
    let on = placements.min_by_key(|(placement, _, m)| {
        let no_cage = crate::doc::forms::Placement::from_matrix(m).is_err();
        (named.as_ref() != Some(placement), no_cage, !s.body_visible(placement), *placement != b.name)
    });
    on.map(|(_, _, m)| *m)
}

/// An analytic face (plane, cylinder, cone, sphere, torus) is edited only after Convert to
/// freeform (`freeform: true`), never converted behind the user's back.
fn needs_freeform(cmd: &str, mb: &solidcraft_doc::ModelBody, face: usize, freeform: bool) -> Result<()> {
    match crate::kernel::nets::face_net(&mb.body, face, usize::MAX) {
        Err(crate::kernel::nets::NetRefused::NotSpline { kind }) if !freeform => Err(bad(
            cmd,
            format!("the face is a {kind}, not a spline: pick Convert to freeform (freeform: true) to edit it on its exact NURBS form (not_spline)"),
        )),
        _ => Ok(()),
    }
}

/// What an edit of the face whose net is `net` says it does to it, where Convert to freeform was
/// not picked: a face kept as an offset is a spline already, so its edit is taken without that
/// choice, as it was when an offset was saved as its net alone (#32919), but it gives the
/// definition up.
fn edit_notices(net: &crate::kernel::nets::FaceNet, freeform: bool) -> Vec<String> {
    if !net.offset || freeform {
        return Vec::new();
    }
    vec!["the face was kept as an offset: it is now a spline of its own, and no longer follows the face it was offset from".to_owned()]
}

#[cfg(test)]
#[path = "edit_face_tests.rs"]
mod tests;
