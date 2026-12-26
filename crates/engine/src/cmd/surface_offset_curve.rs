//! Offset Curve (`surface.offset_curve`, #22414): a curve at a distance from an edge of a face, or
//! from a curve lying on it, measured along the face or in a straight line (#34047), added to the
//! active sketch as a linked 3D curve (as Isoparametric Curve and Intersection Curve add theirs). The geometry is the kernel's
//! (`solidcraft_kernel::offset_on_face`), reached through the link's resolution in the document.

use serde_json::Value;
use solidcraft_sketch::{FaceOffsetMeasure, LinkKind, LinkSource};

use super::sketch_project::{one_link, relink, source};
use super::{CommandSpec, in_sketch};
use crate::params::{bad, str_, vec3};
use crate::schema::surface_offset_curve::{FROM_MESSAGE, OffsetCurveParams, OffsetCurveResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const OFFSET_CURVE_CONTRACT: TypedContract<OffsetCurveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("surface.offset_curve", "Offset Curve", crate::checked!("surface.offset_curve", offset_curve))
    .at("SURFACE", "CREATE")
    .icon("surface_offset_curve")
    .enabled(in_sketch)
    .contract(&OFFSET_CURVE_CONTRACT)
    .output(output_schema_for::<OffsetCurveResult>)
    .params(concat!(
        "face: [x,y,z] (a point on the face; from a sketch curve the offset goes toward the side of the curve that the point is on, and a point on the curve is refused; the offset stays on that side when the curve moves past the point later), body? (the face's body; default: the body nearest the point); from: {edge: [x,y,z], body?} (the edge of the face nearest this edge point: the offset always goes into the face; body, if given, must be the face's body, default the face's body) | {sketch, curve} (a curve or 3D curve of another, earlier sketch lying on the face);distance: mm (> 0) or an expression over the design's parameters as a string (\"L / 2\": the curve keeps it and follows the parameters), measured along the face: each point that far along the straightest path on the face leaving the source square to it (a plane: the ordinary offset; a cylinder, cone or extrusion: the offset in the face unrolled); measure?: \"surface\" (default) | \"straight\" (each point that far from the source in a straight line, on the face, as a ball of that radius rolled along the source touches it; refused where the face turns back nearer the source than the distance; on an edit, left out: the curve's own); tolerance?: mm (default 0.01: how far the fitted cubic spline through the offset's points may be from the true offset, measured between them); flip?: bool (default false: from a curve on the face, offset to the other side of it than the face point; refused from an edge, whose offset always goes into the face); across_smooth_edges?: bool (default true for a new offset: whether it runs on across smooth edges, below; false cuts it at the edge of the face picked. An edit that leaves it out keeps what the offset has: one saved by an older version, which cut every offset there, stays cut); link?: id (an offset curve's link in the active sketch: change it to these values, keeping its id and its 3D curves' ids, instead of adding one; with the same face point and curve it stays on its side). Across an edge where the face meets another of its body smoothly (tangent all along it) the offset runs on along that face, and from an edge the source runs on along the edges continuing it tangentially round those faces; it stops at a crease, a corner or the faces' outline, and the reply's stopped_at gives where; an offset that leaves the face's surface, one that folds over itself (the distance past the source's radius of curvature on the face), a source not on the face and a pole on the way are refused. Needs an active sketch: a linked 3D curve that follows the face and the source; the reply gives the deviation, whether the faces' outline cut it, where it stopped, and in warnings why it did not run on where carrying on failed",
        created_doc!()
    ))];

