//! More sketch constraints (curvature, polygon), constraint glyph anchors and snapping
//! inference for interactive tools.

use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{ConstraintKind, CurveKind, Sketch, SolveReport};

use super::sketch::{add_c, dof_now, edit, keep_redundant, listed, redundancy, residual_of};
use super::sketch_store;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, num, req_vec2, str_, string_list, vec2};
use crate::schema::sketch_constraints::{
    AutoConstrainDatumParams, AutoConstrainParams, AutoConstrainResult, ConstrainerParams, ConstrainerResult, ConstraintAdded, CurvatureParams,
    FinishAutoConstrainParams, Glyph, GlyphsParams, GlyphsResult, PolygonParams, PolygonResult, Snap, SnapParams, SnapResult, SnapStep,
    SnapStepParams, ToggleDiameterParams, ToggleDiameterResult, ToggleDrivenParams, ToggleDrivenResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const TOGGLE_DIAMETER_CONTRACT: TypedContract<ToggleDiameterParams> = TypedContract::new();
const CURVATURE_CONTRACT: TypedContract<CurvatureParams> = TypedContract::new();
const POLYGON_CONTRACT: TypedContract<PolygonParams> = TypedContract::new();
const AUTO_CONSTRAIN_CONTRACT: TypedContract<AutoConstrainParams> = TypedContract::new();
const AUTO_CONSTRAIN_DATUM_CONTRACT: TypedContract<AutoConstrainDatumParams> = TypedContract::new();
const FINISH_AUTO_CONSTRAIN_CONTRACT: TypedContract<FinishAutoConstrainParams> = TypedContract::new();
const CONSTRAINER_CONTRACT: TypedContract<ConstrainerParams> = TypedContract::new();
const TOGGLE_DRIVEN_CONTRACT: TypedContract<ToggleDrivenParams> = TypedContract::new();
const GLYPHS_CONTRACT: TypedContract<GlyphsParams> = TypedContract::new();
const SNAP_CONTRACT: TypedContract<SnapParams> = TypedContract::new();
const SNAP_STEP_CONTRACT: TypedContract<SnapStepParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.constraint.curvature", "Curvature", crate::checked!("sketch.constraint.curvature", c_smooth))
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_smooth")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::curvature)
        .contract(&CURVATURE_CONTRACT)
        .output(output_schema_for::<ConstraintAdded>)
        .params(concat!("a, b: two curves sharing an end point (curvature continuous, G2)", sketch_target_doc!())),
    CommandSpec::new("sketch.constraint.polygon", "Polygon", crate::checked!("sketch.constraint.polygon", c_polygon))
        .at("SKETCH", "CONSTRAINTS")
        .icon("c_polygon")
        .enabled(in_sketch)
        .from_selection(super::sketch_selection::polygon)
        .contract(&POLYGON_CONTRACT)
        .output(output_schema_for::<PolygonResult>)
        .params(concat!("lines: [line ids] of a closed chain: equal sides with every corner on one circle (a regular polygon)", sketch_target_doc!())),
    CommandSpec::new("sketch.auto_constrain", "AutoConstrain", crate::checked!("sketch.auto_constrain", auto_constrain))
        .at("SKETCH", "CONSTRAINTS")
        .icon("auto_constrain")
        .enabled(in_sketch)
        .contract(&AUTO_CONSTRAIN_CONTRACT)
        .output(output_schema_for::<AutoConstrainResult>)
        .params(concat!("tolerance?: mm (default 0.01), angle_tolerance?: deg (default 1), dimensions?: bool (default true), datum?: point ref the position dimensions are measured from (default the sketch origin; an unknown point is refused): infer constraints, then dimension until fully constrained", sketch_target_doc!())),
    CommandSpec::new("sketch.auto_constrain_from_datum", "AutoConstrain from Datum", crate::checked!("sketch.auto_constrain_from_datum", auto_constrain_datum))
        .at("SKETCH", "CONSTRAINTS")
        .icon("auto_constrain")
        .enabled(in_sketch)
        .contract(&AUTO_CONSTRAIN_DATUM_CONTRACT)
        .output(output_schema_for::<AutoConstrainResult>)
        .params(concat!("datum?: point ref (default the sketch origin); like AutoConstrain with positions measured from the datum", sketch_target_doc!())),
    CommandSpec::new("sketch.finish_auto_constrain", "Finish with AutoConstrain", crate::checked!("sketch.finish_auto_constrain", auto_constrain_finish))
        .at("SKETCH", "FINISH SKETCH")
        .icon("finish")
        .enabled(in_sketch)
        .contract(&FINISH_AUTO_CONSTRAIN_CONTRACT)
        .output(output_schema_for::<AutoConstrainResult>)
        .params(concat!("like AutoConstrain (tolerance?, angle_tolerance?, dimensions?, datum?), then Finish Sketch", sketch_target_doc!())),
    CommandSpec::new("sketch.constrainer", "Sketch Constrainer", crate::checked!("sketch.constrainer", smart_constrain))
        .at("SKETCH", "CREATE")
        .icon("constrainer")
        .enabled(in_sketch)
        .contract(&CONSTRAINER_CONTRACT)
        .output(output_schema_for::<ConstrainerResult>)
        .params(concat!("entities: [one or two sketch entity ids]: applies the constraint the geometry nearly has (horizontal/vertical, parallel, perpendicular, collinear, coincident, concentric, equal, tangent)", sketch_target_doc!())),
    CommandSpec::new("sketch.toggle_driven", "Toggle Driven Dimension", crate::checked!("sketch.toggle_driven", toggle_driven)).icon("dimension")
        .enabled(in_sketch)
        .contract(&TOGGLE_DRIVEN_CONTRACT)
        .output(output_schema_for::<ToggleDrivenResult>)
        .params(concat!("constraint: dimension id, driven?: bool (default toggles), name?: a read-only parameter that holds the value while the dimension is driven; a driving dimension gets a parameter with its current value, named as its read-only parameter was when it had one", sketch_target_doc!(), ". A blank `name` is ignored. Any other `name` is refused in a sheet sketch, and ignored when the dimension is driving after the call. Otherwise `name` is refused when it is not a valid parameter name or another parameter has it. When a dimension that stays driven already has a read-only parameter, `name` renames that parameter. Making a dimension driving (driven: false, or a toggle of a driven one) works only in the sketch being edited, because its check reads that sketch → constraint, driven, param? (the read-only parameter's name, when the call gives `name` and the dimension is driven after it), sketch")),
    CommandSpec::new("sketch.toggle_diameter", "Toggle Radius / Diameter", crate::checked!("sketch.toggle_diameter", toggle_diameter))
        .icon("dimension")
        .enabled(in_sketch)
        .contract(&TOGGLE_DIAMETER_CONTRACT)
        .output(output_schema_for::<ToggleDiameterResult>)
        .params(concat!("constraint: a circle's or an arc's radius or diameter dimension id, or the distance from a point or line to a construction line, centreline or axis (shown as a diameter: twice the distance); diameter?: bool (default: the other one). The circle stays the same size: its parameter is halved or doubled (a plain value is rewritten, an expression becomes `(e) / 2` or `2 * (e)`); refused when anything else uses that parameter", sketch_target_doc!())),
    CommandSpec::new("sketch.glyphs", "Constraint Glyphs", crate::checked!("sketch.glyphs", glyphs)).icon("eye")
        .enabled(in_sketch)
        .noundo().read_only()
        .contract(&GLYPHS_CONTRACT)
        .output(output_schema_for::<GlyphsResult>)
        .params(concat!("Returns every constraint with where to draw its glyph (sketch coordinates)", sketch_target_doc!())),
    CommandSpec::new("sketch.snap", "Snap Inference", crate::checked!("sketch.snap", snap)).icon("snap")
        .enabled(in_sketch)
        .noundo().read_only()
        .contract(&SNAP_CONTRACT)
        .output(output_schema_for::<SnapResult>)
        .params("at: [x,y], from?: [x,y] (previous click), radius?: mm (snap distance, default 1): what a click there would snap to and infer"),
    CommandSpec::new("sketch.snap.next", "Next Snap", crate::checked!("sketch.snap.next", snap_next)).in_sketch_part().icon("snap")
        .key("CloseBracket")
        .enabled(in_sketch)
        .noundo().doc_only()
        .contract(&SNAP_STEP_CONTRACT)
        .output(output_schema_for::<SnapStep>)
        .params("no parameters → step: 1; while a sketch tool places a point, the window holds its snap on the next curve, crossing, midpoint or point, going outwards from the cursor and round to the nearest again; the click places the point there. Never edits the design"),
    CommandSpec::new("sketch.snap.previous", "Previous Snap", crate::checked!("sketch.snap.previous", snap_previous)).in_sketch_part().icon("snap")
        .key("OpenBracket")
        .enabled(in_sketch)
        .noundo().doc_only()
        .contract(&SNAP_STEP_CONTRACT)
        .output(output_schema_for::<SnapStep>)
        .params("no parameters → step: -1; as sketch.snap.next, the other way round. Never edits the design"),
    CommandSpec::new("sketch.snap.hold", "Hold Snap", crate::checked!("sketch.snap.hold", snap_hold)).in_sketch_part().icon("snap")
        .key("Backslash")
        .enabled(in_sketch)
        .noundo().doc_only()
        .contract(&SNAP_STEP_CONTRACT)
        .output(output_schema_for::<SnapStep>)
        .params("no parameters → step: 0; while a sketch tool places a point, the window holds the snap it has taken, as sketch.snap.next holds the next one. Its key holds it only while it is down. Never edits the design"),
];

