//! Inspection: curvature combs and minimum radius on sketch curves (flat and 3D), model edges and faces;
//! centre of mass of bodies.

use cad_geom::chain::even_steps;
use cad_geom::curve_joins::{CurveEnd, joins, open_ends};
use cad_values::{Seg2, Vec2, Vec3};
use serde_json::Value;
use solidcraft_doc::construct::{NotExact, read_sketch_curve};
use solidcraft_doc::{ModelBody, ModelState, SolvedSketch, naming};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::PATH_JOIN;

use super::CommandSpec;
use crate::occurrences::PlacedNames;
use crate::params::{bad, bool_, num, num_any, string_list, vec3};
use crate::schema::sketch_inspect::{
    AnalysisCleared, BodyCenter, CenterOfMassParams, CentersOfMass, Comb, CurvatureCombParams, CurvatureCombReply, CurvatureCombs, CurveJoin,
    IsoFace, IsocurveParams, IsocurveReply, Isocurves, MAX_ISO_FACES, MinimumRadii, MinimumRadiusParams, RadiusItem, SkippedBody,
};
use crate::schema::{TypedContract, output_schema_for};
use std::sync::{Arc, atomic::Ordering};

use crate::kernel::api::record::brep::Curve;
use crate::kernel::curves::{CurveAt, CurveOrder, CurveRefused, curve_at};
use crate::{CombBodyPick, CombCache, CombIssue, CombPick, CombReading, CombView, EngineError, Result, Session};

const COMB_CONTRACT: TypedContract<CurvatureCombParams> = TypedContract::new();
const RADIUS_CONTRACT: TypedContract<MinimumRadiusParams> = TypedContract::new();
const ISOCURVE_CONTRACT: TypedContract<IsocurveParams> = TypedContract::new();
const CENTER_CONTRACT: TypedContract<CenterOfMassParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.curvature_comb", "Curvature Comb Analysis", crate::checked!("inspect.curvature_comb", curvature_comb))
        .at("SKETCH", "INSPECT")
        .icon("curvature_comb")
        .noundo()
        .contract(&COMB_CONTRACT)
        .output(output_schema_for::<CurvatureCombReply>)
        .params(
            "curves?: [sketch curve ids, flat or 3D] (sketch?: id|name, default active) | edges?: [[x,y,z] points on body edges: the edge whose \
             exact curve passes nearest] | faces?: [[x,y,z] points on faces] with count?: isoparametric curves each way (default 4; \
             combs along the face's iso grid); density?: teeth per curve, 2…2000 (default 40; on an edge or an iso curve exactly \
             that many, evenly spaced along its parameter); scale?: comb length per unit curvature (default auto: the longest \
             tooth a fifth of the combs' size); length?: a multiplier on the automatic scale, 0.01…100 (default 1; ignored with \
             `scale`); add?: true keeps the combs shown and adds these, every comb again at one scale (with nothing picked it \
             draws those shown again with this call's options, or turns the analysis on with none); clear?: true turns the \
             analysis off. Every comb of a call shares one scale, so tooth lengths compare across curves; the viewport draws \
             them. The curvature is exact: from each sketch curve (3D ones drawn or linked), edge curve (line, circle, ellipse, B-spline, NURBS, \
             intersection curve) or face surface's own derivatives, never from the display mesh; a face's teeth are the \
             surface's normal curvature along each iso curve, along the surface normal. → combs: [{curve, teeth: [[foot, tip]], \
             envelope: [tip], max_curvature, min_radius}] (those shown, with `add`), scale, joins?: [{curves: [a, b], at, angle_deg, \
             curvature_jump_per_mm}] (where two of the curves and edges meet end to end: 0 degrees is tangent, no jump as well is \
             curvature-continuous; omitted when none meet), missing?: [English messages naming each missing \
             saved pick and why it could not be drawn] (with `add`, omitted when empty)",
        ),
    CommandSpec::new("inspect.minimum_radius", "Minimum Radius Analysis", crate::checked!("inspect.minimum_radius", minimum_radius))
        .at("SKETCH", "INSPECT")
        .icon("min_radius")
        .noundo()
        .contract(&RADIUS_CONTRACT)
        .output(output_schema_for::<MinimumRadii>)
        .params("curves?: [sketch curve ids, flat or 3D] (sketch?) | edges?: [[x,y,z]…] | faces?: [[x,y,z]…] (default: every face of every shown body; hidden bodies are left out, and no pick finds them); the smallest radius of curvature of each and where it is; unmeasured: how many faces could not be read and are left out of min_radius; joins: where two of the curves and edges meet end to end, as inspect.curvature_comb gives them"),
    CommandSpec::new("inspect.isocurve", "Isocurve Analysis", crate::checked!("inspect.isocurve", isocurves))
        .at("SKETCH", "INSPECT")
        .icon("iso_analysis")
        .noundo()
        .contract(&ISOCURVE_CONTRACT)
        .output(output_schema_for::<IsocurveReply>)
        .params(
            "faces: [[x,y,z]…] points on faces (1…100); count?: whole number of curves each way, 1…100 (default 8); \
             add?: true keeps the faces already shown; clear?: true turns the analysis off. → each face's isoparametric \
             curves, u = const and v = const of its surface, evenly spaced across it and cut to its trims, as points \
             (`curves`) and per face (`faces`); the viewport draws them",
        ),
    CommandSpec::new("inspect.center_of_mass", "Center of Mass", crate::checked!("inspect.center_of_mass", center_of_mass))
        .at("SKETCH", "INSPECT")
        .icon("center_of_mass")
        .noundo()
        .contract(&CENTER_CONTRACT)
        .output(output_schema_for::<CentersOfMass>)
        .params("bodies?: [names] (default all): the centre of mass of each body and of all together (weighted by each body's material density), from the exact mass properties `inspect.measure` takes → center, volume, bodies: [{body, center, volume}], skipped: [{body, reason}] (bodies that enclose no volume or could not be measured)"),
];

/// Curvature (signed, 1/mm) and unit normal of a segment at `t`.
fn seg_curvature(s: &Seg2, t: f64) -> (f64, Vec2) {
    let d1 = s.derivative(t);
    let h = 1e-5;
    let (ta, tb) = ((t - h).max(0.0), (t + h).min(1.0));
    let d2 = (s.derivative(tb) - s.derivative(ta)) / (tb - ta).max(1e-12);
    let l = d1.len().max(1e-300);
    let k = d1.cross(d2) / (l * l * l);
    (k, d1.perp() / l)
}

/// Teeth along a 2D curve: (foot, curvature, normal).
fn teeth_2d(segs: &[Seg2], density: usize) -> Vec<(Vec2, f64, Vec2)> {
    let per = density.div_ceil(segs.len().max(1)).max(2);
    let mut out = Vec::new();
    for s in segs {
        for i in 0..=per {
            let t = i as f64 / per as f64;
            let (k, n) = seg_curvature(s, t);
            out.push((s.point_at(t), k, n));
        }
    }
    out
}

/// Teeth from the kernel's exact comb: (foot, curvature, unit normal towards the centre of
/// curvature; zero where straight).
fn teeth_exact(teeth: &[crate::kernel::CombTooth]) -> Vec<(Vec3, f64, Vec3)> {
    teeth
        .iter()
        .map(|t| {
            let k = t.curvature.len();
            (t.at, k, if k > 0.0 { t.curvature * (1.0 / k) } else { Vec3::ZERO })
        })
        .collect()
}

/// The nearest exact edge. Select it before checking visibility so a hidden body cannot
/// cause a point pick to jump to another body's edge.
fn nearest_edge(st: &ModelState, at: Vec3) -> Result<Option<(&ModelBody, usize)>> {
    let mut best: Option<(f64, &ModelBody, usize)> = None;
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh()) {
        if let Some((d, edge)) = crate::kernel::comb_edge_near(&b.body, at)?
            && best.is_none_or(|x| d < x.0)
        {
            best = Some((d, b, edge));
        }
    }
    Ok(best.map(|(_, body, edge)| (body, edge)))
}

fn edge_teeth(body: &ModelBody, edge: usize, density: usize) -> Result<PickRead> {
    let teeth = teeth_exact(&crate::kernel::edge_comb(&body.body, edge, density)?);
    let ends = body.body.edge_exact(edge).map_or_else(Vec::new, |e| curve_ends(&[(e.form.unwrap_or(e.curve), e.interval)]));
    Ok((teeth, Some(PickedEnds { of: Picked::Edge { body: body.name.clone(), edge }, ends })))
}

/// The teeth and ends of sketch curve `curve` of `ss`, flat or 3D; `None` when the sketch has no
/// curve of that id. A 3D curve is read as a body edge is: from the exact curve in space, its teeth
/// on the same side.
fn sketch_curve_teeth(ss: &SolvedSketch, curve: &str, density: usize) -> Result<Option<PickRead>> {
    let picked = |ends| Some(PickedEnds { of: Picked::Curve { sketch: ss.feature, curve: curve.into() }, ends });
    if let Some(ci) = ss.sketch.curve_index(curve) {
        let segs = ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci));
        let teeth = teeth_2d(&segs, density).into_iter().map(|(q, k, n)| (ss.plane.to_world(q), k, ss.plane.dir_to_world(n))).collect();
        let ends = match read_sketch_curve(ss, curve) {
            Ok((pieces, None)) => curve_ends(&pieces),
            _ => Vec::new(),
        };
        return Ok(Some((teeth, picked(ends))));
    }
    if ss.sketch.wire_index(curve).is_none() {
        return Ok(None);
    }
    let (pieces, why) = read_sketch_curve(ss, curve)?;
    // Points joined by straight lines would read as straight, whatever the curve they stand for.
    match why {
        Some(NotExact::Points) => return Err(EngineError::Other(format!("curve `{curve}` is known only as points, so its curvature can't be read"))),
        Some(NotExact::Brush) => return Err(EngineError::Other(format!("`{curve}` is a brush stroke, not a curve"))),
        _ => {}
    }
    let mut teeth = Vec::new();
    // Both ends of each piece: a spline through points can bend differently on the two sides of one.
    let steps = density.div_ceil(pieces.len().max(1)).saturating_sub(1).max(if pieces.len() > 1 { 2 } else { 1 });
    for (piece, [t0, t1]) in &pieces {
        for t in even_steps(*t0, *t1, steps) {
            if let Some(CurveAt::Jet { point, curvature, .. }) =
                jet_within(piece, [*t0, *t1], t).map_err(|e| EngineError::Other(format!("curve `{curve}`: {e}")))?
            {
                teeth.push(crate::kernel::CombTooth { at: point, curvature });
            }
        }
    }
    Ok(Some((teeth_exact(&teeth), picked(curve_ends(&pieces)))))
}

/// `piece` at `t` as its interval has it: at the interval's upper end from below, as a spline cut at
/// one of its knots can bend differently past it.
fn jet_within(piece: &Curve, [t0, t1]: [f64; 2], t: f64) -> std::result::Result<Option<CurveAt>, CurveRefused> {
    curve_at(piece, t, if t >= t0.max(t1) { CurveOrder::JetBelow } else { CurveOrder::Jet })
}

/// The two ends of a curve given as exact `pieces`, end to end, each with its interval. A closed
/// curve has none, and an end with no tangent is left out.
fn curve_ends(pieces: &[(Curve, [f64; 2])]) -> Vec<CurveEnd> {
    let first = pieces.first().map(|(curve, [t0, t1])| (curve, [*t0, *t1], *t0, t0 > t1));
    let last = pieces.last().map(|(curve, [t0, t1])| (curve, [*t0, *t1], *t1, t1 > t0));
    let ends = first
        .into_iter()
        .chain(last)
        .filter_map(|(curve, interval, t, rising)| match jet_within(curve, interval, t) {
            Ok(Some(CurveAt::Jet { point, tangent, curvature })) => Some(CurveEnd::new(point.into(), tangent.into(), curvature.into(), rising)),
            _ => None,
        })
        .collect();
    let along = pieces.iter().flat_map(|(curve, [t0, t1])| {
        even_steps(*t0, *t1, 4).filter_map(move |t| curve_at(curve, t, CurveOrder::Point).ok().flatten().map(|p| p.point().into()))
    });
    open_ends(ends, along, PATH_JOIN)
}

/// Which curve was picked, however it was picked: two points can lie on one edge.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Picked {
    Curve { sketch: u64, curve: String },
    Edge { body: String, edge: usize },
}

/// A picked curve's ends, where it can meet others.
#[derive(Clone, Debug)]
struct PickedEnds {
    of: Picked,
    ends: Vec<CurveEnd>,
}

/// Where two of the picked `curves` (each its name and ends) meet end to end, as near as a sweep
/// takes them for one path. At most [`MAX_COMB_PICKS`] joins, so that many lines from one point
/// stay a short reply. The same curve picked twice does not meet itself.
fn curve_joins(curves: &[(&str, &PickedEnds)]) -> Vec<CurveJoin> {
    let pairs = curves.iter().enumerate().flat_map(|(i, a)| curves.iter().skip(i + 1).map(move |b| (a, b)));
    pairs
        .filter(|((_, a), (_, b))| a.of != b.of)
        .flat_map(|((a, x), (b, y))| {
            joins(&x.ends, &y.ends, PATH_JOIN).into_iter().map(move |join| CurveJoin {
                curves: [a.to_string(), b.to_string()],
                at: join.at,
                angle_deg: join.turn_deg,
                curvature_jump_per_mm: join.curvature_jump,
            })
        })
        .take(MAX_COMB_PICKS)
        .collect()
}

/// Most curves Curvature Comb Analysis shows at once.
const MAX_COMB_PICKS: usize = 1000;

type Tooth = (Vec3, f64, Vec3);
/// A curve's teeth, and its ends unless it is a line across a face.
type PickRead = (Vec<Tooth>, Option<PickedEnds>);
type PickCombs = Vec<(String, PickRead)>;

impl CombBodyPick {
    /// What is picked at `at`; `on` is the point of the picked edge or face itself nearest to it.
    fn new(body: &ModelBody, path: Vec<u64>, name: Option<&String>, at: Vec3, on: Vec3) -> Self {
        let local_at = solidcraft_doc::mat_inverse(&body.source_transform).map(|m| solidcraft_doc::apply_point(&m, on));
        Self { body: body.definition_name().into(), path, name: name.filter(|n| !n.is_empty()).cloned(), at, local_at }
    }