fn offset_curve(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "surface.offset_curve";
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on the face"))?;
    let body = str_(p, "body").unwrap_or("").to_string();
    let from = match source(s, p.get("from").ok_or_else(|| bad(cmd, FROM_MESSAGE))?, cmd)? {
        x @ (LinkSource::Edge { .. } | LinkSource::SketchCurve { .. }) => x,
        _ => return Err(bad(cmd, FROM_MESSAGE)),
    };
    // A number, or an expression over the design's parameters, kept when it names one so the
    // link follows them (#34047): as a text's height.
    let must = "`distance` must be a number of mm more than 0, or an expression";
    let (distance, distance_expr) = super::sketch_create::text_number_in(
        &s.doc,
        p.get("distance").ok_or_else(|| bad(cmd, must))?,
        cmd,
        "`distance`",
        must,
        solidcraft_doc::expr::Kind::Length,
        false,
    )?;
    if !(distance.is_finite() && distance > 0.0) {
        return Err(bad(cmd, "`distance` must be a number of mm more than 0, or an expression that comes to one"));
    }
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|t| t.is_finite() && *t > 0.0 && *t < 1e9)
                .ok_or_else(|| bad(cmd, "`tolerance` must be a number of mm more than 0 and below 1e9"))?,
        ),
    };
    let flip = match p.get("flip") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`flip` must be true or false"))?,
    };
    let across = match p.get("across_smooth_edges") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "`across_smooth_edges` must be true or false"))?),
    };
    let link = match p.get("link") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().filter(|l| !l.is_empty()).ok_or_else(|| bad(cmd, "`link` must be the id of an offset curve's link"))?.to_string()),
    };
    // Along the face, or in a straight line; left out on an edit, the link's own (the dialog
    // has no field for it).
    let measure = match p.get("measure") {
        None | Some(Value::Null) => link.as_deref().and_then(|l| linked_measure(s, l)).unwrap_or_default(),
        Some(Value::String(m)) if m == "surface" => FaceOffsetMeasure::Surface,
        Some(Value::String(m)) if m == "straight" => FaceOffsetMeasure::Straight,
        Some(_) => return Err(bad(cmd, "`measure` must be \"surface\" or \"straight\"")),
    };
    // a new offset runs on; an edit that doesn't say keeps what the link has (below)
    let across_smooth_edges = across.unwrap_or(true);
    let src =
        LinkSource::FaceOffset { body, at, from: Box::new(from), distance, tolerance, flip, side: None, distance_expr, measure, across_smooth_edges };
    let report = |st: &solidcraft_doc::ModelState, src: &LinkSource| solidcraft_doc::project::face_offset(st, src).map(|r| r.2);
    let (made, report) = match link {
        None => {
            // The kernel's report (deviation, cut by the boundary), and its refusal word for word,
            // from the model the link resolves against: the one before the active sketch, in the
            // sketch's frame, where its picks are (a part placed apart from the sketch's component
            // is shown there).
            let r = match super::sketch_store::active(s) {
                Some(id) => {
                    let before = s.model.state_before(id);
                    let doc = super::sketch_project::placed_candidate(s, &s.doc);
                    // A further placement the picks name by body (`Block (Part:2)`) is in it too,
                    // where it is, as the link finds it (#9957).
                    let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
                    let st = super::sketch_project::state_for_sketch(s, &doc, id, &before, &named).map_err(|e| bad(cmd, e.to_string()))?;
                    report(&st, &src)
                }
                None => report(&s.model.state(), &src),
            }
            .map_err(|e| bad(cmd, e.to_string()))?;
            (one_link(s, cmd, LinkKind::Include, src)?, r)
        }
        // An offset curve already in the sketch takes the new values (the dialog's Edit), read in
        // the model that link reads, with the frames its source sketch was captured in. With the
        // face point it has, it keeps its side too, and unless told otherwise whether it runs on
        // across smooth edges: one a release saved goes on stopping at its face's edge (#35317).
        Some(link) => {
            let (made, mut report, gone) = relink(
                s,
                cmd,
                &link,
                src,
                |old| matches!(old, LinkSource::FaceOffset { .. }),
                |st, old, src| {
                    solidcraft_doc::project::keep_offset_side(old, src);
                    if across.is_none() {
                        solidcraft_doc::project::keep_offset_reach(old, src);
                    }
                    report(st, src)
                },
            )?;
            report.warnings.extend(gone);
            (made, report)
        }
    };
    let stopped_at = report.stopped_at.iter().map(|p| [p.x, p.y, p.z]).collect();
    serde_json::to_value(OffsetCurveResult {
        made,
        deviation: report.deviation,
        clipped: report.clipped,
        stopped_at,
        warnings: report.warnings,
        created: None,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// The measure of the offset curve `link` of the sketch being edited, when it is one.
fn linked_measure(s: &Session, link: &str) -> Option<FaceOffsetMeasure> {
    let sk = super::sketch_store::read(&s.doc, super::sketch_store::active(s)?).ok()?;
    match &sk.link(link)?.source {
        LinkSource::FaceOffset { measure, .. } => Some(*measure),
        _ => None,
    }
}