fn snap_next(_s: &mut Session, _p: &Value) -> Result<Value> {
    reply("sketch.snap.next", SnapStep { step: 1, param_warnings: Vec::new() })
}

fn snap_previous(_s: &mut Session, _p: &Value) -> Result<Value> {
    reply("sketch.snap.previous", SnapStep { step: -1, param_warnings: Vec::new() })
}

fn snap_hold(_s: &mut Session, _p: &Value) -> Result<Value> {
    reply("sketch.snap.hold", SnapStep { step: 0, param_warnings: Vec::new() })
}

fn c_smooth(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.curvature";
    let p = &super::sketch_project::project_operands(s, p, cmd, &["a", "b"])?;
    let (mut before, mut residual) = (None, None);
    let (id, info) = edit(s, p, cmd, true, |sk, _| {
        let a = curve(sk, p.get("a"), cmd)?;
        let b = curve(sk, p.get("b"), cmd)?;
        refuse_straight_end(sk, a, b, cmd)?;
        before = Some(dof_now(sk));
        // When a curve meets a projected curve at coinciding endpoints (different point indices),
        // tie the endpoints with Coincident so the joint stays attached while solving G2.
        if let Some((pa, pb)) = sk.smooth_ends(a, b)
            && pa != pb
            && !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p == pa && q == pb) || (p == pb && q == pa)))
        {
            add_c(sk, ConstraintKind::Coincident { p: pa, q: pb })?;
        }
        let id = add_c(sk, ConstraintKind::Smooth { a, b })?;
        residual = residual_of(sk, &id);
        Ok(id)
    })?;
    let by = redundancy(s, p, cmd, before, &info, residual, &id)?;
    let (redundant, determined_by) = redundant_part(p, cmd, by)?;
    reply(cmd, ConstraintAdded { constraint: id, sketch: info, redundant, determined_by, created: None, param_warnings: Vec::new() })
}

/// A fit point spline without tangent handles has no curvature at its ends, so it can never match an
/// arc or a trimmed ellipse there: the solver would have to flatten the ellipse to a line. With
/// tangent handles its end can bend.
fn refuse_straight_end(sk: &Sketch, a: usize, b: usize, cmd: &str) -> Result<()> {
    let kind = |c: usize| sk.curves.get(c).map(|c| &c.kind);
    for (spline, round) in [(a, b), (b, a)] {
        if matches!(kind(spline), Some(CurveKind::Spline { control: false, periodic: false, handles, .. }) if handles.is_empty())
            && matches!(kind(round), Some(CurveKind::Arc { .. } | CurveKind::EllipticalArc { .. }))
        {
            let id = |c: usize| sk.curves.get(c).map(|c| c.id.as_str()).unwrap_or_default();
            return Err(bad(
                cmd,
                format!(
                    "`{}` has no curvature at its ends, so it cannot match the curvature of `{}`. Add tangent handles to `{0}` first (sketch.spline.handles)",
                    id(spline),
                    id(round)
                ),
            ));
        }
    }
    Ok(())
}

/// A command's reply as JSON: they build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// What a new constraint's reply says of redundancy: whether it is, and by which constraints. A
/// redundant one is refused when the call asked for `if_redundant: "refuse"`.
fn redundant_part(p: &Value, cmd: &str, by: Option<Vec<String>>) -> Result<(bool, Option<Vec<String>>)> {
    match by {
        Some(by) => {
            keep_redundant(p, cmd, &by)?;
            Ok((true, Some(by)))
        }
        None => Ok((false, None)),
    }
}

fn curve(sk: &Sketch, v: Option<&Value>, cmd: &str) -> Result<usize> {
    let id = v.and_then(Value::as_str).ok_or_else(|| bad(cmd, "expected a curve id"))?;
    sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))
}