    fn placed_body<'a>(&self, world: &'a ModelState, names: Option<&PlacedNames>) -> Option<&'a ModelBody> {
        let name = match names {
            Some(names) => names.get(&(self.body.clone(), self.path.clone())).or_else(|| {
                // A placement put into another component, or taken out of one, has a path that ends
                // in the old one, or the old one in it. Another copy's path does neither.
                let regrouped = |path: &Vec<u64>| path.ends_with(&self.path) || self.path.ends_with(path);
                let mut moved = names.iter().filter(|((body, path), _)| *body == self.body && regrouped(path));
                moved.next().filter(|_| moved.next().is_none()).map(|(_, name)| name)
            })?,
            None if self.path.is_empty() => &self.body,
            None => return None,
        };
        world.body(name)
    }

    fn point_on_placement(&self, body: &ModelBody) -> Vec3 {
        // The hint must move with the picked body, including on an unnamed imported surface.
        self.local_at.map_or(self.at, |p| solidcraft_doc::apply_point(&body.source_transform, p))
    }

    fn coordinates(&self) -> String {
        format!("{},{},{}", self.at.x, self.at.y, self.at.z)
    }

    fn description(&self) -> String {
        // Where it was picked: a face or edge name means nothing to the reader.
        format!("{} ({})", self.body, self.coordinates())
    }
}

impl CombPick {
    fn issue(&self, error: Option<&EngineError>) -> CombIssue {
        let (missing, pick) = match self {
            Self::Curve { sketch, curve } => ("inspect.comb_curve_missing", format!("{curve} ({sketch})")),
            Self::Edge { target } => ("inspect.comb_edge_missing", target.description()),
            Self::Face { target, .. } => ("inspect.comb_face_missing", target.description()),
        };
        match error {
            Some(error) => CombIssue { message: "inspect.comb_unavailable", pick, reason: error.to_string() },
            None => CombIssue { message: missing, pick, reason: String::new() },
        }
    }
}

impl CombIssue {
    /// The target and reason to show in the status line.
    pub fn message(&self, locale: solidcraft_ui_text::Locale) -> String {
        locale.format(self.message, &[("pick", &self.pick), ("reason", &self.reason)])
    }

    /// The same for a command's reply, which is English and needs no catalogue of the window's.
    fn english(&self) -> String {
        let pick = &self.pick;
        match self.message {
            "inspect.comb_curve_missing" => format!("Sketch curve {pick} can no longer be found."),
            "inspect.comb_edge_missing" => format!("Edge {pick} can no longer be found."),
            "inspect.comb_face_missing" => format!("Face {pick} can no longer be found."),
            _ => format!("The comb for {pick} could not be calculated. {}", self.reason),
        }
    }
}

impl CombReading {
    /// Report a change to the missing picks once, even when several views draw this reading.
    pub fn take_notice(&self) -> Option<&[CombIssue]> {
        (self.notice.load(Ordering::Relaxed) && self.notice.swap(false, Ordering::Relaxed)).then_some(self.issues.as_slice())
    }

    fn keep_notice(&self, previous: &Self) {
        if self.issues == previous.issues {
            self.notice.store(previous.notice.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }
}

/// One comb per sketch curve or edge, or one per iso curve for a face.
fn pick_teeth(world: &ModelState, pick: &CombPick, body: Option<&ModelBody>, density: usize) -> Result<Option<PickCombs>> {
    match pick {
        CombPick::Curve { sketch, curve } => {
            let Some(ss) = world.sketch(*sketch) else { return Ok(None) };
            Ok(sketch_curve_teeth(ss, curve, density)?.map(|read| vec![(curve.clone(), read)]))
        }
        CombPick::Edge { target } => {
            let Some(body) = body.filter(|b| !b.body.is_mesh()) else { return Ok(None) };
            let at = target.point_on_placement(body);
            let edge = if let Some(name) = &target.name {
                named_comb_edge(body, name, at)
            } else {
                crate::kernel::comb_edge_near(&body.body, at)?.filter(|(d, _)| *d <= unnamed_pick_reach(body)).map(|(_, edge)| edge)
            };
            let Some(edge) = edge else { return Ok(None) };
            Ok(Some(vec![(format!("edge@{}", target.coordinates()), edge_teeth(body, edge, density)?)]))
        }
        CombPick::Face { target, count } => {
            let Some(body) = body else { return Ok(None) };
            let at = target.point_on_placement(body);
            let face = if let Some(name) = &target.name {
                named_comb_face(body, name)
            } else {
                body.body.nearest_face(at).filter(|(d, _)| *d <= unnamed_pick_reach(body)).map(|(_, face)| face)
            };
            let Some(face) = face else { return Ok(None) };
            let mut out = Vec::new();
            let point = target.coordinates();
            for (k, line) in body.iso_lines(face, *count, solidcraft_doc::display_quality::current())?.iter().enumerate() {
                let teeth = teeth_exact(&crate::kernel::iso_comb(&body.body, face, line, density)?);
                out.push((format!("face@{point}#{k}"), (teeth, None)));
            }
            Ok(Some(out))
        }
    }
}

fn unnamed_pick_reach(body: &ModelBody) -> f64 {
    solidcraft_doc::appearance::pick_tolerance(body).min(PICK_REACH)
}

/// An edge's name without the number that tells apart the pieces of one that is cut in several.
fn whole_edge_name(name: &str) -> &str {
    name.rsplit_once('~').filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map_or(name, |(whole, _)| whole)
}

/// The edge of `body` named `name`. The pieces of a cut edge are numbered again when one goes or
/// comes, so a numbered name is only good for the piece `at` still lies on.
fn named_comb_edge(body: &ModelBody, name: &str, at: Vec3) -> Option<usize> {
    /// The saved point is on the edge's exact curve, so only rounding takes it off.
    const ON_EDGE: f64 = 1e-6;
    let whole = whole_edge_name(name);
    let names = naming::edge_names(body);
    if !names.iter().any(|n| whole_edge_name(n) == whole) {
        // Saved by a name its faces had before.
        return naming::locate_edge(body, name, at).ok().filter(|hit| hit.verified).map(|hit| hit.edge);
    }
    let through = crate::kernel::comb_edge_near(&body.body, at).ok().flatten().filter(|(d, _)| *d <= ON_EDGE).map(|(_, edge)| edge);
    through
        .filter(|&edge| names.get(edge).is_some_and(|n| whole_edge_name(n) == whole))
        .or_else(|| names.iter().position(|n| n == name).filter(|_| name == whole))
}

fn named_comb_face(body: &ModelBody, name: &str) -> Option<usize> {
    let names = naming::face_names(body);
    if let Some(face) = names.iter().position(|current| current == name) {
        return Some(face);
    }
    // A face may now carry this name in its history. If several faces do, a comb cannot
    // tell which one the saved pick meant once the point has moved off it.
    let mut matches = (0..names.len()).filter(|&face| naming::face_has_name(body, face, name));
    matches.next().filter(|_| matches.next().is_none())
}

/// `inspect.curvature_comb`: the combs of the picked curves, edges and faces (with `add`, those
/// already shown too), all at one scale, kept so the viewport draws them. View state only.
fn curvature_comb(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.curvature_comb";
    if bool_(p, "clear").unwrap_or(false) {
        s.comb = None;
        s.revision += 1;
        return reply(
            cmd,
            CurvatureCombReply::Cleared(AnalysisCleared { analysis: "curvature_comb".into(), cleared: true, param_warnings: Vec::new() }),
        );
    }
    let add = bool_(p, "add").unwrap_or(false);
    let shown = s.comb.as_deref().filter(|_| add);
    let density = num_any(p, "density")
        .filter(|d| d.is_finite())
        .map(|d| d.clamp(crate::kernel::MIN_COMB_TEETH as f64, crate::kernel::MAX_COMB_TEETH as f64) as usize)
        .unwrap_or(shown.map_or(40, |v| v.density));
    let length = match p.get("length") {
        None | Some(Value::Null) => shown.map_or(1.0, |v| v.length),
        Some(v) => v.as_f64().filter(|x| (0.01..=100.0).contains(x)).ok_or_else(|| bad(cmd, "`length` must be a multiplier 0.01…100"))?,
    };
    let fixed_scale = match p.get("scale") {
        None | Some(Value::Null) => shown.and_then(|v| v.fixed_scale),
        Some(_) => num_any(p, "scale").filter(|x| x.is_finite() && *x > 0.0),
    };
    let mut picks: Vec<CombPick> = Vec::new();
    let curves = string_list(cmd, p, "curves")?;
    if !curves.is_empty() {
        let id = super::sketch_store::target(s, p, cmd)?;
        picks.extend(curves.iter().take(MAX_COMB_PICKS).map(|c| CombPick::Curve { sketch: id, curve: c.clone() }));
    }
    let edges = p.get("edges").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let faces = match p.get("faces") {
        None => &[][..],
        Some(faces) => faces.as_array().filter(|a| !a.is_empty()).map(Vec::as_slice).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z]"))?,
    };
    let existing = shown.map_or(0, |v| v.picks.len());
    let added = picks.len() + edges.len().min(MAX_COMB_PICKS) + faces.len().min(100);
    if added == 0 && !add {
        return Err(bad(cmd, "give `curves`, `edges` or `faces`"));
    }
    if existing + added > MAX_COMB_PICKS {
        return Err(bad(cmd, format!("at most {MAX_COMB_PICKS} curves can be combed at once")));
    }
    if added == 0
        && let Some(view) = shown
        && (view.density, view.length, view.fixed_scale) == (density, length, fixed_scale)
        && let Some(reading) = s.comb()
    {
        return comb_reply(&reading);
    }

    let world = (existing + added > 0).then(|| s.world_state());
    if let Some(world) = world.as_ref().filter(|_| added > 0) {
        let world = world.as_ref().map_err(|e| bad(cmd, e.to_string()))?;
        let paths: std::collections::HashMap<_, _> = if s.doc.occurrences.is_empty() || (edges.is_empty() && faces.is_empty()) {
            Default::default()
        } else {
            s.placed_body_names().into_iter().map(|((_, path), name)| (name, path)).collect()
        };
        let path_of = |body: &ModelBody| {
            if s.doc.occurrences.is_empty() {
                Ok(Vec::new())
            } else {
                paths.get(&body.name).cloned().ok_or_else(|| bad(cmd, format!("no placement for body `{}`", body.name)))
            }
        };
        for e in edges.iter().take(MAX_COMB_PICKS) {
            let at = vec3(e).ok_or_else(|| bad(cmd, "`edges` must be points [x,y,z]"))?;
            let (body, edge) = nearest_edge(world, at)?.ok_or_else(|| bad(cmd, "no edge there"))?;
            let names = naming::edge_names(body);
            let on = crate::kernel::edge_closest_point(&body.body, edge, at)?.unwrap_or(at);
            picks.push(CombPick::Edge { target: CombBodyPick::new(body, path_of(body)?, names.get(edge), at, on) });
        }
        if !faces.is_empty() {
            let count = match p.get("count") {
                None | Some(Value::Null) => 4,
                Some(_) => num(p, "count")
                    .filter(|c| c.is_finite())
                    .map(|c| c.clamp(1.0, 50.0) as usize)
                    .ok_or_else(|| bad(cmd, "`count` must be a number"))?,
            };
            for v in faces.iter().take(100) {
                let at = vec3(v).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z]"))?;
                let (body, face) = iso_face_at(s, world, at).ok_or_else(|| bad(cmd, "no face there"))?;
                if body.body.is_mesh() {
                    return Err(bad(cmd, "no face there"));
                }
                picks.push(CombPick::Face { target: CombBodyPick::new(body, path_of(body)?, naming::face_names(body).get(face), at, at), count });
            }
        }
    }

    let mut kept = shown.map(|v| v.picks.clone()).unwrap_or_default();
    kept.extend(picks);
    let mut view = CombView { picks: kept, density, length, fixed_scale, sampled: Default::default() };
    let sampled = sample_combs(s, &view, &world, existing)?;
    if let Some(previous) = shown
        && let Ok(cached) = previous.sampled.lock()
        && let Some(cached) = cached.as_ref()
    {
        sampled.reading.keep_notice(&cached.reading);
    }
    let result = comb_reply(&sampled.reading)?;
    view.sampled = std::sync::Mutex::new(Some(sampled));
    s.analyses_off(Some(cmd));
    s.comb = Some(Arc::new(view));
    Ok(result)
}

fn sample_combs(s: &Session, view: &CombView, world: &Option<Result<Arc<ModelState>>>, existing: usize) -> Result<CombCache> {
    let names = (!s.doc.occurrences.is_empty() && view.picks.iter().any(|p| p.body_target().is_some())).then(|| s.placed_body_names());
    let mut face_visibility = Vec::new();
    let mut combs: PickCombs = Vec::new();
    let mut issues = Vec::new();
    for (i, pick) in view.picks.iter().enumerate() {
        let result = match world {
            Some(Ok(world)) => {
                let body = pick.body_target().and_then(|target| target.placed_body(world, names.as_ref()));
                if let CombPick::Face { .. } = pick
                    && let Some(body) = body
                {
                    let visible = s.body_visible(&body.name);
                    if !face_visibility.iter().any(|(name, _)| *name == body.name) {
                        face_visibility.push((body.name.clone(), visible));
                    }
                    if !visible {
                        continue;
                    }
                }
                pick_teeth(world, pick, body, view.density)
            }
            Some(Err(e)) => Err(EngineError::Other(e.to_string())),
            None => Ok(None),
        };
        match result {
            Ok(Some(teeth)) => combs.extend(teeth),
            Err(e) if i >= existing => return Err(e),
            result => {
                let issue = pick.issue(result.as_ref().err());
                if i >= existing {
                    return Err(bad("inspect.curvature_comb", issue.english()));
                }
                issues.push(issue);
            }
        }
    }
    let joins = curve_joins(&combs.iter().filter_map(|(id, (_, ends))| Some((id.as_str(), ends.as_ref()?))).collect::<Vec<_>>());
    // One scale for all combs: the longest tooth is a fifth of the largest curve's size.
    let kmax = combs.iter().flat_map(|(_, (teeth, _))| teeth.iter().map(|t| t.1.abs())).fold(0.0_f64, f64::max);
    let bounds: Aabb3 = combs.iter().flat_map(|(_, (teeth, _))| teeth.iter().map(|t| t.0)).collect();
    let diag = bounds.diagonal();
    let auto = if kmax > 1e-12 && !bounds.is_empty() && diag.is_finite() { 0.2 * diag / kmax } else { 1.0 };
    let scale = view.fixed_scale.unwrap_or(auto * view.length);
    let (curves, teeth) = combs
        .into_iter()
        .map(|(id, (teeth, _))| {
            let kmax = teeth.iter().map(|t| t.1.abs()).fold(0.0_f64, f64::max);
            let lines = teeth.into_iter().map(|(q, k, n)| [q, q - n * (k * scale)]).collect();
            ((id, kmax), lines)
        })
        .unzip();
    Ok(CombCache {
        world: world.as_ref().and_then(|w| w.as_ref().ok()).map(Arc::downgrade),
        face_visibility,
        reading: Arc::new(CombReading { scale, teeth, curves, joins, notice: (!issues.is_empty()).into(), issues }),
    })
}