fn c_polygon(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constraint.polygon";
    let ids = string_list(cmd, p, "lines")?;
    if ids.len() < 3 || ids.len() > 200 {
        return Err(bad(cmd, "`lines` must list 3 to 200 lines of a closed chain"));
    }
    let (out, info) = edit(s, p, cmd, true, |sk, _| {
        let ls: Vec<usize> = ids.iter().map(|i| sk.curve_index(i).ok_or_else(|| bad(cmd, format!("unknown curve `{i}`")))).collect::<Result<_>>()?;
        let mut corners: Vec<usize> = Vec::new();
        for l in &ls {
            match sk.curves.get(*l).map(|c| &c.kind) {
                Some(CurveKind::Line { a, b }) => {
                    for q in [*a, *b] {
                        if !corners.contains(&q) {
                            corners.push(q);
                        }
                    }
                }
                _ => return Err(bad(cmd, "the polygon must be made of lines")),
            }
        }
        if corners.len() != ls.len() {
            return Err(bad(cmd, "the lines must form one closed chain"));
        }
        let pts: Vec<Vec2> = corners.iter().filter_map(|q| sk.point(*q)).collect();
        let c = pts.iter().fold(Vec2::ZERO, |a, q| a + *q) / pts.len() as f64;
        let r = pts.iter().map(|q| q.dist(c)).sum::<f64>() / pts.len() as f64;
        let circ = sk.add_circle(c, r.max(1e-6), None, None)?;
        if let Some(cu) = sk.curves.get_mut(circ) {
            cu.construction = true;
        }
        let mut cons = Vec::new();
        for w in ls.windows(2) {
            cons.push(add_c(sk, ConstraintKind::Equal { a: w[0], b: w[1] })?);
        }
        for q in corners {
            cons.push(add_c(sk, ConstraintKind::PointOnCurve { p: q, c: circ })?);
        }
        Ok(cons)
    })?;
    reply(cmd, PolygonResult { constraints: out, sketch: info, created: None, param_warnings: Vec::new() })
}

/// Most times AutoConstrain solves the sketch.
const MAX_TRIALS: usize = 2000;

/// The solves AutoConstrain has left, and how far it is through what it may add.
struct Search {
    trials: usize,
    max_trials: usize,
    /// Constraints and dimensions judged, of `total`: said to whoever watches the command.
    judged: usize,
    total: usize,
    /// Something was left untried because no solves were left.
    stopped: bool,
}

impl Search {
    /// Count one more solve against the limit; false when none is left, or the command was cancelled.
    fn take_trial(&mut self) -> bool {
        if solidcraft_doc::progress::cancelled() {
            return false;
        }
        if self.trials >= self.max_trials {
            self.stopped = true;
            return false;
        }
        self.trials += 1;
        true
    }

    /// `n` more constraints or dimensions are judged.
    fn judge(&mut self, n: usize) {
        self.judged += n;
        solidcraft_doc::progress::item(Some(("", self.judged, self.total)));
    }
}

/// `sk` solved with the constraints `ks` as well, and what that solve reports; None when one of
/// them can't be added or they don't solve together.
fn solved_with<'a>(sk: &Sketch, ks: impl IntoIterator<Item = &'a ConstraintKind>) -> Option<(Sketch, SolveReport)> {
    let mut trial = sk.clone();
    let mut batch = trial.batch();
    for k in ks {
        batch.add_constraint(k.clone(), None).ok()?;
    }
    let rep = solidcraft_sketch::solve_with(&mut trial, &solidcraft_sketch::Hold::default(), None, solidcraft_sketch::Analysis::Freedom, None);
    rep.ok().then_some((trial, rep))
}

/// Dimensions at the values the sketch already has, sorted into those that remove a degree of
/// freedom and those that the constraints before them already imply. Such dimensions move
/// nothing, so one solve judges many of them (#40053).
struct MeasuredDims {
    /// The sketch with the dimensions kept so far, still without parameters.
    sk: Sketch,
    /// The degrees of freedom left, with those that only a touch holds since the first dimension:
    /// a distance along X to a point that a distance holds on the X axis leaves the point's height
    /// to the touch of the two, so it says nothing new and neither size can be changed (#43966).
    free: usize,
    /// The freedoms that only a touch held before the first dimension. No dimension is for them.
    touching: usize,
    search: Search,
    /// The dimensions kept, by their place in the order they are to be added in.
    kept: Vec<(usize, ConstraintKind)>,
}

impl MeasuredDims {
    /// [`Self::free`] as `rep` finds it.
    fn free_in(&self, rep: &SolveReport) -> usize {
        rep.dof + rep.touching.saturating_sub(self.touching)
    }

    /// Keep the dimensions of `group` that remove a degree of freedom beside the ones before
    /// them, as trying them one at a time would. `removes`: how many degrees of freedom the whole
    /// group removes, when that is known.
    ///
    /// A group that removes as many as it has dimensions is kept whole and one that removes
    /// none is left out whole; any other is halved. The second half removes what the first left
    /// of the group's count, so a group never takes more solves than it has dimensions, unless
    /// it holds dimensions that can't be solved.
    fn keep(&mut self, group: &[(usize, ConstraintKind)], removes: Option<usize>) {
        if group.is_empty() || self.free == 0 || removes == Some(0) {
            return self.search.judge(group.len());
        }
        let removes = removes.or_else(|| {
            if !self.search.take_trial() {
                return Some(0);
            }
            solved_with(&self.sk, group.iter().map(|(_, k)| k)).map(|(_, rep)| self.free.saturating_sub(self.free_in(&rep)))
        });
        if removes == Some(0) {
            return self.search.judge(group.len());
        }
        if removes == Some(group.len()) {
            let mut batch = self.sk.batch();
            for (at, k) in group {
                if batch.add_constraint(k.clone(), None).is_ok() {
                    self.free = self.free.saturating_sub(1);
                    self.kept.push((*at, k.clone()));
                }
            }
            return self.search.judge(group.len());
        }
        if group.len() < 2 {
            return self.search.judge(group.len());
        }
        let (first, second) = group.split_at(group.len() / 2);
        let before = self.free;
        self.keep(first, None);
        let taken = before.saturating_sub(self.free);
        // With no solves left the first half may be unjudged, so what is left of the count could
        // be its own: the second half is not judged by it either.
        let left = removes.filter(|_| self.search.trials < self.search.max_trials).and_then(|r| r.checked_sub(taken));
        self.keep(second, left.filter(|r| *r <= second.len()));
    }
}