fn comb_reply(reading: &CombReading) -> Result<Value> {
    let combs = reading
        .curves
        .iter()
        .zip(&reading.teeth)
        .map(|((id, kmax), lines)| {
            let teeth: Vec<[[f64; 3]; 2]> = lines.iter().map(|[a, b]| [(*a).into(), (*b).into()]).collect();
            Comb {
                curve: id.clone(),
                envelope: teeth.iter().map(|l| l[1]).collect(),
                teeth,
                max_curvature: *kmax,
                min_radius: (*kmax > 1e-12).then(|| 1.0 / *kmax),
            }
        })
        .collect();
    let missing = reading.issues.iter().map(CombIssue::english).collect();
    let joins = reading.joins.clone();
    let shown = CurvatureCombs { combs, scale: reading.scale, joins, missing, param_warnings: Vec::new() };
    reply("inspect.curvature_comb", CurvatureCombReply::Combs(shown))
}

impl Session {
    /// The same combs the command reports, sampled once for the current placed model.
    pub fn comb(&self) -> Option<Arc<CombReading>> {
        let view = self.comb.as_ref()?;
        let world = (!view.picks.is_empty()).then(|| self.world_state());
        let state = world.as_ref().and_then(|w| w.as_ref().ok());
        let mut cached = view.sampled.lock().ok()?;
        if let Some(cached) = cached.as_ref() {
            let same = match (state, &cached.world) {
                (Some(state), Some(source)) => std::ptr::eq(Arc::as_ptr(state), source.as_ptr()),
                (None, None) => true,
                _ => false,
            };
            if same && cached.face_visibility.iter().all(|(name, visible)| self.body_visible(name) == *visible) {
                return Some(cached.reading.clone());
            }
        }
        let sampled = sample_combs(self, view, &world, view.picks.len()).ok()?;
        if let Some(previous) = cached.as_ref() {
            sampled.reading.keep_notice(&previous.reading);
        }
        // Holding a weak reference lets a superseded model release its geometry.
        let reading = sampled.reading.clone();
        *cached = Some(sampled);
        Some(reading)
    }
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// Smallest radius along teeth: (radius, where), or None when straight.
fn min_of(teeth: &[(Vec3, f64, Vec3)]) -> Option<(f64, Vec3)> {
    teeth.iter().filter(|t| t.1.abs() > 1e-9).max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|t| (1.0 / t.1.abs(), t.0))
}

/// The facet nearest `at` of a mesh body `shown` takes, within 1 mm: (distance, body index, facet). A mesh
/// body has no exact faces, so its facets answer ([`super::mesh::nearest_facet`]); a B-rep body is
/// never taken here, its faces are found exactly.
fn mesh_facet_at(st: &solidcraft_doc::ModelState, at: Vec3, shown: impl Fn(&solidcraft_doc::ModelBody) -> bool) -> Option<(f64, usize, u32)> {
    let mut best: Option<(f64, usize, u32)> = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| shown(b)) {
        let Some((f, d)) = super::mesh::nearest_facet(b, at) else { continue };
        if best.is_none_or(|x| d < x.0) {
            best = Some((d, bi, f));
        }
    }
    best.filter(|b| b.0 < PICK_REACH)
}

#[cfg(test)]
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    // Project onto the plane, then clamp to the edges if outside.
    let n = (b - a).cross(c - a);
    let nn = n.dot(n);
    if nn < 1e-300 {
        return a;
    }
    let q = p - n * ((p - a).dot(n) / nn);
    let inside = |u: Vec3, v: Vec3| (v - u).cross(q - u).dot(n) >= 0.0;
    if inside(a, b) && inside(b, c) && inside(c, a) {
        return q;
    }
    let seg = |u: Vec3, v: Vec3| {
        let d = v - u;
        let t = if d.dot(d) > 1e-300 { ((p - u).dot(d) / d.dot(d)).clamp(0.0, 1.0) } else { 0.0 };
        u + d * t
    };
    [seg(a, b), seg(b, c), seg(c, a)].into_iter().min_by(|x, y| x.dist(p).total_cmp(&y.dist(p))).unwrap_or(a)
}

#[cfg(test)]
thread_local! {
    /// Triangles `face_min_radius` has read on this thread, so the tests can count its scans.
    static TRIANGLES_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Test adapter retains the scan-count checks while the maths lives in solidcore.
#[cfg(test)]
fn face_min_radius(m: &solidcraft_geom::Mesh, first: u32, count: u32) -> Vec<Option<(f64, Vec3)>> {
    let triangles = m.triangles.iter().zip(&m.tri_face).inspect(|_| TRIANGLES_READ.with(|n| n.set(n.get() + 1)));
    cad_geom::mesh_radius::face_min_radius(&m.positions, &m.normals, triangles, first, count)
}

/// Normal-turn estimates for imported mesh bodies only. A B-rep must use its exact surfaces.
fn mesh_body_minimum_radii(b: &solidcraft_doc::ModelBody, face: Option<u32>) -> Result<Vec<Option<(f64, cad_values::Vec3)>>> {
    if !b.body.is_mesh() {
        return Err(bad("inspect.minimum_radius", "select a mesh body"));
    }
    Ok(cad_geom::mesh_radius::mesh_minimum_radii(&b.mesh(), face, 100_000))
}

fn minimum_radius(s: &mut Session, p: &Value) -> Result<Value> {
    minimum_radius_with(s, p, |body, at, reach| Ok(body.faces_within(at, reach)?), |body, face| Ok(crate::kernel::face_min_radius(body, face)?))
}

fn minimum_radius_with(
    s: &mut Session,
    p: &Value,
    query: impl Fn(&crate::kernel::Body, Vec3, f64) -> Result<Vec<(usize, f64)>>,
    read: impl Fn(&crate::kernel::Body, usize) -> Result<Option<(f64, Vec3)>>,
) -> Result<Value> {
    let cmd = "inspect.minimum_radius";
    let mut notes = std::collections::BTreeMap::new();
    // Curves, edges and faces are read, and every face listed, as they are shown: a placed
    // component's where its occurrence puts it, each body placement once. A hidden body's edges
    // and faces are neither picked nor listed, as the other analyses leave hidden bodies out.
    let world = s.world_state()?;
    let mut items: Vec<(String, Option<(f64, Vec3)>)> = Vec::new();
    // The ends of the curves and edges, the first items.
    let mut ends: Vec<Option<PickedEnds>> = Vec::new();
    let curves = string_list(cmd, p, "curves")?;
    if !curves.is_empty() {
        let id = super::sketch_store::target(s, p, cmd)?;
        let ss = world.sketch(id).ok_or_else(|| EngineError::Other("that sketch is not evaluated".into()))?;
        for c in curves.iter().take(1000) {
            let (teeth, at) = sketch_curve_teeth(ss, c, 400)?.ok_or_else(|| bad(cmd, format!("unknown curve `{c}`")))?;
            items.push((c.clone(), min_of(&teeth)));
            ends.push(at);
        }
    }
    if let Some(edges) = p.get("edges").and_then(Value::as_array) {
        for e in edges.iter().take(1000) {
            let at = vec3(e).ok_or_else(|| bad(cmd, "`edges` must be points [x,y,z]"))?;
            let (body, edge) = nearest_edge(&world, at)?.filter(|(b, _)| s.body_visible(&b.name)).ok_or_else(|| bad(cmd, "no edge there"))?;
            let (teeth, edge_ends) = edge_teeth(body, edge, 400)?;
            items.push((format!("edge@{},{},{}", at.x, at.y, at.z), min_of(&teeth)));
            ends.push(edge_ends);
        }
    }
    let faces: Vec<Vec3> = match p.get("faces").and_then(Value::as_array) {
        Some(a) => a.iter().take(1000).map(|v| vec3(v).ok_or_else(|| bad(cmd, "`faces` must be points [x,y,z]"))).collect::<Result<_>>()?,
        None => Vec::new(),
    };
    for at in &faces {
        let item = format!("face@{},{},{}", at.x, at.y, at.z);
        // A B-rep face's from its exact surface (#32050); a mesh body has only its mesh. A pick
        // reaches as far as the mesh's did: 1 mm, or the body's pick tolerance where larger.
        let mut nearest = None;
        let mut query_error = None;
        for body in world.bodies.iter().filter(|b| s.body_visible(&b.name) && !b.body.is_mesh()) {
            let reach = solidcraft_doc::appearance::pick_tolerance(body).max(PICK_REACH);
            let candidates = match query(&body.body, *at, reach) {
                Ok(candidates) => candidates,
                Err(error) => {
                    query_error.get_or_insert(error);
                    continue;
                }
            };
            for (f, distance) in candidates {
                if nearest.is_none_or(|(d, _, _)| distance < d) {
                    nearest = Some((distance, body, f));
                }
            }
        }
        // Imported mesh facets compete on distance; B-rep distances and radii stay exact.
        let mesh = mesh_facet_at(&world, *at, |b| s.body_visible(&b.name) && b.body.is_mesh());
        if let Some((_, bi, f)) = mesh.filter(|(d, _, _)| nearest.is_none_or(|(bd, _, _)| *d < bd)) {
            let body = world.bodies.get(bi).ok_or_else(|| bad(cmd, "body"))?;
            items.push((item, mesh_body_minimum_radii(body, Some(f))?.into_iter().next().flatten()));
        } else if let Some((_, body, f)) = nearest {
            let (radius, note) = radius_reading(&body.name, f, read(&body.body, f));
            if let Some(note) = note {
                notes.insert(items.len(), note);
            }
            items.push((item, radius));
        } else {
            return Err(query_error.unwrap_or_else(|| bad(cmd, "no face there")));
        }
    }
    if items.is_empty() {
        // Every face of every body: a B-rep body's from each face's exact surface, a mesh body's
        // in one pass over its mesh.
        for b in world.bodies.iter().filter(|b| s.body_visible(&b.name)) {
            if b.body.is_mesh() {
                for (f, found) in mesh_body_minimum_radii(b, None)?.into_iter().enumerate() {
                    items.push((format!("{}:face{f}", b.name), found));
                }
            } else {
                let readings = (0..b.body.face_count().min(100_000)).map(|f| crate::kernel::face_min_radius(&b.body, f));
                for (f, (found, note)) in listed_radii(&b.name, readings).into_iter().enumerate() {
                    if let Some(note) = note {
                        notes.insert(items.len(), note);
                    }
                    items.push((format!("{}:face{f}", b.name), found));
                }
            }
        }
    }
    let overall = items.iter().filter_map(|i| i.1).min_by(|a, b| a.0.total_cmp(&b.0));
    let unmeasured = notes.len();
    let joins = curve_joins(&items.iter().zip(&ends).filter_map(|((id, _), ends)| Some((id.as_str(), ends.as_ref()?))).collect::<Vec<_>>());
    let items = items
        .into_iter()
        .enumerate()
        .map(|(i, (item, x))| RadiusItem { note: notes.remove(&i), item, min_radius: x.map(|x| x.0), at: x.map(|x| x.1.into()) })
        .collect();
    let (min_radius, at) = (overall.map(|o| o.0), overall.map(|o| o.1.into()));
    reply(cmd, MinimumRadii { items, min_radius, at, joins, unmeasured, param_warnings: Vec::new() })
}

/// Each face's exact smallest radius for the listing, in face order. A face whose exact reading
/// the kernel refuses (a surface it cannot read, trims it cannot rebuild) gets no radius, and the
/// other faces are still listed: one face never fails the reply, and no radius is guessed.
fn listed_radii<E: std::fmt::Display>(
    body: &str,
    readings: impl IntoIterator<Item = std::result::Result<Option<(f64, Vec3)>, E>>,
) -> Vec<(Option<(f64, Vec3)>, Option<String>)> {
    readings.into_iter().enumerate().map(|(face, reading)| radius_reading(body, face, reading)).collect()
}

/// Keep a refused exact reading distinct from a flat face, for both picks and the listing.
fn radius_reading<E: std::fmt::Display>(
    body: &str,
    face: usize,
    reading: std::result::Result<Option<(f64, Vec3)>, E>,
) -> (Option<(f64, Vec3)>, Option<String>) {
    match reading {
        Ok(radius) => (radius, None),
        Err(error) => (None, Some(format!("{body}:face{face}: {error}"))),
    }
}

/// How far from a face a pick of it may be at least (mm), as far as the mesh pick reached.
const PICK_REACH: f64 = 1.0;

/// Isocurves each way when the call does not say (`count`), and most faces one call may pick.
const DEFAULT_ISO_COUNT: usize = 8;

/// The visible model body whose face is nearest `at` (within its pick tolerance), and that face.
fn iso_face_at<'a>(s: &Session, st: &'a solidcraft_doc::ModelState, at: Vec3) -> Option<(&'a solidcraft_doc::ModelBody, usize)> {
    face_within(s, st, at, 0.0)
}

/// [`iso_face_at`] with the reach at least `floor` (mm) on any body, however small.
fn face_within<'a>(s: &Session, st: &'a solidcraft_doc::ModelState, at: Vec3, floor: f64) -> Option<(&'a solidcraft_doc::ModelBody, usize)> {
    st.bodies
        .iter()
        .filter(|b| s.body_visible(&b.name))
        .filter_map(|b| {
            // A B-rep body's face is found by exact distance: a curved face's display mesh lies
            // inside its surface, so another body's mesh can lie nearer a point on the face.
            let (d, f) = if b.body.is_mesh() { solidcraft_doc::appearance::nearest_face(b, at)? } else { b.body.nearest_face(at)? };
            (d <= solidcraft_doc::appearance::pick_tolerance(b).max(floor)).then_some((d, b, f))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b, f)| (b, f))
}

/// `inspect.isocurve`: the picked faces' isoparametric curves (`count` each way, exact and cut to
/// each face's trims, [`solidcraft_doc::ModelBody::iso_lines`]), kept so the viewport draws them.
/// View state only, like the other analyses: the design and its undo history are untouched.
fn isocurves(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.isocurve";
    if bool_(p, "clear").unwrap_or(false) {
        s.isocurves.clear();
        s.revision += 1;
        return reply(cmd, IsocurveReply::Cleared(AnalysisCleared { analysis: "isocurve".into(), cleared: true, param_warnings: Vec::new() }));
    }
    let max = crate::kernel::MAX_ISO_COUNT;
    let count = match p.get("count") {
        None | Some(Value::Null) => DEFAULT_ISO_COUNT,
        Some(v) => v
            .as_f64()
            .filter(|c| c.fract() == 0.0 && (1.0..=max as f64).contains(c))
            .map(|c| c as usize)
            .ok_or_else(|| bad(cmd, format!("`count` must be a whole number of curves each way, 1…{max}")))?,
    };
    let faces = p.get("faces").and_then(Value::as_array).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z] on faces"))?;
    if faces.is_empty() || faces.len() > MAX_ISO_FACES {
        return Err(bad(cmd, format!("`faces` must list 1…{MAX_ISO_FACES} points [x,y,z] on faces")));
    }
    let st = s.world_state()?;
    let (mut picks, mut curves, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    for v in faces {
        let at = vec3(v).ok_or_else(|| bad(cmd, "`faces` must list points [x,y,z] on faces"))?;
        let (body, face) = iso_face_at(s, &st, at).ok_or_else(|| bad(cmd, "no face there"))?;
        let lines = body.iso_lines(face, count, solidcraft_doc::display_quality::current())?;
        let along_u = lines.iter().filter(|l| l.along_u).count();
        shown.push(IsoFace { body: body.name.clone(), face, count, u_curves: along_u, v_curves: lines.len() - along_u });
        curves.extend(lines.iter().map(|l| l.points.iter().map(|q| [q.x, q.y, q.z]).collect::<Vec<_>>()));
        picks.push((face, crate::IsoPick { body: body.name.clone(), at, count }));
    }
    if bool_(p, "add").unwrap_or(false) {
        // A face picked again shows its new count, once.
        let again = |k: &crate::IsoPick| {
            picks
                .iter()
                .any(|(f, n)| n.body == k.body && st.body(&k.body).and_then(|b| solidcraft_doc::appearance::face_index_at(b, k.at)) == Some(*f))
        };
        s.isocurves.retain(|k| !again(k));
    } else {
        s.isocurves.clear();
    }
    s.isocurves.extend(picks.into_iter().map(|(_, k)| k));
    s.analyses_off(Some("inspect.isocurve"));
    reply(cmd, IsocurveReply::Curves(Isocurves { curves, faces: shown, param_warnings: Vec::new() }))
}

impl Session {
    /// The curves Isocurve Analysis shows, for the viewport to draw: those of each face in
    /// [`Session::isocurves`] of a visible body drawn at all ([`Session::display_opacity`]), found
    /// again from its picked point (worked out once per face and count,
    /// [`solidcraft_doc::ModelBody::iso_lines`]), at display quality `quality` (the one the
    /// viewport's window draws at). A pick whose body or face is gone shows nothing.
    pub fn isocurve_lines(&self, quality: solidcraft_doc::display_quality::DisplayQuality) -> Vec<std::sync::Arc<[crate::kernel::IsoLine]>> {
        self.isocurve_lines_by_body(quality).into_iter().map(|(_, lines)| lines).collect()
    }

    /// Keep each face's placed body beside its curves so a section clips them together.
    /// A vanished or hidden face can leave a gap in the input picks.
    pub fn isocurve_lines_by_body(
        &self,
        quality: solidcraft_doc::display_quality::DisplayQuality,
    ) -> Vec<(&str, std::sync::Arc<[crate::kernel::IsoLine]>)> {
        if self.isocurves.is_empty() {
            return Vec::new();
        }
        let Ok(st) = self.world_state() else { return Vec::new() };
        self.isocurves
            .iter()
            .filter_map(|k| {
                let b = st.body(&k.body).filter(|b| self.body_visible(&b.name) && self.display_opacity(&b.name) > 0.0)?;
                let face = solidcraft_doc::appearance::face_index_at(b, k.at)?;
                Some((k.body.as_str(), b.iso_lines(face, k.count, quality).ok()?))
            })
            .collect()
    }
}