/// `dims` with the first of each connected shape first, then the second of each, and so on.
/// Shapes don't affect each other's dimensions, and in a sketch of many alike ones the same
/// dimensions are implied in each, so those now stand together.
fn by_shape(sk: &Sketch, dims: Vec<(usize, ConstraintKind)>) -> Vec<(usize, ConstraintKind)> {
    let mut shape: Vec<usize> = (0..sk.points.len()).collect();
    let root = |shape: &[usize], mut p: usize| {
        while let Some(&up) = shape.get(p).filter(|up| **up != p) {
            p = up;
        }
        p
    };
    let points = |c: usize| sk.curves.get(c).map(|c| c.kind.point_ids()).unwrap_or_default();
    let named = |k: &ConstraintKind| {
        let (mut ps, cs) = k.indices();
        ps.extend(cs.into_iter().flat_map(points));
        ps
    };
    // The origin is fixed, so what meets there still doesn't affect each other.
    for ps in (0..sk.curves.len()).map(points).chain(sk.constraints.iter().map(|c| named(&c.kind))) {
        let mut roots = ps.into_iter().filter(|p| *p != 0).map(|p| root(&shape, p)).collect::<Vec<_>>();
        roots.sort_unstable();
        let Some(&low) = roots.first() else { continue };
        for r in roots {
            if let Some(up) = shape.get_mut(r) {
                *up = low;
            }
        }
    }
    let mut count = std::collections::HashMap::<usize, usize>::new();
    let mut turn: Vec<_> = dims
        .into_iter()
        .map(|d| {
            let of = named(&d.1).last().map(|p| root(&shape, *p)).unwrap_or_default();
            let n = count.entry(of).or_default();
            *n += 1;
            (*n, d)
        })
        .collect();
    turn.sort_by_key(|(n, _)| *n);
    turn.into_iter().map(|(_, d)| d).collect()
}

/// What AutoConstrain did to a sketch.
struct AutoConstrained {
    /// The ids of what it added.
    added: Vec<String>,
    /// The degrees of freedom left.
    dof: usize,
    /// It ran out of solves with freedom left and something still untried.
    stopped: bool,
}

/// Constrain `sk`, with the report `solved`, in at most `max_trials` solves.
fn run_auto(
    sk: &mut Sketch,
    doc: &mut solidcraft_doc::Document,
    p: &Value,
    datum: usize,
    solved: &SolveReport,
    max_trials: usize,
) -> Result<AutoConstrained> {
    use ConstraintKind::*;
    let tol = num(p, "tolerance").filter(|t| *t > 0.0).unwrap_or(0.01);
    let atol = num(p, "angle_tolerance").filter(|t| *t > 0.0).unwrap_or(1.0).to_radians();
    let dims = crate::params::bool_(p, "dimensions").unwrap_or(true);
    let n0 = sk.constraints.len();
    // A freedom that only a touch takes away still wants a relation: without the tangent, the end
    // of a line that touches an arc drifts along it when a size changes (#43692).
    let unheld = |rep: &SolveReport| rep.dof + rep.touching;
    let (mut dof, mut loose) = (solved.dof, unheld(solved));
    // Relations are found as the search goes, so only the dimensions are counted ahead.
    let mut search = Search { trials: 0, max_trials, judged: 0, total: if dims { sk.curves.len() + 2 * sk.points.len() } else { 0 }, stopped: false };
    // A group keeps its shape: a relation among its members, or with its axis, would only lock
    // its pose.
    let groups = sk.group_members_now(true);
    // A group open for editing its contents: only relations among its contents, which hold it
    // in shape once it closes; everything else stays where it is while it is open.
    let open = sk.open_contents();
    let outside_open = |k: &ConstraintKind| {
        open.as_ref().is_some_and(|(points, curves)| {
            let (ps, cs) = k.indices();
            !(ps.iter().all(|p| points.get(*p).copied().unwrap_or(false)) && cs.iter().all(|c| curves.get(*c).copied().unwrap_or(false)))
        })
    };
    let left_out = |k: &ConstraintKind| groups.hold(k) || outside_open(k);
    // Add `k` if it removes a degree of freedom and the sketch still solves.
    let mut attempt = |sk: &mut Sketch, k: ConstraintKind| {
        // One it has already takes no solve, so running the command again goes on where it stopped.
        if loose == 0 || left_out(&k) || sk.constraints.iter().any(|c| c.kind == k) || !search.take_trial() {
            return;
        }
        if let Some((solved, rep)) = solved_with(sk, [&k]).filter(|(_, rep)| unheld(rep) < loose) {
            *sk = solved;
            (dof, loose) = (rep.dof, unheld(&rep));
        }
    };
    // Coincident points.
    let np = sk.points.len();
    for i in 0..np {
        for j in (i + 1)..np {
            let (Some(a), Some(b)) = (sk.point(i), sk.point(j)) else { continue };
            if a.dist(b) <= tol {
                attempt(sk, Coincident { p: i, q: j });
            }
        }
    }
    // Horizontal / vertical lines, tangent line–arc and arc–arc joints.
    let nc = sk.curves.len();
    for i in 0..nc {
        if let Some(CurveKind::Line { a, b }) = sk.curves.get(i).map(|c| c.kind.clone())
            && let (Some(pa), Some(pb)) = (sk.point(a), sk.point(b))
        {
            let ang = (pb - pa).angle();
            let off_h = ang.det_sin().abs().det_asin();
            let off_v = ang.det_cos().abs().det_asin();
            if off_h <= atol {
                attempt(sk, Horizontal { l: i });
            } else if off_v <= atol {
                attempt(sk, Vertical { l: i });
            }
        }
    }
    // Curves meet at a corner where they share a point, and where each has its own held on the same
    // place: two ends drawn on the sketch origin are both coincident with it (#43833).
    let places = sk.coincident_groups();
    let place = |p: usize| places.get(p).copied().unwrap_or(p);
    for i in 0..nc {
        for j in (i + 1)..nc {
            let (Some(ci), Some(cj)) = (sk.curves.get(i), sk.curves.get(j)) else { continue };
            let round = |k: &CurveKind| matches!(k, CurveKind::Arc { .. } | CurveKind::Circle { .. });
            if !(round(&ci.kind) || round(&cj.kind)) {
                continue;
            }
            let (Some((a0, a1)), Some((b0, b1))) = (ci.kind.ends(), cj.kind.ends()) else { continue };
            let corner = [(a0, b0), (a0, b1), (a1, b0), (a1, b1)].into_iter().find(|(p, q)| place(*p) == place(*q));
            let Some((end_i, end_j)) = corner else { continue };
            let dir = |c: usize, end: usize| -> Option<Vec2> {
                let k = sk.curves.get(c)?.kind.clone();
                let q = sk.point(end)?;
                match k {
                    CurveKind::Line { a, b } => (sk.point(b)? - sk.point(a)?).normalized(),
                    CurveKind::Arc { c, .. } => (q - sk.point(c)?).perp().normalized(),
                    _ => None,
                }
            };
            if let (Some(u), Some(v)) = (dir(i, end_i), dir(j, end_j))
                && u.cross(v).abs() <= atol.det_sin()
            {
                attempt(sk, Tangent { a: i, b: j });
            }
        }
    }
    if dims {
        let mut sizes = Vec::new();
        // Construction curves have degrees of freedom too: locating a circle's centre
        // does not constrain its radius. Dimension them just like profile curves.
        for i in 0..nc {
            let k = match sk.curves.get(i).map(|c| c.kind.clone()) {
                Some(CurveKind::Circle { r, .. }) => Diameter { c: i, value: 2.0 * r },
                Some(CurveKind::Arc { .. }) => Radius { c: i, value: sk.radius(i).unwrap_or(1.0) },
                Some(kind) if kind.lead_in().is_some() => Radius { c: i, value: sk.round_radius(i).unwrap_or(1.0) },
                Some(CurveKind::Line { a, b }) => Length { l: i, value: sk.point(a).zip(sk.point(b)).map(|(x, y)| x.dist(y)).unwrap_or(1.0) },
                _ => continue,
            };
            sizes.push((i, k));
        }
        // Positions from the datum.
        let d = sk.point(datum).unwrap_or_default();
        let (mut across, mut up) = (Vec::new(), Vec::new());
        for i in 0..sk.points.len() {
            if i == datum {
                continue;
            }
            let Some(q) = sk.point(i) else { continue };
            across.push((nc + 2 * i, DistanceX { p: datum, q: i, value: (q.x - d.x).abs() }));
            up.push((nc + 2 * i + 1, DistanceY { p: datum, q: i, value: (q.y - d.y).abs() }));
        }
        let mut measured = MeasuredDims { sk: sk.clone(), free: dof, touching: loose.saturating_sub(dof), search, kept: Vec::new() };
        // X before Y: along a chain of sized lines every X removes a freedom and then no Y does,
        // while the two in turn would have to be told apart one by one.
        for mut group in [sizes, across, up] {
            group.retain(|(_, k)| !left_out(k));
            measured.keep(&by_shape(sk, group), None);
        }
        dof = measured.free;
        // Some of what is left may be held by a touch, which the sketch does not count as free.
        if dof > 0
            && let Some((_, rep)) = solved_with(&measured.sk, [])
        {
            dof = rep.dof;
        }
        search = measured.search;
        solidcraft_doc::progress::item(None);
        measured.kept.sort_by_key(|(at, _)| *at);
        let mut batch = sk.batch();
        for (_, k) in measured.kept {
            let Some(v) = k.value() else { continue };
            let (unit, e) = doc.measured_length(v);
            let param = doc.new_model_param(&e, &unit)?;
            batch.add_constraint(k, Some(param)).map_err(|e| bad("sketch.auto_constrain", e.to_string()))?;
        }
    }
    let added = sk.constraints.iter().skip(n0).map(|c| c.id.clone()).collect();
    Ok(AutoConstrained { added, dof, stopped: search.stopped && dof > 0 })
}