fn center_of_mass(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.center_of_mass";
    let names = string_list(cmd, p, "bodies")?;
    let definitions = s.model.state();
    // The world state, as Measure reads: placed occurrences where they are, each placement once.
    let st = s.world_state()?;
    // A name that is no body is refused, as inspect.interference refuses it: left out, the answer
    // was the centre of the other bodies alone.
    if let Some(n) = names.iter().find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, super::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    let mut out = Vec::new();
    let mut vol = 0.0;
    let mut weighed = Vec::new();
    let mut skipped = Vec::new();
    // Each body's exact mass properties, as `inspect.measure` takes them: a body that encloses no
    // volume (a surface body, an open mesh) or that cannot be measured has no centre of mass.
    for b in st.bodies.iter().filter(|b| names.is_empty() || names.contains(&b.name)) {
        if !b.is_closed() {
            skipped.push(SkippedBody { body: b.name.clone(), reason: "it encloses no volume".into() });
            continue;
        }
        if !s.doc.adds_mass(b.definition_name()) {
            skipped.push(SkippedBody { body: b.name.clone(), reason: "it is left out of the mass (body.mass)".into() });
            continue;
        }
        // Volume and centre alone: the topology counts a full measure adds are not wanted here,
        // and on curved faces counting them can take as long as the integration (#24991). A
        // full measure already worked out is read back.
        // A perforated sheet's holes are not in its B-rep: as Measure, take them off what it measures.
        let perforated = definitions.surface_sheets.iter().any(|sheet| sheet.body == b.definition_name() && !sheet.perforations.is_empty());
        let measured = if perforated {
            super::inspect::measure_body(b, Some(&definitions)).map(|m| (m.volume, m.centroid))
        } else if b.has_cached_measure() {
            b.measure().map(|m| (m.volume, m.centroid)).map_err(EngineError::from)
        } else {
            solidcraft_kernel::measure_mass(&b.body).map(|m| (m.volume, m.centroid)).map_err(EngineError::from)
        };
        let (volume, centroid) = match measured {
            Ok((v, c)) if v.is_finite() && c.is_finite() => (v, c),
            Ok(_) => {
                skipped.push(SkippedBody { body: b.name.clone(), reason: "its measure is not finite".into() });
                continue;
            }
            Err(e) => {
                skipped.push(SkippedBody { body: b.name.clone(), reason: e.to_string() });
                continue;
            }
        };
        // A body given a mass (`body.mass`) weighs that: the density its mass and volume give
        // (kg to mg over mm³ is g/cm³).
        let density = match s.doc.body_mass(b.definition_name()) {
            Some(kg) if volume > 0.0 => kg * 1e6 / volume,
            _ => s.doc.density(b.definition_name()),
        };
        weighed.push((volume, density, centroid));
        vol += volume;
        out.push(BodyCenter { body: b.name.clone(), center: centroid.into(), volume });
    }
    if out.is_empty() {
        return Err(bad(
            cmd,
            match skipped.first() {
                Some(why) => format!("no body to measure: `{}`: {}", why.body, why.reason),
                None => "there are no bodies".to_string(),
            },
        ));
    }
    // Weights are volume times density over the largest density, so that a density far below 1e-300
    // (a material accepts any above 0) does not underflow the weights to zero and put the centre
    // at the origin.
    let top = weighed.iter().map(|w| w.1).fold(0.0f64, f64::max);
    let (mut mass, mut moment) = (0.0, Vec3::ZERO);
    for (volume, density, centroid) in &weighed {
        let weight = if top > 0.0 { volume * (density / top) } else { *volume };
        mass += weight;
        moment += *centroid * weight;
    }
    let c = if mass.abs() > 1e-300 { moment / mass } else { Vec3::ZERO };
    reply(cmd, CentersOfMass { center: c.into(), volume: vol, bodies: out, skipped, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "sketch_inspect_min_radius_tests.rs"]
mod min_radius_tests;

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};
    use solidcraft_geom::prelude::*;

    use std::sync::Arc;

    use crate::{CombPick, CombReading, Session};

    /// A comb density of 1e9 or more is brought inside the range, as 5000 is, not replaced by the
    /// default of 40; a fixed scale of any size is used.
    #[test]
    fn a_huge_comb_density_is_brought_inside_the_range_and_a_huge_scale_is_used() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 5})).unwrap()["curves"][0].clone();
        let teeth = |s: &mut Session, density: Value| {
            s.execute("inspect.curvature_comb", &json!({"curves": [c], "density": density})).unwrap()["combs"][0]["teeth"].as_array().map(Vec::len)
        };
        let (most, fewest) = (teeth(&mut s, json!(5000)), teeth(&mut s, json!(-5)));
        assert_ne!(most, fewest);
        for huge in [json!(1e9), json!(1e12), json!(1e300)] {
            assert_eq!(teeth(&mut s, huge.clone()), most, "density {huge}");
        }
        assert_eq!(teeth(&mut s, json!(-1e12)), fewest, "density -1e12");
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [c], "scale": 1e12})).unwrap();
        assert_eq!(r["scale"], 1e12, "{r}");
    }

    #[test]
    fn curvature_combs() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 5})).unwrap()["curves"][0].clone();
        let l = s.execute("sketch.line", &json!({"points": [[0, 20], [10, 20]]})).unwrap()["curves"][0].clone();
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [c, l], "density": 20})).unwrap();
        let circle = &r["combs"][0];
        assert!((circle["min_radius"].as_f64().unwrap() - 5.0).abs() < 1e-3, "{circle}");
        assert!(r["combs"][1]["min_radius"].is_null(), "a line is straight");
        // Circle teeth stand out on the convex side, away from the centre.
        let t = &circle["teeth"][3];
        let (a, b) = ((t[0][0].as_f64().unwrap(), t[0][1].as_f64().unwrap()), (t[1][0].as_f64().unwrap(), t[1][1].as_f64().unwrap()));
        assert!(b.0 * b.0 + b.1 * b.1 > a.0 * a.0 + a.1 * a.1);
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [50, 0, 0], "radius": 8, "height": 10})).unwrap();
        let r = s.execute("inspect.curvature_comb", &json!({"edges": [[58, 0, 10]]})).unwrap();
        assert!((r["combs"][0]["min_radius"].as_f64().unwrap() - 8.0).abs() < 1e-9, "{r}");
        assert!(s.execute("inspect.curvature_comb", &json!({})).is_err());
        // Combs along the side face's isocurves: rings of radius 8 and straight lines along it.
        let r = s.execute("inspect.curvature_comb", &json!({"faces": [[58, 0, 5]], "count": 3})).unwrap();
        let combs = r["combs"].as_array().unwrap();
        assert!(combs.len() >= 6, "{}", combs.len());
        let rings = combs.iter().filter(|c| c["min_radius"].as_f64().is_some_and(|m| (m - 8.0).abs() < 0.5)).count();
        let straight = combs.iter().filter(|c| c["min_radius"].is_null() || c["min_radius"].as_f64().is_some_and(|m| m > 1e3)).count();
        assert!(rings >= 3 && straight >= 3, "{rings} rings, {straight} straight: {r}");
        assert!(s.execute("inspect.curvature_comb", &json!({"faces": []})).is_err());
        assert!(s.execute("inspect.curvature_comb", &json!({"faces": [[58, 0, 5]], "count": "x"})).is_err());
    }

    /// The combs shown are kept in the session: `add` adds to them and draws them all again at
    /// one scale (an R5 circle's teeth twice an R10 circle's), with nothing picked it takes new
    /// options, a sketch curve keeps its own sketch, and `clear` turns the analysis off.
    #[test]
    fn added_combs_share_one_scale_and_clear_turns_them_off() {
        use cad_values::Vec3;
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 5, "height": 10})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [40, 0, 0], "radius": 10, "height": 10})).unwrap();
        let one = s.execute("inspect.curvature_comb", &json!({"edges": [[0, 5, 10]], "density": 8})).unwrap();
        let both = s.execute("inspect.curvature_comb", &json!({"edges": [[40, 10, 10]], "add": true})).unwrap();
        let shown = s.comb().unwrap();
        assert_eq!(s.comb.as_ref().unwrap().picks.len(), 2);
        assert_eq!(shown.teeth.iter().map(Vec::len).collect::<Vec<_>>(), vec![8, 8], "the first call's density is kept");
        assert_eq!(both["combs"].as_array().unwrap().len(), 2);
        let tooth = |c: &[[Vec3; 2]]| c[0][0].dist(c[0][1]);
        assert!((tooth(&shown.teeth[0]) / tooth(&shown.teeth[1]) - 2.0).abs() < 1e-9);
        assert_ne!(one["scale"], both["scale"], "the scale is the pair's, not the first comb's");
        let longer = s.execute("inspect.curvature_comb", &json!({"add": true, "length": 2})).unwrap();
        assert!((longer["scale"].as_f64().unwrap() - 2.0 * both["scale"].as_f64().unwrap()).abs() < 1e-9);
        assert_eq!(s.comb.as_ref().unwrap().picks.len(), 2);
        // A sketch curve keeps its sketch after another becomes active.
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 30], "radius": 5})).unwrap()["curves"][0].clone();
        s.execute("inspect.curvature_comb", &json!({"curves": [c], "add": true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XZ"})).unwrap();
        let r = s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap();
        assert_eq!(r["combs"].as_array().unwrap().len(), 3, "{r}");
        s.execute("inspect.curvature_comb", &json!({"clear": true})).unwrap();
        assert!(s.comb.is_none());
        let on = s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap();
        assert!(on["combs"].as_array().unwrap().is_empty() && s.comb.as_ref().is_some_and(|v| v.picks.is_empty()));
    }

    /// Each tooth of a comb reply as (foot, curvature): the tooth's length over the scale.
    fn tooth_curvatures(r: &Value, comb: usize) -> Vec<([f64; 3], f64)> {
        let scale = r["scale"].as_f64().unwrap();
        r["combs"][comb]["teeth"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                let [a, b] = [0, 1].map(|i| [0, 1, 2].map(|k| t[i][k].as_f64().unwrap()));
                (a, (0..3).map(|k| (b[k] - a[k]).det_powi(2)).sum::<f64>().sqrt() / scale)
            })
            .collect()
    }

    fn assert_comb_radius(comb: &CombReading, center_x: f64, radius: f64, face: bool) {
        assert!(comb.issues.is_empty(), "{:?}", comb.issues);
        assert!(!comb.teeth.is_empty());
        let mut circles = 0;
        for teeth in &comb.teeth {
            assert!(!teeth.is_empty());
            for [foot, tip] in teeth {
                // A circle of radius R satisfies x^2 + y^2 = R^2 and has curvature 1/R.
                // A cylinder's axial isocurves are straight, with zero normal curvature.
                assert!(((foot.x - center_x).det_hypot(foot.y) - radius).abs() < 1e-8, "{foot:?}");
                let curvature = foot.dist(*tip) / comb.scale;
                if face && curvature < 1e-8 {
                    continue;
                }
                assert!((curvature - 1.0 / radius).abs() < 1e-8, "{curvature} at {foot:?}");
                circles += 1;
            }
        }
        assert!(circles > 0, "expected curved teeth");
    }

    #[test]
    fn edge_comb_follows_radius_edit_undo_and_redo_and_matches_reply() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"name": "Cylinder", "radius": 10, "height": 20})).unwrap();
        s.execute("inspect.curvature_comb", &json!({"edges": [[10, 0, 20]], "density": 8})).unwrap();
        let initial = s.comb().unwrap();
        assert_comb_radius(&initial, 0.0, 10.0, false);
        assert!(Arc::ptr_eq(&initial, &s.comb().unwrap()));

        for (command, params, radius) in [
            ("timeline.edit", json!({"feature": "Cylinder", "set": {"radius": "6"}}), 6.0),
            ("edit.undo", json!({}), 10.0),
            ("edit.redo", json!({}), 6.0),
        ] {
            s.execute(command, &params).unwrap();
            let picture = s.comb().unwrap();
            assert_comb_radius(&picture, 0.0, radius, false);
            assert!(picture.teeth[0].iter().all(|[foot, _]| (foot.z - 20.0).abs() < 1e-8));
            let reported = s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap();
            let teeth: Vec<_> = picture.teeth[0].iter().map(|[foot, tip]| [<[f64; 3]>::from(*foot), (*tip).into()]).collect();
            assert_eq!(reported["combs"][0]["teeth"], json!(teeth));
            assert_eq!(reported["scale"], json!(picture.scale));
            assert!((reported["combs"][0]["max_curvature"].as_f64().unwrap() - 1.0 / radius).abs() < 1e-8);
            assert!(Arc::ptr_eq(&picture, &s.comb().unwrap()));
        }
    }

    #[test]
    fn face_comb_follows_radius_edit_and_body_rename() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"name": "Cylinder", "body_name": "Tube", "radius": 10, "height": 20})).unwrap();
        s.execute("inspect.curvature_comb", &json!({"faces": [[10, 0, 10]], "count": 2, "density": 8})).unwrap();
        s.execute("timeline.edit", &json!({"feature": "Cylinder", "set": {"radius": "6"}})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 6.0, true);
        s.execute("body.rename", &json!({"body": "Tube", "name": "Barrel"})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 6.0, true);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 6.0, true);
    }

    #[test]
    fn sketch_curve_comb_follows_dimension_edit_and_reports_deletion() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 10})).unwrap()["curves"][0].clone();
        let dim = s.execute("sketch.dimension", &json!({"entities": [c], "type": "radius", "value": 10})).unwrap();
        let parameter = dim["param"].as_str().unwrap();
        s.execute("inspect.curvature_comb", &json!({"curves": [c], "density": 8})).unwrap();
        s.execute("parameters.change", &json!({"changes": {parameter: "6 mm"}})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 6.0, false);
        s.execute("sketch.delete", &json!({"entities": [c]})).unwrap();
        let comb = s.comb().unwrap();
        assert!(comb.teeth.is_empty());
        assert_eq!(comb.issues.len(), 1);
        assert_eq!(comb.issues[0].message, "inspect.comb_curve_missing");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 6.0, false);
    }

    /// A 3D sketch to draw in.
    fn sketch_3d() -> Session {
        let mut s = Session::default();
        s.execute("sketch.create3d", &json!({})).unwrap();
        s
    }

    /// The id of the one curve `command` draws.
    fn drawn(s: &mut Session, command: &str, params: Value) -> String {
        s.execute(command, &params).unwrap()["curves"][0].as_str().unwrap().to_string()
    }

    /// The one join of a reply: (the curves, angle in degrees, curvature jump in 1/mm).
    fn only_join(r: &Value) -> (Value, f64, f64) {
        let joins = r["joins"].as_array().unwrap();
        assert_eq!(joins.len(), 1, "{r}");
        (joins[0]["curves"].clone(), joins[0]["angle_deg"].as_f64().unwrap(), joins[0]["curvature_jump_per_mm"].as_f64().unwrap())
    }

    /// The arc of radius 10 about (5, 7, -3) in the plane of the unit vectors u = (2, -1, 2)/3 and
    /// v = (2, 2, -1)/3, a quarter turn from u to v.
    fn tilted(along_u: f64, along_v: f64) -> [f64; 3] {
        [5.0 + (2.0 * along_u + 2.0 * along_v) / 3.0, 7.0 + (-along_u + 2.0 * along_v) / 3.0, -3.0 + (2.0 * along_u - along_v) / 3.0]
    }

    fn tilted_arc(s: &mut Session) -> String {
        let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        drawn(s, "sketch.arc3d", json!({"start": tilted(10.0, 0.0), "through": tilted(h, h), "end": tilted(0.0, 10.0)}))
    }

    /// A 3D arc of diameter 20 bends 1/10 at every tooth in any position, its teeth standing away
    /// from its centre; a 3D line is straight. Both commands read them the same.
    #[test]
    fn a_3d_arc_reads_its_radius_in_any_position_and_a_3d_line_is_straight() {
        let mut s = sketch_3d();
        let arc = tilted_arc(&mut s);
        let line = drawn(&mut s, "sketch.line3d", json!({"points": [[1, 2, 3], [40, -20, 31]]}));
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [arc, line], "density": 25})).unwrap();
        let teeth = tooth_curvatures(&r, 0);
        assert_eq!(teeth.len(), 25, "{r}");
        let from_center = |p: [f64; 3]| (p[0] - 5.0).det_hypot(p[1] - 7.0).det_hypot(p[2] + 3.0);
        for (k, (foot, curvature)) in teeth.iter().enumerate() {
            assert!((curvature - 0.1).abs() < 1e-9 && (from_center(*foot) - 10.0).abs() < 1e-9, "{curvature} at {foot:?}");
            let tip = [0, 1, 2].map(|i| r["combs"][0]["envelope"][k][i].as_f64().unwrap());
            let length = 0.1 * r["scale"].as_f64().unwrap();
            assert!((from_center(tip) - 10.0 - length).abs() < 1e-9, "away from the centre: {tip:?}");
        }
        assert!((r["combs"][0]["min_radius"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{r}");
        assert!(tooth_curvatures(&r, 1).iter().all(|(_, k)| *k == 0.0) && r["combs"][1]["min_radius"].is_null(), "{r}");
        assert!(r.get("joins").is_none(), "they don't meet: {r}");

        let r = s.execute("inspect.minimum_radius", &json!({"curves": [arc, line]})).unwrap();
        assert!((r["items"][0]["min_radius"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{r}");
        assert!(r["items"][1]["min_radius"].is_null() && r["items"][1].get("at").is_none(), "{r}");
        assert!((r["min_radius"].as_f64().unwrap() - 10.0).abs() < 1e-9, "{r}");
    }

    /// A helix of radius r = 10 and pitch 20 bends r/(r² + c²) with c = 20/2π everywhere: 0.09080
    /// 1/mm, a radius of 11.013 mm. A linked one is a cubic spline through points of it, within
    /// t = 40e-6 mm (a millionth of its height). Points h radians apart leave such a spline
    /// r h⁴/384 off the helix, so h² <= √(384 t/r) = 0.0392, and its second derivative off by at
    /// most h²/12 = 0.33 % of itself. That ripple is the curve's own: it averages out.
    #[test]
    fn a_helix_reads_its_curvature_within_the_ripple_of_its_spline() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 40})).unwrap();
        s.execute("sketch.create3d", &json!({})).unwrap();
        let helix = s.execute("sketch.helix", &json!({"face": [10, 0, 20], "input": "pitch", "pitch": 20})).unwrap();
        assert!((helix["pitch"].as_f64().unwrap() - 20.0).abs() < 1e-9, "{helix}");
        let c = 20.0 / std::f64::consts::TAU;
        let radius = (100.0 + c * c) / 10.0;
        let curves = json!([helix["wires"][0]]);
        let r = s.execute("inspect.curvature_comb", &json!({"curves": curves, "density": 200})).unwrap();
        let teeth = tooth_curvatures(&r, 0);
        assert_eq!(teeth.len(), 200);
        let ripple = (384.0 * 40e-6 / 10.0_f64).sqrt() / 12.0;
        for (foot, k) in &teeth {
            assert!((k * radius - 1.0).abs() < ripple, "{k} vs {} at {foot:?}", 1.0 / radius);
        }
        let mean = teeth.iter().map(|t| t.1).sum::<f64>() / 200.0;
        assert!((mean - 1.0 / radius).abs() < 5e-6, "{mean} vs {}", 1.0 / radius);
        let r = s.execute("inspect.minimum_radius", &json!({"curves": curves})).unwrap();
        let least = r["min_radius"].as_f64().unwrap();
        assert!(least <= radius && least > radius * (1.0 - ripple), "{least} vs {radius}");
    }

    /// Where two picked curves meet, the reply gives the angle and the curvature jump: a line
    /// running tangent into the arc of diameter 20 turns 0 degrees and jumps by 1/10, whichever way
    /// either is drawn, and a line square to it turns 90. In one plane sketch it reads the same.
    #[test]
    fn where_two_curves_meet_the_reply_gives_the_angle_and_the_curvature_jump() {
        let mut s = sketch_3d();
        let arc = tilted_arc(&mut s);
        let on = drawn(&mut s, "sketch.line3d", json!({"points": [tilted(10.0, -15.0), tilted(10.0, 0.0)]}));
        let back = drawn(&mut s, "sketch.line3d", json!({"points": [tilted(0.0, 10.0), tilted(-15.0, 10.0)]}));
        let square = drawn(&mut s, "sketch.line3d", json!({"points": [tilted(25.0, 0.0), tilted(10.0, 0.0)]}));
        for (line, angle, end) in [(&on, 0.0, tilted(10.0, 0.0)), (&back, 0.0, tilted(0.0, 10.0)), (&square, 90.0, tilted(10.0, 0.0))] {
            for command in ["inspect.curvature_comb", "inspect.minimum_radius"] {
                let r = s.execute(command, &json!({"curves": [line, arc]})).unwrap();
                let (curves, turned, jump) = only_join(&r);
                assert_eq!(curves, json!([line, arc]));
                assert!((turned - angle).abs() < 1e-6 && (jump - 0.1).abs() < 1e-9, "{turned} degrees, {jump} 1/mm: {r}");
                let at = [0, 1, 2].map(|i| r["joins"][0]["at"][i].as_f64().unwrap());
                assert!((0..3).all(|i| (at[i] - end[i]).abs() < 1e-9), "{at:?} vs {end:?}");
            }
        }
        // The same curve twice doesn't meet itself, and a closed one has no ends.
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [arc, arc]})).unwrap();
        assert!(r.get("joins").is_none(), "{r}");
        // A line shorter than the reach of a join is open, and starts where the arc does.
        let short = drawn(&mut s, "sketch.line3d", json!({"points": [tilted(10.0, 0.0), tilted(10.0005, 0.0)]}));
        let (_, turned, _) = only_join(&s.execute("inspect.curvature_comb", &json!({"curves": [arc, short]})).unwrap());
        assert!((turned - 90.0).abs() < 1e-6, "{turned} degrees");
        // Two splines that leave and arrive alike but part in between meet at both ends, whichever
        // way the second is drawn.
        let mut points = json!([[0, 50, 0], [5, 55, 0], [10, 60, 0], [20, 60, 9], [30, 60, 0], [35, 55, 0], [40, 50, 0]]);
        let one = drawn(&mut s, "sketch.spline3d.control_point", json!({"points": points}));
        points[3] = json!([20, 60, -9]);
        let two = drawn(&mut s, "sketch.spline3d.control_point", json!({"points": points}));
        points.as_array_mut().unwrap().reverse();
        let back = drawn(&mut s, "sketch.spline3d.control_point", json!({"points": points}));
        for other in [two, back] {
            let r = s.execute("inspect.curvature_comb", &json!({"curves": [one, other]})).unwrap();
            assert_eq!(r["joins"].as_array().map(Vec::len), Some(2), "{r}");
        }
        // Flat curves: a line along the tangent of an arc of radius 5 at its start, (5, 0).
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let line = drawn(&mut s, "sketch.line", json!({"points": [[5, -10], [5, 0]]}));
        let h = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        let arc = drawn(&mut s, "sketch.arc.three_point", json!({"start": [5, 0], "through": [h, h], "end": [0, 5]}));
        let (_, turned, jump) = only_join(&s.execute("inspect.curvature_comb", &json!({"curves": [line, arc]})).unwrap());
        assert!(turned.abs() < 1e-6 && (jump - 0.2).abs() < 1e-9, "{turned} degrees, {jump} 1/mm");
        // A body edge: a 3D line that runs on along the top front edge of a block, from its end.
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
        s.execute("sketch.create3d", &json!({})).unwrap();
        let line = drawn(&mut s, "sketch.line3d", json!({"points": [[120, 0, 20], [130, 0, 20]]}));
        for command in ["inspect.curvature_comb", "inspect.minimum_radius"] {
            let r = s.execute(command, &json!({"curves": [line], "edges": [[110, 0, 20]]})).unwrap();
            let (curves, turned, jump) = only_join(&r);
            assert_eq!(curves, json!([line, "edge@110,0,20"]));
            assert!(turned.abs() < 1e-6 && jump == 0.0, "{turned} degrees, {jump} 1/mm");
        }
    }

    /// A curvature-continuous 3D blend between a line and an arc of diameter 20 meets both with no
    /// jump; its own curvature is 0 at the line and 1/10 at the arc.
    #[test]
    fn a_curvature_continuous_3d_blend_has_no_jump_at_either_end() {
        let mut s = sketch_3d();
        let arc = tilted_arc(&mut s);
        let line = drawn(&mut s, "sketch.line3d", json!({"points": [tilted(14.0, -40.0), tilted(14.0, -20.0)]}));
        let ends = json!({"a": format!("{line}.end"), "b": format!("{arc}.start"), "continuity": "g2"});
        let blend = drawn(&mut s, "sketch.blend_curve3d", ends);
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [line, blend, arc]})).unwrap();
        let joins = r["joins"].as_array().unwrap();
        assert_eq!(joins.iter().map(|j| j["curves"].clone()).collect::<Vec<_>>(), vec![json!([line, blend]), json!([blend, arc])]);
        for join in joins {
            assert!(join["angle_deg"].as_f64().unwrap() < 1e-6 && join["curvature_jump_per_mm"].as_f64().unwrap() < 1e-9, "{join}");
        }
        let teeth = tooth_curvatures(&r, 1);
        assert!(teeth[0].1 < 1e-9 && (teeth[teeth.len() - 1].1 - 0.1).abs() < 1e-9, "{teeth:?}");
    }

    /// A flat circle of radius 5, a 3D arc of radius 10 and a body edge of radius 10 in one call
    /// share one scale. The 3D arc lies on the edge, and a second is linked to it: their teeth
    /// stand on the same side as the edge's, away from the axis.
    #[test]
    fn flat_curves_3d_curves_and_edges_share_one_scale_and_one_side() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 20})).unwrap();
        s.execute("sketch.create3d", &json!({})).unwrap();
        let circle = drawn(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        let h = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
        let arc = drawn(&mut s, "sketch.arc3d", json!({"start": [10, 0, 20], "through": [h, h, 20], "end": [0, 10, 20]}));
        let linked = s.execute("sketch.include_3d", &json!({"refs": [{"edge": [10, 0, 20]}]})).unwrap()["created"]["wires"][0].clone();
        let r = s.execute("inspect.curvature_comb", &json!({"curves": [circle, arc, linked], "edges": [[10, 0, 20]], "density": 16})).unwrap();
        assert_eq!(r["combs"].as_array().unwrap().len(), 4, "{r}");
        for (comb, radius) in [(0, 5.0), (1, 10.0), (2, 10.0), (3, 10.0)] {
            let length = r["scale"].as_f64().unwrap() / radius;
            for (k, (foot, curvature)) in tooth_curvatures(&r, comb).into_iter().enumerate() {
                assert!((curvature - 1.0 / radius).abs() < 1e-9, "comb {comb}: {curvature}");
                assert!((foot[0].det_hypot(foot[1]) - radius).abs() < 1e-9, "comb {comb}: {foot:?}");
                let tip = &r["combs"][comb]["envelope"][k];
                let out = tip[0].as_f64().unwrap().det_hypot(tip[1].as_f64().unwrap());
                // The flat circle's curvature is a difference quotient, good to about 1e-9.
                assert!((out - radius - length).abs() < 1e-7, "comb {comb}: a tooth of {length} outward reaches {out}");
            }
        }
    }

    /// The shown comb of a 3D arc follows its middle point: over the chord of 20 a middle 10 high
    /// is radius 10, and one 5 high is (100 + 25)/10 = 12.5. Deleted, it is reported as gone.
    #[test]
    fn a_3d_curve_comb_follows_a_moved_point_and_reports_deletion() {
        let mut s = sketch_3d();
        let arc = drawn(&mut s, "sketch.arc3d", json!({"start": [-10, 0, 0], "through": [0, 0, 10], "end": [10, 0, 0]}));
        s.execute("inspect.curvature_comb", &json!({"curves": [arc], "density": 9})).unwrap();
        let shows = |s: &Session, radius: f64, height: f64| {
            let comb = s.comb().unwrap();
            assert!(comb.issues.is_empty(), "{:?}", comb.issues);
            assert_eq!(comb.teeth[0].len(), 9);
            for [foot, tip] in &comb.teeth[0] {
                assert!(((foot.x).det_hypot(foot.z - (height - radius)) - radius).abs() < 1e-9, "{foot:?}");
                assert!((foot.dist(*tip) / comb.scale - 1.0 / radius).abs() < 1e-9);
            }
        };
        shows(&s, 10.0, 10.0);
        s.execute("sketch.move3d", &json!({"wire": arc, "index": 1, "to": [0, 0, 5]})).unwrap();
        shows(&s, 12.5, 5.0);
        s.execute("edit.undo", &json!({})).unwrap();
        shows(&s, 10.0, 10.0);
        s.execute("sketch.delete", &json!({"entities": [arc]})).unwrap();
        let comb = s.comb().unwrap();
        assert!(comb.teeth.is_empty());
        assert_eq!(comb.issues.iter().map(|i| i.message).collect::<Vec<_>>(), vec!["inspect.comb_curve_missing"]);
    }

    /// An id the sketch has no curve of is refused by name, beside curves it has too, and so is
    /// what has no curvature to read: a brush stroke, and a curve known only as its points.
    #[test]
    fn an_unknown_curve_id_and_a_curve_without_a_curvature_are_refused_by_name() {
        let mut s = sketch_3d();
        let arc = tilted_arc(&mut s);
        let stroke = s.execute("sketch.brush_3d", &json!({"points": [[0, 0, 0], [5, 1, 0], [9, 0, 3]]})).unwrap()["curves"][0].clone();
        for command in ["inspect.curvature_comb", "inspect.minimum_radius"] {
            let refused = |s: &mut Session, id: &Value| s.execute(command, &json!({"curves": [arc, id]})).unwrap_err().to_string();
            for id in [json!("w99"), json!("c99"), json!("")] {
                let e = refused(&mut s, &id);
                assert!(e.contains(id.as_str().unwrap()) && (e.contains("unknown curve") || e.contains("can no longer be found")), "{command}: {e}");
            }
            let e = refused(&mut s, &stroke);
            assert!(e.contains(stroke.as_str().unwrap()) && e.contains("brush stroke"), "{command}: {e}");
        }
        let sketch = s.active_sketch.unwrap();
        let mut doc = (*s.doc).clone();
        doc.sketch_mut(sketch).unwrap().wires.iter_mut().filter(|w| w.id == arc).for_each(|w| {
            w.arc = None;
            w.fit.clear();
        });
        s.set_doc(doc);
        // The next command evaluates it.
        drawn(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 5]]}));
        for command in ["inspect.curvature_comb", "inspect.minimum_radius"] {
            let e = s.execute(command, &json!({"curves": [arc]})).unwrap_err().to_string();
            assert!(e.contains(&arc) && e.contains("only as points"), "{command}: {e}");
        }
    }

    fn two_cylinder_placements() -> Session {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("solid.cylinder", &json!({"body_name": "Tube", "radius": 5, "height": 20})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Part", "translate": [30, 0, 0]})).unwrap();
        s
    }

    #[test]
    fn edge_comb_follows_the_picked_component_placement() {
        let mut s = two_cylinder_placements();
        s.execute("inspect.curvature_comb", &json!({"edges": [[5, 0, 20]], "density": 8})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:1", "translate": [100, 0, 0], "move_grounded": true})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 100.0, 5.0, false);
    }

    #[test]
    fn deleting_the_picked_placement_leaves_its_comb_missing() {
        let mut s = two_cylinder_placements();
        s.execute("inspect.curvature_comb", &json!({"edges": [[5, 0, 20]], "density": 8})).unwrap();
        s.execute("selection.delete", &json!({"occurrences": ["Part:1"]})).unwrap();
        assert!(s.world_state().unwrap().body("Tube").is_some(), "the surviving placement takes the shown name");
        let comb = s.comb().unwrap();
        assert!(comb.teeth.is_empty());
        assert_eq!(comb.issues.len(), 1);
        assert_eq!(comb.issues[0].message, "inspect.comb_edge_missing");
    }

    #[test]
    fn edge_comb_on_the_second_placement_follows_its_move_and_renames() {
        let mut s = two_cylinder_placements();
        s.execute("inspect.curvature_comb", &json!({"edges": [[35, 0, 20]], "density": 8})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:2", "translate": [70, 0, 0]})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 100.0, 5.0, false);
        s.execute("component.rename", &json!({"component": "Part", "name": "Renamed"})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 100.0, 5.0, false);
        s.execute("body.rename", &json!({"body": "Tube", "name": "Barrel"})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 100.0, 5.0, false);
        s.execute("selection.delete", &json!({"occurrences": ["Renamed:1"]})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 100.0, 5.0, false);
    }

    /// The 60 mm front top edge of a block, cut into 0 to 12, 12.05 to 32 and 38 to 60 mm by two
    /// notches, loses its first piece: a comb on that one is gone, though the next piece starts
    /// 0.06 mm from where it was picked and takes its number, and one on the second piece stays
    /// there under its new number.
    #[test]
    fn a_comb_on_a_piece_of_a_cut_edge_stays_on_that_piece() {
        for (picked, stays) in [(11.99, false), (25.0, true)] {
            let mut s = Session::default();
            let notch = |s: &mut Session, from: f64, to: f64| {
                let params = json!({"corner": [from, -2, 7], "length": to - from, "width": 5, "height": 5, "operation": "cut"});
                s.execute("solid.box", &params).unwrap();
            };
            s.execute("solid.box", &json!({"length": 60, "width": 20, "height": 10, "body_name": "Block"})).unwrap();
            notch(&mut s, 12.0, 12.05);
            notch(&mut s, 32.0, 38.0);
            s.execute("inspect.curvature_comb", &json!({"edges": [[picked, 0, 10]], "density": 8})).unwrap();
            let before = s.comb().unwrap();
            let name = s.comb.as_ref().unwrap().picks[0].body_target().unwrap().name.clone().unwrap();
            assert_eq!(super::whole_edge_name(&name).len() + 2, name.len(), "one of several pieces: {name}");
            notch(&mut s, -2.0, 12.025);
            let after = s.comb().unwrap();
            assert_eq!(after.issues.len(), usize::from(!stays), "{picked}: {:?}", after.issues);
            assert_eq!(after.teeth.is_empty(), !stays, "{picked}");
            for [foot, _] in after.teeth.iter().flatten() {
                assert!(foot.x > 12.05 - 1e-9 && foot.x < 32.0 + 1e-9, "{picked}: {foot:?} is off the second piece");
            }
            // Three pieces again, as when it was picked, and none of them is the one that went.
            notch(&mut s, 45.0, 46.0);
            assert_eq!(s.comb().unwrap().teeth, after.teeth, "{picked}");
            s.execute("edit.undo", &json!({})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(s.comb().unwrap().teeth, before.teeth, "{picked}");
        }
    }

    /// A placement moved into another component keeps its comb where it stands.
    #[test]
    fn edge_comb_follows_its_placement_into_another_component() {
        let mut s = two_cylinder_placements();
        s.execute("inspect.curvature_comb", &json!({"edges": [[35, 0, 20]], "density": 8})).unwrap();
        s.execute("component.create", &json!({"name": "Group", "activate": false})).unwrap();
        s.execute("occurrence.reparent", &json!({"occurrence": "Part:2", "parent": "Group"})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 30.0, 5.0, false);
    }

    /// Two copies of a subassembly hold the same inner placement: when the copy a comb was picked
    /// in goes, the comb goes, and is not drawn on the other.
    #[test]
    fn a_comb_in_a_deleted_subassembly_is_not_drawn_in_the_other_copy() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Sub"})).unwrap();
        s.execute("component.create", &json!({"name": "Part", "parent": "Sub"})).unwrap();
        s.execute("solid.cylinder", &json!({"body_name": "Tube", "radius": 5, "height": 20})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.copy", &json!({"component": "Sub", "translate": [30, 0, 0]})).unwrap();
        s.execute("inspect.curvature_comb", &json!({"edges": [[35, 0, 20]], "density": 8})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 30.0, 5.0, false);
        s.execute("selection.delete", &json!({"occurrences": ["Sub:2"]})).unwrap();
        let gone = s.comb().unwrap();
        assert!(gone.teeth.is_empty());
        assert_eq!(gone.issues.len(), 1);
    }

    #[test]
    fn adding_combs_reports_missing_picks_in_the_reply() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"name": "Cylinder", "body_name": "Tube", "radius": 10, "height": 20})).unwrap();
        let before = s.execute("inspect.curvature_comb", &json!({"edges": [[10, 0, 20]], "density": 8})).unwrap();
        assert!(before.get("missing").is_none());
        s.execute("timeline.suppress", &json!({"feature": "Cylinder", "suppressed": true})).unwrap();
        for options in [json!({"add": true}), json!({"add": true, "density": 12})] {
            let r = s.execute("inspect.curvature_comb", &options).unwrap();
            assert_eq!(r["combs"], json!([]));
            let missing = r["missing"].as_array().unwrap();
            assert_eq!(missing.len(), 1);
            let reason = missing[0].as_str().unwrap();
            assert!(reason.starts_with("Edge Tube (") && reason.ends_with("can no longer be found."), "{reason}");
        }
    }

    #[test]
    fn a_hidden_body_keeps_its_edge_comb_and_restores_its_face_comb_when_shown() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"body_name": "Tube", "radius": 10, "height": 20})).unwrap();
        let before = s.execute("inspect.curvature_comb", &json!({"edges": [[10, 0, 20]], "faces": [[10, 0, 10]], "count": 2, "density": 8})).unwrap();
        assert!(before["combs"].as_array().unwrap().len() > 1);
        s.execute("browser.visibility", &json!({"items": ["Tube"], "visible": false})).unwrap();
        let hidden = s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap();
        assert_eq!(hidden["combs"].as_array().unwrap().len(), 1);
        assert_eq!(hidden["combs"][0]["curve"], "edge@10,0,20");
        assert!(hidden.get("missing").is_none());
        assert!(s.comb().unwrap().issues.is_empty());
        s.execute("browser.visibility", &json!({"items": ["Tube"], "visible": true})).unwrap();
        assert_eq!(s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap(), before);
    }

    #[test]
    fn removed_edge_and_face_combs_are_reported_once_and_undo_restores_them() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"name": "Cylinder", "body_name": "Tube", "radius": 10, "height": 20})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [24, 0, 0], "radius": 10, "height": 20})).unwrap();
        s.execute("inspect.curvature_comb", &json!({"edges": [[10, 0, 20]], "faces": [[10, 0, 10]], "count": 2, "density": 8})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 10.0, true);
        s.execute("timeline.suppress", &json!({"feature": "Cylinder", "suppressed": true})).unwrap();
        let missing = s.comb().unwrap();
        assert!(missing.teeth.is_empty(), "the nearby cylinder is a different body");
        let issues = missing.take_notice().unwrap();
        assert_eq!(issues.iter().map(|i| i.message).collect::<Vec<_>>(), ["inspect.comb_edge_missing", "inspect.comb_face_missing"]);
        assert!(issues.iter().all(|i| i.english().contains("Tube") && i.english().contains("can no longer be found")));
        assert!(s.comb().unwrap().take_notice().is_none());
        assert_eq!(s.execute("inspect.curvature_comb", &json!({"add": true})).unwrap()["combs"], json!([]));
        s.execute("inspect.curvature_comb", &json!({"add": true, "density": 12})).unwrap();
        assert!(s.comb().unwrap().take_notice().is_none());
        s.execute("edit.undo", &json!({})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 10.0, true);
    }

    #[test]
    fn unnamed_edge_comb_only_uses_a_nearby_point_on_its_body() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"name": "Cylinder", "radius": 10, "height": 20})).unwrap();
        s.execute("inspect.curvature_comb", &json!({"edges": [[10, 0, 20]], "density": 8})).unwrap();
        let view = Arc::get_mut(s.comb.as_mut().unwrap()).unwrap();
        let CombPick::Edge { target } = &mut view.picks[0] else { panic!("expected an edge pick") };
        // Model an unnamed imported edge. Its old point is 0.25 mm from the first edited rim
        // and 4 mm from the second, farther than the 1 mm cap on the point fallback.
        target.name = None;
        s.execute("timeline.edit", &json!({"feature": "Cylinder", "set": {"radius": "9.75"}})).unwrap();
        assert_comb_radius(&s.comb().unwrap(), 0.0, 9.75, false);
        s.execute("timeline.edit", &json!({"feature": "Cylinder", "set": {"radius": "6"}})).unwrap();
        let comb = s.comb().unwrap();
        assert!(comb.teeth.is_empty());
        assert_eq!(comb.issues.len(), 1);
    }

    /// An edge's comb is its exact curve's: on a cylinder's circular edge of radius R every tooth
    /// reads 1/R to 1e-9, at any display quality (the comb never reads the mesh), the teeth stand
    /// out of the circle (away from its centre), and `density` is the number of teeth.
    #[test]
    fn an_edge_comb_is_exact_and_has_density_teeth() {
        use solidcraft_doc::display_quality::{DisplayQuality, set_current};
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"base": [50, 0, 0], "radius": 0.75, "height": 40})).unwrap();
        let mut feet = Vec::new();
        for quality in [DisplayQuality::Coarse, DisplayQuality::Ultra] {
            set_current(quality);
            let r = s.execute("inspect.curvature_comb", &json!({"edges": [[50.75, 0, 40]], "density": 7})).unwrap();
            let teeth = tooth_curvatures(&r, 0);
            assert_eq!(teeth.len(), 7, "{r}");
            for (foot, k) in &teeth {
                assert!((k - 1.0 / 0.75).abs() < 1e-9, "{k} at {foot:?}");
                assert!(((foot[0] - 50.0).det_hypot(foot[1]) - 0.75).abs() < 1e-9 && (foot[2] - 40.0).abs() < 1e-9, "{foot:?}");
            }
            let tip = &r["combs"][0]["envelope"][2];
            assert!((tip[0].as_f64().unwrap() - 50.0).det_hypot(tip[1].as_f64().unwrap()) > 0.75, "outside the circle");
            assert!((r["combs"][0]["max_curvature"].as_f64().unwrap() - 1.0 / 0.75).abs() < 1e-9);
            feet.push(r["combs"][0]["teeth"].clone());
        }
        set_current(DisplayQuality::Normal);
        assert_eq!(feet[0], feet[1], "the same comb at any display quality");
        let r = s.execute("inspect.curvature_comb", &json!({"edges": [[50.75, 0, 0]], "density": 123})).unwrap();
        assert_eq!(r["combs"][0]["teeth"].as_array().unwrap().len(), 123);
        for density in [json!("x"), json!(-5), json!(1e300)] {
            assert!(s.execute("inspect.curvature_comb", &json!({"edges": [[50.75, 0, 0]], "density": density})).is_ok(), "{density}: clamped");
        }
    }

    /// An ellipse's curvature, a b / (b² cos² t + a² sin² t)^{3/2} at angle t, is a/b² at the ends of
    /// its major axis and b/a² at those of its minor one: the comb of an extruded ellipse's edge
    /// reads it at every tooth, the ends included.
    #[test]
    fn an_ellipse_edge_comb_matches_the_closed_form() {
        let (a, b) = (10.0_f64, 4.0_f64);
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [a, 0], "minor_radius": b})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 5})).unwrap();
        let r = s.execute("inspect.curvature_comb", &json!({"edges": [[0, b, 5]], "density": 40})).unwrap();
        let exact = |p: [f64; 3]| {
            let (c, sn) = (p[0] / a, p[1] / b);
            a * b / (b * b * c * c + a * a * sn * sn).det_powf(1.5)
        };
        let teeth = tooth_curvatures(&r, 0);
        assert!(teeth.len() >= 20, "{r}");
        for (foot, k) in &teeth {
            assert!(((foot[0] / a).det_hypot(foot[1] / b) - 1.0).abs() < 1e-9, "on the ellipse: {foot:?}");
            assert!((k - exact(*foot)).abs() < 1e-9 * exact(*foot), "{k} vs {} at {foot:?}", exact(*foot));
        }
        // The vertices: the teeth at the ends of the axes, wherever the edge's parameter puts them.
        let at = |q: [f64; 2]| teeth.iter().find(|(f, _)| (f[0] - q[0]).det_hypot(f[1] - q[1]) < 1e-9).map(|t| t.1);
        let major = [[a, 0.0], [-a, 0.0]].into_iter().filter_map(at).collect::<Vec<_>>();
        let minor = [[0.0, b], [0.0, -b]].into_iter().filter_map(at).collect::<Vec<_>>();
        assert!(!major.is_empty() && !minor.is_empty(), "teeth at the vertices: {teeth:?}");
        assert!(major.iter().all(|k| (k - a / (b * b)).abs() < 1e-9), "{major:?}");
        assert!(minor.iter().all(|k| (k - b / (a * a)).abs() < 1e-12), "{minor:?}");
        assert!((r["combs"][0]["max_curvature"].as_f64().unwrap() - a / (b * b)).abs() < 1e-9, "{r}");
    }

    /// The inspection analyses find a moved component's edges and faces where they are shown.
    /// A picked point was mapped into the component's own frame before these commands ran, but
    /// isocurves and face combs look for the face in the placed model, so they found no face; an
    /// edge comb and Minimum Radius Analysis looked in the component's frame and replied (and drew)
    /// the comb and the smallest radius there, at its origin. The R5 × 10 cylinder, moved 100
    /// along X, has its top rim on the circle about (100, 0, 10).
    #[test]
    fn a_moved_components_edges_and_faces_are_inspected_where_they_are_shown() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 5, "height": 10})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:1", "translate": [100, 0, 0], "move_grounded": true})).unwrap();
        let iso = s.execute("inspect.isocurve", &json!({"faces": [[105, 0, 5]], "count": 2})).unwrap();
        assert!(!iso["curves"].as_array().unwrap().is_empty(), "{iso}");
        for point in iso["curves"].as_array().unwrap().iter().flat_map(|c| c.as_array().unwrap()) {
            let x = point[0].as_f64().unwrap();
            assert!((95.0 - 1e-6..=105.0 + 1e-6).contains(&x), "on the moved side face: {point}");
        }
        let face = s.execute("inspect.curvature_comb", &json!({"faces": [[105, 0, 5]], "count": 2, "density": 8})).unwrap();
        assert!(!face["combs"].as_array().unwrap().is_empty(), "{face}");
        let r = s.execute("inspect.curvature_comb", &json!({"edges": [[105, 0, 10]], "density": 8})).unwrap();
        let teeth = tooth_curvatures(&r, 0);
        assert_eq!(teeth.len(), 8, "{r}");
        for (foot, k) in &teeth {
            assert!(((foot[0] - 100.0).det_hypot(foot[1]) - 5.0).abs() < 1e-9 && (foot[2] - 10.0).abs() < 1e-9, "on the moved rim: {foot:?}");
            assert!((k - 0.2).abs() < 1e-9, "{k}");
        }
        let picked = s.execute("inspect.minimum_radius", &json!({"edges": [[105, 0, 10]], "faces": [[105, 0, 5]]})).unwrap();
        let listed = s.execute("inspect.minimum_radius", &json!({})).unwrap();
        for r in [&picked, &listed] {
            let at: Vec<f64> = r["items"].as_array().unwrap().iter().filter_map(|i| i["at"][0].as_f64()).collect();
            assert!(!at.is_empty() && at.iter().all(|x| (95.0..=105.0).contains(x)), "found on the moved cylinder: {r}");
            assert!((r["min_radius"].as_f64().unwrap() - 5.0).abs() < 1e-6, "{r}");
        }
    }

    /// Minimum Radius Analysis leaves a hidden body out, as Isocurve Analysis and the other
    /// analyses do: with nothing picked it listed the hidden body's faces and answered its smaller
    /// radius, and a point on the hidden body picked one of its edges or faces. Shown again, it is
    /// measured.
    #[test]
    fn minimum_radius_leaves_hidden_bodies_out() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 8, "height": 10, "body_name": "Wide"})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [50, 0, 0], "radius": 2, "height": 10, "operation": "new_body", "body_name": "Thin"})).unwrap();
        s.execute("browser.visibility", &json!({"items": ["Thin"], "visible": false})).unwrap();
        let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 8.0).abs() < 0.4, "the shown cylinder's radius: {r}");
        let listed: Vec<&str> = r["items"].as_array().unwrap().iter().map(|i| i["item"].as_str().unwrap()).collect();
        assert!(!listed.is_empty() && listed.iter().all(|i| i.starts_with("Wide:")), "{listed:?}");
        assert!(s.execute("inspect.minimum_radius", &json!({"faces": [[52, 0, 5]]})).is_err(), "no shown face there");
        assert!(s.execute("inspect.minimum_radius", &json!({"edges": [[52, 0, 10]]})).is_err(), "no shown edge there");
        s.execute("browser.visibility", &json!({"items": ["Thin"], "visible": true})).unwrap();
        let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 2.0).abs() < 0.2, "shown again: {r}");
        let r = s.execute("inspect.minimum_radius", &json!({"faces": [[52, 0, 5]]})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 2.0).abs() < 0.2, "{r}");
        let r = s.execute("inspect.minimum_radius", &json!({"edges": [[52, 0, 10]]})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 2.0).abs() < 0.2, "the rim's radius: {r}");
    }

    /// A body name that is no body is refused, not left out of the answer.
    #[test]
    fn center_of_mass_refuses_a_name_that_is_no_body() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        let r = s.execute("inspect.center_of_mass", &json!({"bodies": ["Block", "Blokc"]}));
        let why = r.expect_err("a misspelled body is not left out").to_string();
        assert!(why.contains("Blokc"), "{why}");
    }

    /// A placed component's sketch curves are combed and measured where the sketch is shown, as
    /// its edges and faces are.
    #[test]
    fn a_moved_components_sketch_curves_are_inspected_where_they_are_shown() {
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let c = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 5})).unwrap()["curves"][0].clone();
        let sketch = s.active_sketch.unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": "Part:1", "translate": [100, 0, 0], "move_grounded": true})).unwrap();
        let comb = s.execute("inspect.curvature_comb", &json!({"sketch": sketch, "curves": [c], "density": 8})).unwrap();
        for (foot, k) in &tooth_curvatures(&comb, 0) {
            assert!(((foot[0] - 100.0).det_hypot(foot[1]) - 5.0).abs() < 1e-9, "on the moved circle: {foot:?}");
            assert!((k - 0.2).abs() < 1e-9, "{k}");
        }
        let r = s.execute("inspect.minimum_radius", &json!({"sketch": sketch, "curves": [c]})).unwrap();
        assert!((95.0 - 1e-6..=105.0 + 1e-6).contains(&r["at"][0].as_f64().unwrap()), "{r}");
    }

    /// A face comb follows the surface: on a cylinder's side the iso curves round it read 1/R at
    /// every tooth and those along it 0, the teeth along the surface normal; `scale` sets the teeth's
    /// length per unit curvature and `length` multiplies the automatic one.
    #[test]
    fn a_face_comb_is_the_normal_curvature_and_scale_sets_its_length() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 6, "height": 30})).unwrap();
        let r = s.execute("inspect.curvature_comb", &json!({"faces": [[6, 0, 15]], "count": 3, "density": 9})).unwrap();
        let combs = r["combs"].as_array().unwrap();
        let (mut rings, mut lines) = (0, 0);
        for (i, comb) in combs.iter().enumerate() {
            let teeth = tooth_curvatures(&r, i);
            assert_eq!(teeth.len(), 9, "{comb}");
            if teeth.iter().all(|(_, k)| *k == 0.0) {
                lines += 1;
                assert!(comb["min_radius"].is_null());
            } else {
                rings += 1;
                assert!(teeth.iter().all(|(_, k)| (k - 1.0 / 6.0).abs() < 1e-9), "{teeth:?}");
                // Out of the surface, along its normal (radially, at the tooth's height).
                for t in comb["teeth"].as_array().unwrap() {
                    let q = |i: usize, k: usize| t[i][k].as_f64().unwrap();
                    assert!((q(1, 2) - q(0, 2)).abs() < 1e-9 && q(1, 0).det_hypot(q(1, 1)) > 6.0 + 1e-6, "{t}");
                }
            }
        }
        assert_eq!((rings, lines), (3, 3), "{r}");
        // Tooth length is curvature × scale.
        let tooth = |r: &Value| tooth_curvatures(r, 0)[0].1 * r["scale"].as_f64().unwrap();
        let auto = s.execute("inspect.curvature_comb", &json!({"faces": [[6, 0, 15]], "count": 3})).unwrap();
        let fixed = s.execute("inspect.curvature_comb", &json!({"faces": [[6, 0, 15]], "count": 3, "scale": 12})).unwrap();
        assert!((tooth(&fixed) - 2.0).abs() < 1e-9, "12 × 1/6: {}", tooth(&fixed));
        let longer = s.execute("inspect.curvature_comb", &json!({"faces": [[6, 0, 15]], "count": 3, "length": 3})).unwrap();
        assert!((longer["scale"].as_f64().unwrap() - 3.0 * auto["scale"].as_f64().unwrap()).abs() < 1e-9);
        assert!((tooth(&longer) - 3.0 * tooth(&auto)).abs() < 1e-9);
        for bad in [json!(0), json!(-1), json!(1000), json!("2")] {
            assert!(s.execute("inspect.curvature_comb", &json!({"faces": [[6, 0, 15]], "length": bad})).is_err(), "{bad}");
        }
    }

    #[test]
    fn center_of_mass_reads_the_same_with_or_without_a_full_measure() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"corner": [1, 2, 3], "length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        // Volume and centre alone, nothing measured before.
        let first = s.execute("inspect.center_of_mass", &json!({"bodies": ["Block"]})).unwrap();
        // By hand: the corner plus half of each side, and 10 × 20 × 30.
        for (k, want) in [6.0, 12.0, 18.0].into_iter().enumerate() {
            assert!((first["center"][k].as_f64().unwrap() - want).abs() < 1e-9, "{k}: {first}");
        }
        assert!((first["volume"].as_f64().unwrap() - 6000.0).abs() < 1e-9, "{first}");
        // After a full measure (with the topology counts) the centre reads that measure back: the
        // same numbers, bit for bit.
        s.execute("inspect.measure", &json!({"bodies": ["Block"]})).unwrap();
        let again = s.execute("inspect.center_of_mass", &json!({"bodies": ["Block"]})).unwrap();
        assert_eq!(first, again);
    }

    #[test]
    fn minimum_radius_and_center_of_mass() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let e = s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [10, 0], "minor_radius": 4})).unwrap()["curves"][0].clone();
        // An ellipse's tightest bend is at the major axis ends: b²/a.
        let r = s.execute("inspect.minimum_radius", &json!({"curves": [e]})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 1.6).abs() < 1e-3, "{r}");
        assert!((r["at"][0].as_f64().unwrap().abs() - 10.0).abs() < 0.1, "{r}");
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.cylinder", &json!({"base": [50, 0, 0], "radius": 8, "height": 10})).unwrap();
        // The cylinder's side face: radius 8 (the mesh estimate is close).
        let r = s.execute("inspect.minimum_radius", &json!({"faces": [[58, 0, 5]]})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 8.0).abs() < 0.4, "{r}");
        let r = s.execute("inspect.minimum_radius", &json!({})).unwrap();
        assert!((r["min_radius"].as_f64().unwrap() - 8.0).abs() < 0.4, "{r}");
        // Centre of mass: a box beside the cylinder.
        s.execute("solid.box", &json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
        let (vb, vc) = (1000.0, std::f64::consts::PI * 640.0);
        let want = (5.0 * vb + 50.0 * vc) / (vb + vc);
        // From the exact faces, not the display mesh, whose chords cut the cylinder short.
        assert!((r["center"][0].as_f64().unwrap() - want).abs() < 1e-6 * want, "{r}");
        assert!((r["center"][2].as_f64().unwrap() - 5.0).abs() < 1e-9, "{r}");
        assert!((r["bodies"][0]["volume"].as_f64().unwrap() - vc).abs() < 1e-6 * vc, "{r}");
        assert!((r["volume"].as_f64().unwrap() - (vb + vc)).abs() < 1e-6 * (vb + vc), "{r}");
        assert!(s.execute("inspect.center_of_mass", &json!({"bodies": ["nope"]})).is_err());
        // Isocurves on the cylinder's side: rings around it and lines along it.
        let r = s.execute("inspect.isocurve", &json!({"faces": [[58, 0, 5]], "count": 4})).unwrap();
        let curves = r["curves"].as_array().unwrap();
        let ring =
            |c: &Value| c.as_array().unwrap().iter().all(|q| ((q[0].as_f64().unwrap() - 50.0).det_hypot(q[1].as_f64().unwrap()) - 8.0).abs() < 1e-6);
        assert!(curves.len() >= 8, "{}", curves.len());
        assert!(curves.iter().all(ring), "every curve lies on the cylinder");
        let flat = |c: &Value| {
            let z: Vec<f64> = c.as_array().unwrap().iter().map(|q| q[2].as_f64().unwrap()).collect();
            z.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - z.iter().cloned().fold(f64::INFINITY, f64::min) < 1e-6
        };
        assert!(curves.iter().filter(|c| flat(c)).count() >= 4, "rings at constant height");
        assert!(s.execute("inspect.isocurve", &json!({"faces": []})).is_err());
    }

    /// Points of a reply's `curves`.
    fn curve_points(r: &Value) -> Vec<Vec<[f64; 3]>> {
        r["curves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_array().unwrap().iter().map(|q| [0, 1, 2].map(|k| q[k].as_f64().unwrap())).collect())
            .collect()
    }

    /// Isocurve Analysis draws a face's exact isoparametric curves, `count` each way, cut to its
    /// trims: on a cylinder's side they lie on the cylinder and the lines along it stop where they
    /// meet a hole through it; the view state keeps the face, and hostile counts are refused.
    #[test]
    fn isocurves_are_exact_and_stop_at_a_hole() {
        let mut s = Session::default();
        s.execute("solid.cylinder", &json!({"radius": 10, "height": 40})).unwrap();
        // Untrimmed but for its ends: `count` curves each way, each one piece.
        let r = s.execute("inspect.isocurve", &json!({"faces": [[10, 0, 20]], "count": 5})).unwrap();
        let face = &r["faces"][0];
        assert_eq!((face["u_curves"].as_u64(), face["v_curves"].as_u64()), (Some(5), Some(5)), "{face}");
        assert_eq!(s.isocurves.len(), 1);
        assert_eq!(s.isocurve_lines(solidcraft_doc::display_quality::current()).iter().map(|l| l.len()).sum::<usize>(), 10);
        // A hole of radius 3 through it along X, at half height.
        s.execute("solid.cylinder", &json!({"radius": 3, "height": 30, "base": [-15, 0, 20], "axis": "X", "operation": "cut"})).unwrap();
        let r = s.execute("inspect.isocurve", &json!({"faces": [[0, 10, 20]], "count": 9})).unwrap();
        let curves = curve_points(&r);
        assert!(!curves.is_empty(), "{r}");
        let from_hole = |q: &[f64; 3]| q[1].det_hypot(q[2] - 20.0) - 3.0;
        for c in &curves {
            for q in c {
                assert!((q[0].det_hypot(q[1]) - 10.0).abs() < 1e-6, "on the cylinder: {q:?}");
                assert!(from_hole(q) > -1e-3, "not in the hole: {q:?}");
                assert!((-1e-6..=40.0 + 1e-6).contains(&q[2]), "within its ends: {q:?}");
            }
        }
        // The lines along the axis that cross the hole stop at its rim: their ends there lie on
        // the hole's edge.
        let mut at_rim = 0;
        for c in &curves {
            for q in [c.first().unwrap(), c.last().unwrap()] {
                if q[2] > 1e-3 && q[2] < 40.0 - 1e-3 && from_hole(q) < 0.5 {
                    assert!(from_hole(q).abs() < 1e-3, "an end on the hole's edge: {q:?} is {} from it", from_hole(q));
                    at_rim += 1;
                }
            }
        }
        assert!(at_rim >= 4, "the lines crossing the hole stop at it ({at_rim} ends there)");
        // Picking the face again replaces it; `add` keeps the others; `clear` ends it.
        s.execute("inspect.isocurve", &json!({"faces": [[0, -10, 5]], "count": 3, "add": true})).unwrap();
        let shown = s.isocurves.len();
        s.execute("inspect.isocurve", &json!({"faces": [[0, -10, 5]], "count": 4, "add": true})).unwrap();
        assert_eq!(s.isocurves.len(), shown, "the same face again replaces its curves");
        assert_eq!(s.isocurves.last().map(|k| k.count), Some(4));
        let before = s.doc.clone();
        s.execute("inspect.isocurve", &json!({"clear": true})).unwrap();
        assert!(s.isocurves.is_empty() && s.isocurve_lines(solidcraft_doc::display_quality::current()).is_empty());
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc), "view state only: the design is untouched");
        // Hostile counts and picks.
        for count in [json!(0), json!(-3), json!(2.5), json!(101), json!(1e300), json!("8"), json!([4])] {
            assert!(s.execute("inspect.isocurve", &json!({"faces": [[0, 10, 20]], "count": count})).is_err(), "count {count}");
        }
        assert!(s.execute("inspect.isocurve", &json!({"faces": [[500, 0, 0]]})).is_err(), "no face there");
        assert!(s.execute("inspect.isocurve", &json!({"faces": [["x", 0, 0]]})).is_err());
        assert!(s.execute("inspect.isocurve", &json!({"faces": vec![[0, 10, 20]; 101]})).is_err());
        assert!(s.isocurves.is_empty(), "a refused call shows nothing");
    }

    /// A sphere's face is closed by its seam and poles: its curves are the circles round it and
    /// the meridians, each meridian from pole to pole.
    #[test]
    fn isocurves_of_a_sphere_meet_at_its_poles() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"radius": 10})).unwrap();
        let r = s.execute("inspect.isocurve", &json!({"faces": [[10, 0, 0]], "count": 5})).unwrap();
        let face = &r["faces"][0];
        assert_eq!((face["u_curves"].as_u64(), face["v_curves"].as_u64()), (Some(5), Some(5)), "{face}");
        let curves = curve_points(&r);
        let len = |q: &[f64; 3]| q[0].det_hypot(q[1]).det_hypot(q[2]);
        assert!(curves.iter().flatten().all(|q| (len(q) - 10.0).abs() < 1e-6), "on the sphere");
        let pole = |q: &[f64; 3]| q[0].det_hypot(q[1]) < 1e-6 && (q[2].abs() - 10.0).abs() < 1e-6;
        let meridians = curves.iter().filter(|c| pole(c.first().unwrap()) && pole(c.last().unwrap())).count();
        assert_eq!(meridians, 5, "the meridians run from pole to pole");
    }

    /// On a trimmed B-spline face (a spline profile's extruded side, with a hole through it: an
    /// inner loop) the isocurves are the surface's own rows and columns and stay inside the face's
    /// loops.
    #[test]
    fn isocurves_of_a_trimmed_spline_face_stay_inside_it() {
        let mut s = Session::default();
        s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0], [20, 8], [40, 0]]})).unwrap();
        s.execute("sketch.line", &json!({"points": [[40, 0], [0, 0]]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 30})).unwrap();
        s.execute("solid.cylinder", &json!({"radius": 3, "height": 30, "base": [28, -10, 15], "axis": "Y", "operation": "cut"})).unwrap();
        let r = s.execute("inspect.isocurve", &json!({"faces": [[28, 6.7, 5]], "count": 12})).unwrap();
        let face = &r["faces"][0];
        assert!(face["u_curves"].as_u64().unwrap() >= 12 && face["v_curves"].as_u64().unwrap() >= 12, "{face}");
        let st = s.model.state();
        let body = &st.bodies[0];
        let mesh = body.mesh();
        let tol = body.display_tol();
        let spline = face["face"].as_u64().unwrap() as u32;
        for c in curve_points(&r) {
            for q in &c {
                let p = cad_values::Vec3::new(q[0], q[1], q[2]);
                // On that face (within the display mesh's sag), within its extent, clear of the hole.
                let d = mesh
                    .triangles
                    .iter()
                    .zip(&mesh.tri_face)
                    .filter(|(_, f)| **f == spline)
                    .filter_map(|(t, _)| mesh.tri(t))
                    .map(|[a, b, c]| super::closest_on_triangle(p, a, b, c).dist(p))
                    .fold(f64::INFINITY, f64::min);
                assert!(d < 2.0 * tol, "on the spline face: {q:?} is {d} from it");
                assert!((-1e-6..=30.0 + 1e-6).contains(&q[2]) && q[1] > -1e-6, "{q:?}");
                assert!((q[0] - 28.0).det_hypot(q[2] - 15.0) > 3.0 - 1e-3, "not in the hole: {q:?}");
            }
        }
    }

    /// #5246: the centre of mass of an assembly is the world's, like Measure's and Properties':
    /// a moved occurrence where it is, a copy counted and found by its world name.
    #[test]
    fn center_of_mass_measures_occurrences_where_they_are_placed() {
        let mut s = Session::default();
        for (c, p) in [
            ("solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "Plate"})),
            ("component.create", json!({"name": "Fixture"})),
            ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "body_name": "Block"})),
            ("component.activate", json!({"component": "root"})),
            // The first part is grounded when it is made; this one is moved.
            ("occurrence.ground", json!({"occurrence": "Fixture:1", "grounded": false})),
            ("occurrence.move", json!({"occurrence": "Fixture:1", "translate": [0, 0, 100], "space": "world"})),
        ] {
            s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        let at = |r: &Value, k: usize| r["center"][k].as_f64().unwrap();
        let r = s.execute("inspect.center_of_mass", &json!({"bodies": ["Block"]})).unwrap();
        assert!((at(&r, 0) - 205.0).abs() < 1e-6 && (at(&r, 2) - 105.0).abs() < 1e-6, "{r}");
        s.execute("occurrence.copy", &json!({"component": "Fixture", "translate": [0, 300, 0]})).unwrap();
        let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
        assert_eq!(r["bodies"].as_array().unwrap().len(), 3, "{r}");
        assert!((r["volume"].as_f64().unwrap() - 102_000.0).abs() < 1e-6, "{r}");
        // The same as Properties' mass centre: every body has the same density here.
        let props = s.execute("component.properties", &json!({"component": "root"})).unwrap();
        for k in 0..3 {
            let want = props["total"]["center_of_mass"][k].as_f64().unwrap();
            assert!((at(&r, k) - want).abs() < 1e-9, "{k}: {r} vs {props}");
        }
        let copy = r["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["body"] != "Plate" && b["body"] != "Block")
            .expect("the copy, by its world name")["body"]
            .clone();
        let r = s.execute("inspect.center_of_mass", &json!({"bodies": [copy]})).unwrap();
        assert!((at(&r, 1) - 305.0).abs() < 1e-6, "{r}");
    }

    /// Multi-body `inspect.center_of_mass` weights each body by its assigned material density
    /// (matching `component.properties`), including placed occurrence copies.
    #[test]
    fn center_of_mass_weights_bodies_by_material_density() {
        let mut s = Session::default();
        for (c, p) in [
            ("material.create", json!({"name": "Light", "density_g_cm3": 2.0})),
            ("material.create", json!({"name": "Heavy", "density_g_cm3": 8.0})),
            ("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "LightBox"})),
            ("solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "HeavyBox"})),
            ("material.assign", json!({"bodies": ["LightBox"], "material": "Light"})),
            ("material.assign", json!({"bodies": ["HeavyBox"], "material": "Heavy"})),
        ] {
            s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        let at = |r: &Value, k: usize| r["center"][k].as_f64().unwrap();
        let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
        // Equal volumes at x=5 (rho=2) and x=105 (rho=8) => mass-weighted x = (5*2 + 105*8) / 10 = 85.
        assert!((at(&r, 0) - 85.0).abs() < 1e-6, "expected mass-weighted x=85, got {r}");
        assert!((at(&r, 1) - 5.0).abs() < 1e-6 && (at(&r, 2) - 5.0).abs() < 1e-6, "{r}");
        let props = s.execute("component.properties", &json!({"component": "root"})).unwrap();
        for k in 0..3 {
            let want = props["total"]["center_of_mass"][k].as_f64().unwrap();
            assert!((at(&r, k) - want).abs() < 1e-9, "{k}: {r} vs {props}");
        }

        // A placed copy inherits its definition body's material density too.
        for (c, p) in [
            ("component.create", json!({"name": "Weight"})),
            ("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Slug"})),
            ("material.assign", json!({"bodies": ["Slug"], "material": "Heavy"})),
            ("component.activate", json!({"component": "root"})),
            ("occurrence.copy", json!({"component": "Weight", "translate": [0, 100, 0]})),
        ] {
            s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
        let props = s.execute("component.properties", &json!({"component": "root"})).unwrap();
        for k in 0..3 {
            let want = props["total"]["center_of_mass"][k].as_f64().unwrap();
            assert!((at(&r, k) - want).abs() < 1e-9, "with copy dim {k}: {r} vs {props}");
        }
    }

    /// A material's density may be any number above 0, so the weights of a centre of mass must not
    /// vanish with it: a body of density 1e-310 or 5e-324 g/cm³ has its own centre, not the origin
    /// (its mass, 6.4e-309 g and 3e-322 g here, is below what the sum used to tell from zero).
    #[test]
    fn center_of_mass_of_bodies_of_a_tiny_density_is_where_they_are() {
        for density in [1e-290, 1e-310, 5e-324] {
            let mut s = Session::default();
            s.execute("material.create", &json!({"name": "Tiny", "density_g_cm3": density})).unwrap();
            s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 40, "width": 40, "height": 40, "body_name": "Cube"})).unwrap();
            s.execute("material.assign", &json!({"bodies": ["Cube"], "material": "Tiny"})).unwrap();
            let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
            for (k, want) in [120.0, 20.0, 20.0].into_iter().enumerate() {
                let got = r["center"][k].as_f64().unwrap();
                assert!((got - want).abs() < 1e-9, "density {density:e}, axis {k}: {r}");
            }
        }
        // Two bodies of such densities still weigh by them: 1 : 3 puts the centre at 3/4 of the way.
        let mut s = Session::default();
        for (c, p) in [
            ("material.create", json!({"name": "Thin", "density_g_cm3": 1e-310})),
            ("material.create", json!({"name": "Thick", "density_g_cm3": 3e-310})),
            ("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "ThinBox"})),
            ("solid.box", json!({"corner": [100, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "ThickBox"})),
            ("material.assign", json!({"bodies": ["ThinBox"], "material": "Thin"})),
            ("material.assign", json!({"bodies": ["ThickBox"], "material": "Thick"})),
        ] {
            s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        let r = s.execute("inspect.center_of_mass", &json!({})).unwrap();
        // (5 * 1 + 105 * 3) / 4 = 80.
        assert!((r["center"][0].as_f64().unwrap() - 80.0).abs() < 1e-9, "{r}");
        assert!((r["center"][1].as_f64().unwrap() - 5.0).abs() < 1e-9, "{r}");
    }
}