fn auto(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    let live_driven = super::sketch::measured_now(s);
    let (AutoConstrained { added, dof, stopped }, info) = edit(s, p, cmd, false, |sk, doc| {
        let datum = match str_(p, "datum") {
            Some(r) => sk.resolve_point(r).ok_or_else(|| bad(cmd, format!("unknown point `{r}`")))?,
            None => 0,
        };
        // Values of existing dimensions must be applied (and reached from the stored solved
        // state) before judging degrees of freedom; a sketch they would turn over keeps its
        // stored geometry, as the edit's own solve then refuses them.
        let rep = super::sketch::solve_current(sk, doc, live_driven.as_ref())?;
        if !rep.keeps_orientation() {
            return Err(bad(cmd, rep.failure(|f| format!("the sketch constraints conflict ({f})"))));
        }
        // This is the exact state just solved for the current parameter values. Trials update
        // its freedom whenever they change constraints; no separate initial solve is needed.
        run_auto(sk, doc, p, datum, &rep, MAX_TRIALS)
    })?;
    reply(cmd, AutoConstrainResult { added, dof, stopped, sketch: info, created: None, param_warnings: Vec::new() })
}

fn auto_constrain(s: &mut Session, p: &Value) -> Result<Value> {
    auto(s, p, "sketch.auto_constrain")
}
fn auto_constrain_datum(s: &mut Session, p: &Value) -> Result<Value> {
    auto(s, p, "sketch.auto_constrain_from_datum")
}
fn auto_constrain_finish(s: &mut Session, p: &Value) -> Result<Value> {
    let id = sketch_store::active(s);
    let open = id.is_some_and(|id| sketch_store::read(&s.doc, id).is_ok_and(|sk| sk.open_group_now().is_some()));
    let mut r = auto(s, p, "sketch.finish_auto_constrain")?;
    super::sketch_group::close_on_leaving_checked(s, "sketch.finish_auto_constrain")?;
    // Closing the group it left open changes the freedom the reply reports.
    if open && let Some(id) = id {
        let mut sk = sketch_store::read(&s.doc, id)?.clone();
        let rep = super::sketch::solve_current(&mut sk, &s.doc, super::sketch::measured_now(s).as_ref())?;
        r["dof"] = Value::from(rep.shown_dof());
        r["sketch"] = serde_json::to_value(super::sketch::solve_info(&rep)).unwrap_or(Value::Null);
    }
    s.active_sketch = None;
    s.sketching_view = None;
    // As Finish Sketch: a sketch opened with a temporary rollback puts the later features back. The steps
    // of its edit stay, as this command is a step of its own: Undo opens the sketch again (#43337).
    if let Some(marker) = s.sketch_entry.take().filter(|entry| Some(entry.sketch) == id).and_then(|entry| entry.restore_marker) {
        super::sketch::restore_history_marker(s, marker);
        s.selection.clear();
    } else if let Some(sketch) = id {
        super::sketch::qualify_selected_sketch_points(s, sketch);
    }
    s.revision += 1;
    Ok(r)
}

/// The constraint two entities (or one line) are closest to satisfying.
fn guess(sk: &Sketch, ents: &[String], cmd: &str) -> Result<ConstraintKind> {
    use ConstraintKind::*;
    let ent = |r: &str| -> Result<(Option<usize>, Option<usize>)> {
        if let Some(c) = sk.curve_index(r) {
            return Ok((None, Some(c)));
        }
        sk.resolve_point(r).map(|p| (Some(p), None)).ok_or_else(|| bad(cmd, format!("unknown sketch entity `{r}`")))
    };
    let line_dir = |c: usize| match sk.shape(c) {
        Some(solidcraft_sketch::Shape::Line { a, b }) => (b - a).normalized(),
        _ => None,
    };
    let round = |c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. }));
    match ents {
        [a] => {
            let (_, Some(c)) = ent(a)? else { return Err(bad(cmd, "pick a line, or two entities")) };
            let d = line_dir(c).ok_or_else(|| bad(cmd, "a single entity must be a line"))?;
            Ok(if d.x.abs() >= d.y.abs() { Horizontal { l: c } } else { Vertical { l: c } })
        }
        [a, b] => match (ent(a)?, ent(b)?) {
            ((Some(p), _), (Some(q), _)) => Ok(Coincident { p, q }),
            ((Some(p), _), (_, Some(c))) | ((_, Some(c)), (Some(p), _)) => {
                // A point at a curve's centre is concentric-like: coincident with the centre.
                if let Some(cp) = sk.curves.get(c).and_then(|cu| match cu.kind {
                    CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(c),
                    _ => None,
                }) && sk.point(cp).zip(sk.point(p)).is_some_and(|(x, y)| x.dist(y) < sk.radius(c).unwrap_or(1.0) * 0.25)
                {
                    return Ok(Coincident { p, q: cp });
                }
                Ok(PointOnCurve { p, c })
            }
            ((_, Some(x)), (_, Some(y))) => {
                if let (Some(u), Some(v)) = (line_dir(x), line_dir(y)) {
                    let cross = u.cross(v).abs();
                    if cross < 0.2 {
                        // Parallel; on one line → collinear.
                        let off = match (sk.shape(x), sk.shape(y)) {
                            (Some(solidcraft_sketch::Shape::Line { a, .. }), Some(solidcraft_sketch::Shape::Line { a: b0, .. })) => {
                                u.cross(b0 - a).abs()
                            }
                            _ => f64::INFINITY,
                        };
                        let len = sk.polyline(x).windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
                        return Ok(if off < len * 0.05 { Collinear { a: x, b: y } } else { Parallel { a: x, b: y } });
                    }
                    if u.dot(v).abs() < 0.2 {
                        return Ok(Perpendicular { a: x, b: y });
                    }
                    return Ok(Equal { a: x, b: y });
                }
                if round(x) && round(y) {
                    let (cx, cy) = (sk.center(x).unwrap_or_default(), sk.center(y).unwrap_or_default());
                    let (rx, ry) = (sk.radius(x).unwrap_or(1.0), sk.radius(y).unwrap_or(1.0));
                    if cx.dist(cy) < 0.25 * rx.min(ry) {
                        return Ok(Concentric { a: x, b: y });
                    }
                    let d = cx.dist(cy);
                    if (d - (rx + ry)).abs() < 0.15 * rx.min(ry) || (d - (rx - ry).abs()).abs() < 0.15 * rx.min(ry) {
                        return Ok(Tangent { a: x, b: y });
                    }
                    return Ok(Equal { a: x, b: y });
                }
                Ok(Tangent { a: x, b: y })
            }
            _ => Err(bad(cmd, "cannot constrain that combination")),
        },
        _ => Err(bad(cmd, "`entities` must list one or two entities")),
    }
}

fn smart_constrain(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.constrainer";
    let ents = string_list(cmd, p, "entities")?;
    let (mut before, mut residual) = (None, None);
    let mut name = "";
    let (id, info) = edit(s, p, cmd, true, |sk, _| {
        let k = guess(sk, &ents, cmd)?;
        name = k.name();
        before = Some(dof_now(sk));
        let id = add_c(sk, k)?;
        residual = residual_of(sk, &id);
        Ok(id)
    })?;
    let by = redundancy(s, p, cmd, before, &info, residual, &id)?;
    let (redundant, determined_by) = redundant_part(p, cmd, by)?;
    reply(
        cmd,
        ConstrainerResult {
            constraint: id,
            sketch: info,
            redundant,
            determined_by,
            kind: name.to_string(),
            created: None,
            param_warnings: Vec::new(),
        },
    )
}

fn toggle_driven(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.toggle_driven";
    let cid = str_(p, "constraint").ok_or_else(|| bad(cmd, "`constraint` must be a dimension id"))?.to_string();
    let want = crate::params::bool_(p, "driven");
    let driven_name = str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    if s.sheet_sketching() && driven_name.is_some() {
        return Err(bad(cmd, "a sheet sketch dimension cannot define a parameter"));
    }
    if let Some(reply) = super::sketch_3d::toggle_driven_3d(s, p, cmd, &cid, want, driven_name.as_deref())? {
        return Ok(reply);
    }
    let mut before = None;
    let ((driven, param_out), info) = edit(s, p, cmd, true, |sk, doc| {
        let c = sk.constraints.iter().find(|c| c.id == cid).cloned().ok_or_else(|| bad(cmd, format!("no constraint `{cid}`")))?;
        super::sketch_group::refuse_held(sk, &cid, cmd)?;
        let v = c.kind.value().ok_or_else(|| bad(cmd, format!("`{cid}` is not a dimension")))?;
        let driven = want.unwrap_or(!c.driven);
        if driven == c.driven {
            if driven && let Some(ref dname) = driven_name {
                if c.driven_param.as_deref() == Some(dname.as_str()) {
                    return Ok((true, Some(dname.clone())));
                }
                if let Some(old) = c.driven_param.as_deref() {
                    doc.rename_param(old, dname)?;
                    if let Some(slot) = sk.constraints.iter_mut().find(|c| c.id == cid) {
                        slot.driven_param = Some(dname.clone());
                    }
                    return Ok((true, Some(dname.clone())));
                }
                if let Some(why) = doc.flat_parameter_name_problem(dname) {
                    return Err(bad(cmd, format!("name: {why}")));
                }
                if doc.param(dname).is_some()
                    || doc.text_param(dname).is_some()
                    || doc.is_driven_param(dname)
                    || doc.features.iter().any(|f| f.param_names.iter().any(|x| x == dname))
                {
                    return Err(bad(cmd, format!("name: there is already a parameter `{dname}`")));
                }
                if let Some(slot) = sk.constraints.iter_mut().find(|c| c.id == cid) {
                    slot.driven_param = Some(dname.clone());
                }
                return Ok((true, Some(dname.clone())));
            }
            return Ok((driven, None));
        }
        // A point that crossed the edge of a circle while its dimension only measured stays where
        // it is once the dimension drives.
        let mut kind = c.kind.clone();
        solidcraft_sketch::settle_point_side(sk, &mut kind);
        let slot = sk.constraints.iter_mut().find(|c| c.id == cid).ok_or_else(|| bad(cmd, "constraint"))?;
        if driven {
            let old_param = slot.param.take();
            slot.driven = true;
            if let Some(ref dname) = driven_name {
                if let Some(why) = doc.flat_parameter_name_problem(dname) {
                    return Err(bad(cmd, format!("name: {why}")));
                }
                let reusing_own = old_param.as_deref() == Some(dname.as_str()) && doc.param(dname).is_some_and(|p| p.model);
                if !reusing_own
                    && (doc.param(dname).is_some()
                        || doc.text_param(dname).is_some()
                        || doc.is_driven_param(dname)
                        || doc.features.iter().any(|f| f.param_names.iter().any(|x| x == dname)))
                {
                    return Err(bad(cmd, format!("name: there is already a parameter `{dname}`")));
                }
                if reusing_own {
                    doc.params.retain(|p| p.name != *dname);
                }
                slot.driven_param = Some(dname.clone());
                return Ok((true, Some(dname.clone())));
            }
            slot.driven_param = None;
            return Ok((true, None));
        }
        let (unit, e) =
            if c.kind.is_angle() { ("deg".into(), format!("{} deg", (v.to_degrees() * 1e6).round() / 1e6)) } else { doc.design_length(v) };
        let old_driven = slot.driven_param.take();
        slot.driven = false;
        slot.kind = kind;
        slot.param = Some(match old_driven {
            Some(old_name) => {
                doc.params.push(solidcraft_doc::Param { name: old_name.clone(), expr: e, unit, comment: String::new(), model: true });
                old_name
            }
            None => doc.new_model_param(&e, &unit)?,
        });
        before = None;
        Ok((false, None))
    })?;
    if !driven {
        // Making it driving must not over-constrain: compare with the sketch without it.
        let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch"))?;
        let mut sk = sketch_store::read(&s.doc, id)?.clone();
        if let Some(c) = sk.constraints.iter_mut().find(|c| c.id == cid) {
            c.driven = true;
        }
        sk.refresh_offsets()?;
        before = Some(dof_now(&sk));
        // It holds (its parameter takes the value it measures), so it can only be redundant.
        if let Some(by) = redundancy(s, p, cmd, before, &info, Some(0.0), &cid)? {
            return Err(bad(cmd, format!("that dimension is already determined by {}; it stays driven", listed(&by))));
        }
    }
    s.doc_mut().prune_model_params();
    reply(cmd, ToggleDrivenResult { constraint: cid, driven, param: param_out, sketch: info, created: None, param_warnings: Vec::new() })
}

/// What a radius / diameter toggle acts on.
#[derive(Clone, Copy)]
enum Target {
    /// A circle or an arc.
    Round(usize),
    /// A point and the reference line it is measured from.
    Linear(usize, usize),
}

/// Whether line `l` is a reference line a distance can be shown across as a diameter: a
/// construction line, a centreline, or a sketch or origin axis.
fn reference_line(sk: &Sketch, l: usize) -> bool {
    let Some(c) = sk.curves.get(l) else {
        return false;
    };
    matches!(c.kind, CurveKind::Line { .. })
        && (c.construction
            || c.centerline
            || c.link.as_deref().and_then(|k| sk.link(k)).is_some_and(|k| {
                matches!(
                    k.source,
                    solidcraft_sketch::LinkSource::Axis { .. }
                        | solidcraft_sketch::LinkSource::ConstructionAxis { .. }
                        | solidcraft_sketch::LinkSource::SketchAxis { .. }
                )
            }))
}

fn toggle_diameter(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.toggle_diameter";
    let cid = str_(p, "constraint").ok_or_else(|| bad(cmd, "`constraint` must be a dimension id"))?.to_string();
    let want = crate::params::bool_(p, "diameter");
    let sketch = sketch_store::target(s, p, cmd)?;
    let (diameter, info) = edit(s, p, cmd, true, |sk, doc| {
        let c = sk.constraints.iter().find(|c| c.id == cid).cloned().ok_or_else(|| bad(cmd, format!("no constraint `{cid}`")))?;
        let round = |curve: usize| sk.curves.get(curve).is_some_and(|c| c.kind.is_round());
        // A circle, an arc or a curvature-continuous round (radius / diameter), or a point measured from a reference line (a
        // construction line, a centreline or an axis): the distance, or twice it (#20660).
        let (curve, value, now) = match c.kind {
            ConstraintKind::Radius { c, value } if round(c) => (Target::Round(c), value, false),
            ConstraintKind::Diameter { c, value } if round(c) => (Target::Round(c), value, true),
            ConstraintKind::PointLineDistance { p, l, value } if reference_line(sk, l) => (Target::Linear(p, l), value, false),
            ConstraintKind::LinearDiameter { p, l, value } => (Target::Linear(p, l), value, true),
            _ => {
                return Err(bad(
                    cmd,
                    format!("`{cid}` is not a circle's or an arc's radius or diameter dimension, or a distance from a construction line"),
                ));
            }
        };
        let diameter = want.unwrap_or(!now);
        if diameter == now {
            return Ok(diameter);
        }
        // The geometry keeps its size: the value shown doubles or halves.
        let value = if diameter { 2.0 * value } else { value / 2.0 };
        let kind = match (curve, diameter) {
            (Target::Round(c), true) => ConstraintKind::Diameter { c, value },
            (Target::Round(c), false) => ConstraintKind::Radius { c, value },
            (Target::Linear(p, l), true) => ConstraintKind::LinearDiameter { p, l, value },
            (Target::Linear(p, l), false) => ConstraintKind::PointLineDistance { p, l, value },
        };
        // Its parameter now holds the other measure, so the circle keeps its size; another user
        // of that parameter would change size with it.
        if let Some(name) = &c.param {
            let others: Vec<String> = doc
                .param_users(name)
                .into_iter()
                .filter(
                    |u| !matches!(u, solidcraft_doc::ParamUser::Dimension { feature, constraint, .. } if *feature == sketch && *constraint == cid),
                )
                .map(|u| u.describe())
                .collect();
            if !others.is_empty() {
                return Err(bad(cmd, format!("`{name}` is also used by {}; switching `{cid}` would change them", others.join(", "))));
            }
            let e = doc.param(name).map(|p| p.expr.clone()).ok_or_else(|| bad(cmd, format!("no parameter `{name}`")))?;
            let e = if solidcraft_doc::expr::references(&e).is_empty() {
                doc.design_length(value).1
            } else if diameter {
                format!("2 * ({})", solidcraft_doc::expr::without_formula_marker(&e))
            } else {
                format!("({}) / 2", solidcraft_doc::expr::without_formula_marker(&e))
            };
            doc.set_param(name, &e, None, None).map_err(|e| bad(cmd, e.to_string()))?;
        }
        let slot = sk.constraints.iter_mut().find(|c| c.id == cid).ok_or_else(|| bad(cmd, "constraint"))?;
        slot.kind = kind;
        Ok(diameter)
    })?;
    let reply = ToggleDiameterResult { constraint: cid, diameter, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// Where a constraint's glyph goes (sketch coordinates): beside the middle of its first curve,
/// or at its point.
fn anchor(sk: &Sketch, k: &ConstraintKind) -> Option<Vec2> {
    use ConstraintKind::*;
    // Half way along the curve.
    let mid = |c: usize| -> Option<Vec2> {
        let poly = sk.polyline(c);
        let total: f64 = poly.windows(2).map(|w| w[0].dist(w[1])).sum();
        let mut acc = 0.0;
        for w in poly.windows(2) {
            let l = w[0].dist(w[1]);
            if acc + l >= total * 0.5 && l > 0.0 {
                return Some(w[0].lerp(w[1], (total * 0.5 - acc) / l));
            }
            acc += l;
        }
        poly.first().copied()
    };
    let pt = |p: usize| sk.point(p);
    match *k {
        OffsetDistance { ref output, .. } => sk.offset_dimension_points(output).map(|(a, b)| (a + b) * 0.5),
        PatternSpacing { ref pattern, second, .. } => sk.pattern_spacing_points(pattern, second).map(|(a, b)| (a + b) * 0.5),
        PatternPoint { q, center, .. } => pt(center.unwrap_or(q)),
        PatternRadius { b, .. } => mid(b),
        Coincident { p, .. } | Fix { p } | Midpoint { p, .. } => pt(p),
        // A pierce is drawn at the point it holds.
        Pierce { p, .. } => pt(p),
        PointOnCurve { p, .. } | PointAlong { p, .. } => pt(p),
        HorizontalPoints { p, q } | VerticalPoints { p, q } | Symmetric { p, q, .. } => Some((pt(p)? + pt(q)?) * 0.5),
        Horizontal { l } | Vertical { l } => mid(l),
        SymmetricLines { a, b, .. } => Some((mid(a)? + mid(b)?) * 0.5),
        Parallel { a, .. } | Perpendicular { a, .. } | Collinear { a, .. } | Concentric { a, .. } | Angle { a, .. } => mid(a),
        Equal { a, .. } | EqualLineArc { a, .. } => mid(a),
        Smooth { a, b } => sk.smooth_ends(a, b).and_then(|(pa, _)| pt(pa)).or_else(|| mid(a)),
        Tangent { a, b } => {
            // At the shared end when there is one.
            let ends = |c: usize| sk.curves.get(c).and_then(|c| c.kind.ends());
            match (ends(a), ends(b)) {
                (Some((a0, a1)), Some((b0, b1))) => [a0, a1].into_iter().find(|x| *x == b0 || *x == b1).and_then(pt).or_else(|| mid(a)),
                _ => mid(a),
            }
        }
        Distance { p, q, .. } | DistanceX { p, q, .. } | DistanceY { p, q, .. } => Some((pt(p)? + pt(q)?) * 0.5),
        PointLineDistance { p, .. } | LinearDiameter { p, .. } => pt(p),
        LineCircleDistance { c, .. } => sk.center(c),
        PointCircleDistance { p, .. } => pt(p),
        CircleCircleDistance { a, b, .. } => Some((sk.center(a)? + sk.center(b)?) * 0.5),
        Length { l, .. } | LineAngle { l, .. } => mid(l),
        Radius { c, .. } | Diameter { c, .. } | ArcLength { c, .. } | ArcSweep { c, .. } => mid(c),
        SlotOverallLength { a, b, .. } => Some((sk.center(a)? + sk.center(b)?) * 0.5),
    }
}

fn glyphs(s: &mut Session, p: &Value) -> Result<Value> {
    let id = sketch_store::target(s, p, "sketch.glyphs")?;
    let st = s.model.state();
    let ss = st.sketch(id).ok_or_else(|| EngineError::Other("that sketch is not evaluated".into()))?;
    let failing = &ss.report.failing;
    // What holds a curvature-continuous round on its lines shows where they run into it.
    let round_starts = ss.sketch.lead_in_starts();
    let at = |k: &ConstraintKind| match *k {
        ConstraintKind::PointOnCurve { p, c } => round_starts.get(&(p, c)).copied().or_else(|| anchor(&ss.sketch, k)),
        _ => anchor(&ss.sketch, k),
    };
    let glyphs: Vec<Glyph> = ss
        .sketch
        .constraints
        .iter()
        .map(|c| Glyph {
            id: c.id.clone(),
            name: c.kind.name().to_string(),
            dimension: c.kind.is_dimension(),
            driven: c.driven,
            value: c.kind.value(),
            param: c.param.clone().or_else(|| c.driven_param.clone()),
            at: at(&c.kind).map(|a| [a.x, a.y]),
            failing: failing.contains(&c.id),
            // Implied by the others (it removes no freedom) but holding: shown dimmed.
            redundant: ss.report.redundant.contains(&c.id),
        })
        .collect();
    let result = GlyphsResult {
        sketch: id,
        glyphs,
        dof: ss.report.shown_dof(),
        planar_dof: ss.report.dof,
        fully_constrained: ss.report.shown_dof() == 0,
        conflicts: failing.clone(),
        param_warnings: Vec::new(),
    };
    reply("sketch.glyphs", result)
}

/// Snap inference for a click at `at`: the nearest sketch point (coincident), the midpoint of a
/// line, a point on a curve, and horizontal/vertical alignment with `from` or with other
/// points. Results are ordered by priority; the first one is what a click would use.
fn snap(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.snap";
    let at = req_vec2(cmd, p, "at")?;
    let from = p.get("from").and_then(vec2);
    let r = num(p, "radius").filter(|r| *r > 0.0).unwrap_or(1.0);
    let id = sketch_store::active(s).ok_or_else(|| bad(cmd, "no sketch is being edited"))?;
    let st = s.model.state();
    let ss = st.sketch(id).ok_or_else(|| EngineError::Other("the sketch is not evaluated".into()))?;
    let sk = &ss.sketch;
    let mut out: Vec<(f64, Snap)> = Vec::new();
    // Points (end points, centres, the origin).
    for q in &sk.points {
        let d = q.pos.dist(at);
        if d <= r {
            out.push((d * 0.5, Snap::Coincident { point: q.id.clone(), at: [q.pos.x, q.pos.y] }));
        }
    }
    for (i, c) in sk.curves.iter().enumerate() {
        if let CurveKind::Line { a, b } = c.kind
            && let (Some(pa), Some(pb)) = (sk.point(a), sk.point(b))
        {
            let m = (pa + pb) * 0.5;
            let d = m.dist(at);
            if d <= r {
                out.push((d * 0.6, Snap::Midpoint { curve: c.id.clone(), at: [m.x, m.y] }));
            }
        }
        if let Some(sh) = sk.shape(i) {
            let q = sh.project(at);
            if sh.dist(at) <= r && q.dist(at) <= r {
                out.push((sh.dist(at) + r * 0.5, Snap::OnCurve { curve: c.id.clone(), at: [q.x, q.y] }));
            }
        }
    }
    // Alignment with the previous click.
    if let Some(f) = from {
        let d = at - f;
        if d.y.abs() <= r && d.x.abs() > r {
            out.push((d.y.abs() + r, Snap::Horizontal { at: [at.x, f.y] }));
        }
        if d.x.abs() <= r && d.y.abs() > r {
            out.push((d.x.abs() + r, Snap::Vertical { at: [f.x, at.y] }));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    let snaps: Vec<Snap> = out.into_iter().take(8).map(|x| x.1).collect();
    reply(cmd, SnapResult { snaps, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "sketch_constraints_tests.rs"]
mod tests;
