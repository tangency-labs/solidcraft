//! Points for weld-on parts put at a bare place of a flat face: all of a face in one sketch on it, each with dimensions to the
//! plate's outer edges, so that the parts have something to follow ([`super::keep::follow`] takes a part along with its point).
//! Nothing of its own is saved: the points are known by their ids, the sketch by the points in it that parts stand on.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::about_line::off_line;
use cad_geom::affine::{direction_cosine, directions_parallel};
use cad_geom::point_layout::level;
use cad_geom::prelude::*;
use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::weld_on::Layout;
use solidcraft_doc::{Document, ModelBody, ModelState, SolvedSketch};
use solidcraft_sketch::{ConstraintKind, CurveKind, LinkSource, Sketch};

use super::{LeftOut, Seat};
use crate::cmd::{sketch, sketch_project, sketch_store};
use crate::params::bad;
use crate::{EngineError, Result, Session};

const PLACE: &str = "weld.part.place (Weld-on Parts)";
/// What a new sketch is called, with a number after it as every feature's name.
const NAME: &str = "Weld-on Parts";
/// The ids of the points made here start so, with a number after it.
const POINT: &str = "weldon";
/// Two places are the same within this, mm.
const TOUCH: f64 = 1e-3;
/// A place is a sketch's point within this, mm, as [`solidcraft_doc::weld_follow::sketch_point_went`] has it.
const SAME: f64 = 1e-6;
/// The dimensions of a clicked place are whole steps of this, mm, or in a design in inches of [`STEP_IN`] (AlexanderMech, 28 Dec 2026).
const STEP: f64 = 0.05;
const STEP_IN: f64 = 0.005;
/// Two edges run alike within this angle, 10 degrees: dimensions to both would hold no point.
const ALIKE: f64 = 0.175;
/// Two planes are parallel within this angle.
const PARALLEL: f64 = 1e-5;

const NO_SKETCH: &str = "No sketch can be drawn on this face: the part has no point there to follow.";
const NO_DIMENSIONS: &str = "The dimensions to the plate could not be solved: the points in the sketch have none.";

fn told(e: impl std::fmt::Display) -> EngineError {
    bad(PLACE, e.to_string())
}

/// The sketches of `state` but those the weld-on parts are themselves made from: these lie at the origin of their part, not in the design.
fn drawn<'a>(doc: &'a Document, state: &'a ModelState) -> impl Iterator<Item = &'a SolvedSketch> {
    state.sketches.iter().filter(|ss| doc.feature(ss.feature).is_some_and(|f| !doc.weld_parts.contains_key(&f.component))).map(|ss| &**ss)
}

/// What `sketch` asks for: `None` no points, `Some(None)` points in the sketch of each face, `Some(Some(id))` in that one.
///
/// # Errors
/// It names no sketch of the timeline.
pub(super) fn asked(s: &Session, p: &Value) -> Result<Option<Option<u64>>> {
    match p.get("sketch") {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(None)),
        Some(_) => {
            let id = sketch_store::target(s, p, PLACE)?;
            if s.doc.feature(id).is_none() {
                return Err(bad(PLACE, "`sketch` must be a sketch of the timeline"));
            }
            Ok(Some(Some(id)))
        }
    }
}

/// A place that gets a point: which click it is, the seat that stands there, if one does, and the place on the face.
struct Want {
    click: usize,
    seat: Option<usize>,
    at: Vec3,
}

/// Gives each bare place among the clicks `at` a point in the sketch of its face, in `into` where one is asked for; `at` and
/// `seats` are then where the sketches have them. A row, a grid and a circle have one point, the place they are set out from.
/// A place on a hole's rim, on a round face or at a sketch's point stays as it is. Tells of a face that takes no sketch
/// and of points left without dimensions.
///
/// # Errors
/// `into` does not lie on the face, and what the sketch commands refuse.
pub(super) fn points(
    s: &mut Session,
    into: Option<u64>,
    at: &mut [Vec3],
    seats: &mut [Seat],
    left_out: &[LeftOut],
    layout: Option<&Layout>,
) -> Result<Vec<String>> {
    let world = s.world_state()?;
    let state = s.model.state();
    let (mut put_in, mut refused, mut free) = (false, false, false);
    let mut made = Vec::new();
    for ((body, face), mut wants) in wants(&world, at, seats, left_out, layout)? {
        wants.retain(|want| !drawn(&s.doc, &state).any(|ss| has_point(ss, want.at)));
        let (Some(part), Some(first)) = (world.body(&body), wants.first().map(|want| want.at)) else { continue };
        let found = into.or_else(|| in_use(s, &state, part, face, first, at));
        let id = match found {
            Some(id) => id,
            None => match new_sketch(s, &body, face, first) {
                Ok(id) => {
                    made.push(id);
                    id
                }
                Err(_) => {
                    refused = true;
                    continue;
                }
            },
        };
        if s.model.state().sketch(id).is_none_or(|ss| !lies_on(ss, part, face, first)) {
            if into.is_some() {
                return Err(bad(PLACE, "`sketch` does not lie on the face the part is put on"));
            }
            // (a sketch off the face would lead the part away)
            s.doc_mut().delete_feature(id)?;
            s.refresh();
            refused = true;
            continue;
        }
        let places: Vec<Vec3> = wants.iter().map(|want| want.at).collect();
        let put = match draw(s, id, part, face, &places, true) {
            Ok(put) => put,
            Err(_) => {
                free = true;
                draw(s, id, part, face, &places, false)?
            }
        };
        for (want, to) in wants.iter().zip(put) {
            at[want.click] = to;
            if let Some(seat) = want.seat.and_then(|n| seats.get_mut(n)) {
                seat.beside += to - seat.at;
                seat.at = to;
            }
        }
        put_in = true;
    }
    if put_in {
        s.refresh();
    }
    // (the parts stand on its points: it is shown again by its eye)
    made.retain(|id| s.doc.feature(*id).is_some());
    s.visibility.hidden_sketches.extend(made);
    let notes = [(refused, NO_SKETCH), (free, NO_DIMENSIONS)];
    Ok(notes.into_iter().filter(|(so, _)| *so).map(|(_, note)| note.to_owned()).collect())
}

/// The clicks that need a point, by the body and the face they are on.
fn wants(
    world: &ModelState,
    at: &[Vec3],
    seats: &[Seat],
    left_out: &[LeftOut],
    layout: Option<&Layout>,
) -> Result<BTreeMap<(String, usize), Vec<Want>>> {
    // (a circle's middle has no part, nor has the first place of a row where it was left out)
    let empty = matches!(layout, Some(Layout::Circle(_))) || layout.is_some() && left_out.iter().any(|l| l.place == 1);
    let mut out: BTreeMap<(String, usize), Vec<Want>> = BTreeMap::new();
    for (click, q) in at.iter().enumerate() {
        // (all of a layout stand on one face)
        let near = if layout.is_some() { seats.first() } else { seats.iter().min_by(|a, b| a.at.dist(*q).total_cmp(&b.at.dist(*q))) };
        let Some(on) = near else { continue };
        let Some(at) = world.body(&on.body).map(|part| bare(part, on.face, *q)).transpose()?.flatten() else { continue };
        let seat = seats.iter().position(|seat| seat.at.dist(at) < TOUCH);
        // (a nut clicked beside its hole stands on the hole, and a place left out needs no point)
        if seat.is_some() || empty {
            out.entry((on.body.clone(), on.face)).or_default().push(Want { click, seat, at });
        }
    }
    Ok(out)
}

/// `q` laid on the flat face `face` of `part`; `None` off it, on its rim, and where the face is not flat.
fn bare(part: &ModelBody, face: usize, q: Vec3) -> Result<Option<Vec3>> {
    let body = &part.body;
    if body.is_mesh() {
        return Ok(None);
    }
    let (Some(n), Some(plane)) = (body.face_plane_normal(face).map_err(told)?, body.planar_face(face)) else { return Ok(None) };
    let up = Vec3::from(n.value);
    let p = q - up * level(plane.origin, up, q);
    if body.closest_to_point(&[face], &[], p.into()).map_err(told)?.is_none_or(|c| c.distance > TOUCH) {
        return Ok(None);
    }
    // (as near as the seat takes a click for the rim)
    let rim = body.rim_edges(&[face]).map_err(told)?;
    let edge = body.closest_to_point(&[], &rim, p.into()).map_err(told)?;
    Ok(edge.is_none_or(|c| c.distance > part.display_tol().max(TOUCH)).then_some(p))
}

/// Whether `ss` has a point at `p`, its origin not counted: a drawn or projected one, or one of a 3D curve.
fn has_point(ss: &SolvedSketch, p: Vec3) -> bool {
    let flat = ss.sketch.points.iter().any(|q| q.id != "origin" && ss.plane.to_world(q.pos).dist(p) <= SAME);
    flat || ss.sketch.wires.iter().any(|wire| {
        let points = if wire.fit.is_empty() && wire.pts.len() == 1 { &wire.pts } else { &wire.fit };
        wire.ink_diameter.is_none() && points.iter().any(|q| q.dist(p) <= SAME)
    })
}

/// Whether `ss` is drawn in the plane of the flat face `face` of `part`, on which `p` lies.
fn lies_on(ss: &SolvedSketch, part: &ModelBody, face: usize, p: Vec3) -> bool {
    let up = part.body.face_plane_normal(face).ok().flatten();
    up.is_some_and(|up| directions_parallel(ss.plane.normal().into(), up.value, PARALLEL)) && ss.plane.to_world(ss.plane.to_local(p)).dist(p) < TOUCH
}

/// The sketch in the plane of `face` of `part` that has a point on that face where a weld-on part stands, or where one of
/// `clicks` puts one now: the one made here before, or one of the user's.
fn in_use(s: &Session, state: &ModelState, part: &ModelBody, face: usize, p: Vec3, clicks: &[Vec3]) -> Option<u64> {
    let placed = s.doc.weld_parts.values().flat_map(|record| &record.at).map(|at| Vec3::from(*at));
    let on_face = |q: &Vec3| matches!(part.body.closest_to_point(&[face], &[], (*q).into()), Ok(Some(c)) if c.distance < TOUCH);
    let used: Vec<Vec3> = placed.chain(clicks.iter().copied()).filter(on_face).collect();
    let mut on = drawn(&s.doc, state).filter(|ss| lies_on(ss, part, face, p));
    on.find(|ss| used.iter().any(|q| has_point(ss, *q))).map(|ss| ss.feature)
}

/// A new sketch on `face` of `body`, in the design itself: the points of a sketch in a component that was moved are not where
/// the parts stand.
fn new_sketch(s: &mut Session, body: &str, face: usize, p: Vec3) -> Result<u64> {
    let active = (std::mem::replace(&mut s.active_component, 0), s.active_occurrence_path.take());
    let plane = json!({"face": <[f64; 3]>::from(p), "body": body, "index": face});
    let name = s.doc.unique_name(NAME);
    let made = s.execute("sketch.create", &json!({"plane": plane, "name": name, "project_edges": false}));
    let made = made.and_then(|made| {
        s.execute("sketch.finish", &json!({}))?;
        made["sketch"].as_u64().ok_or_else(|| bad(PLACE, "the sketch has no id"))
    });
    (s.active_component, s.active_occurrence_path) = active;
    made
}

/// Adds a point at each of `places` to sketch `id`, which lies on `face` of `part`, solved once for all of them; gives where
/// it has them. `held`: with their dimensions.
fn draw(s: &mut Session, id: u64, part: &ModelBody, face: usize, places: &[Vec3], held: bool) -> Result<Vec<Vec3>> {
    let state = s.model.state();
    let ss = state.sketch(id).ok_or_else(|| bad(PLACE, "the sketch is not there"))?;
    let plane = ss.plane;
    let border = if held { border(part, face) } else { Vec::new() };
    let holds: Vec<Hold> = places.iter().map(|p| Hold::of(part, &border, *p)).collect();

    // the edges measured to: those the sketch has already, the others projected into it
    let edges: BTreeSet<usize> = holds.iter().flat_map(|hold| hold.lines.iter().copied().chain(hold.round)).collect();
    let mut curves: BTreeMap<usize, String> = BTreeMap::new();
    let (mut new, mut entities) = (Vec::new(), Vec::new());
    for e in edges {
        if let Some(curve) = linked(ss, part, e) {
            curves.insert(e, curve);
        } else if let Some(middle) = along(part, e, 2).get(1) {
            new.push(e);
            entities.push(json!({"edge": <[f64; 3]>::from(*middle), "body": part.name}));
        }
    }
    let projected = if new.is_empty() { None } else { sketch_project::dimension_operands(s, id, &entities) };
    if let Some((_, ids)) = &projected {
        curves.extend(new.into_iter().zip(ids.iter().cloned()));
    }

    let (ids, _) = sketch::edit(s, &json!({"sketch": id}), PLACE, true, |sk, doc| {
        if let Some((with, new)) = projected {
            *sk = with;
            // (to measure to, no outline to extrude)
            for curve in &new {
                if let Some(curve) = sk.curve_index(curve).and_then(|c| sk.curves.get_mut(c)) {
                    curve.construction = true;
                }
            }
        }
        let mut ids = Vec::with_capacity(places.len());
        for (p, hold) in places.iter().zip(&holds) {
            let point = sk.fresh(POINT)?;
            let i = sk.add_point(plane.to_local(*p), Some(&point))?;
            hold.dimension(sk, doc, i, &curves)?;
            ids.push(point);
        }
        Ok(ids)
    })?;
    let sk = sketch_store::read(&s.doc, id)?;
    let solved = ids.iter().map(|point| sk.point_index(point).and_then(|i| sk.point(i)).map(|p| plane.to_world(p)));
    solved.collect::<Option<_>>().ok_or_else(|| bad(PLACE, "the sketch has lost a point"))
}

/// `n` + 1 points along edge `e` of `part`, from its start to its end.
fn along(part: &ModelBody, e: usize, n: u32) -> Vec<Vec3> {
    let Some(curve) = part.body.edge_curve(e) else { return Vec::new() };
    let [from, to] = curve.interval();
    (0..=n).filter_map(|k| curve.point(from + (to - from) * f64::from(k) / f64::from(n))).collect()
}

/// The edges of the outer border of the flat face `face` of `part`: its loop with the widest box, for every hole lies inside it.
fn border(part: &ModelBody, face: usize) -> Vec<usize> {
    let loops = part.body.topology().face_edge_loops(face).unwrap_or_default();
    let mut loops: Vec<Vec<usize>> = loops.into_iter().map(|edges| edges.into_iter().map(|(e, _)| e as usize).collect()).collect();
    if loops.len() == 1 {
        return loops.remove(0);
    }
    let wide = |edges: &Vec<usize>| -> f64 {
        let mut span = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
        for p in edges.iter().flat_map(|&e| along(part, e, 16)) {
            for (span, v) in span.iter_mut().zip(<[f64; 3]>::from(p)) {
                *span = [span[0].min(v), span[1].max(v)];
            }
        }
        span.iter().map(|[low, high]| (high - low).max(0.0)).map(|side| side * side).sum()
    };
    loops.into_iter().max_by(|a, b| wide(a).total_cmp(&wide(b))).unwrap_or_default()
}

/// The linked curve of `ss` that edge `e` of `part` is projected to, where it has one.
fn linked(ss: &SolvedSketch, part: &ModelBody, e: usize) -> Option<String> {
    // (a projection's last digits)
    const NEAR: f64 = 1e-5;
    let (line, circle) = (part.body.edge_line(e), solidcraft_kernel::edge_circle(&part.body, e));
    let at = |i: usize| ss.sketch.point(i).map(|p| ss.plane.to_world(p));
    let near = |i: usize, p: Vec3| at(i).is_some_and(|q| q.dist(p) < NEAR);
    let round = |c: usize, r: f64| circle.as_ref().is_some_and(|circle| near(c, circle.center) && (r - circle.radius).abs() < NEAR);
    let same = |kind: &CurveKind| match kind {
        CurveKind::Line { a, b } => line.as_ref().is_some_and(|l| near(*a, l.start) && near(*b, l.end) || near(*a, l.end) && near(*b, l.start)),
        CurveKind::Circle { c, r } => round(*c, *r),
        CurveKind::Arc { c, a, .. } => at(*c).zip(at(*a)).is_some_and(|(c0, a0)| round(*c, c0.dist(a0))),
        _ => false,
    };
    ss.sketch.curves.iter().find(|curve| curve.link.is_some() && same(&curve.kind)).map(|curve| curve.id.clone())
}

/// The edges a point is dimensioned to: the two nearest straight ones that do not run alike; of a D or a slot its nearest
/// straight one and the round one, by its centre; of a round plate the round one alone. None on an outline of splines.
struct Hold {
    lines: Vec<usize>,
    round: Option<usize>,
}

impl Hold {
    fn of(part: &ModelBody, border: &[usize], p: Vec3) -> Self {
        let far = |e: usize| part.body.closest_to_point(&[], &[e], p.into()).ok().flatten().map_or(f64::INFINITY, |c| c.distance);
        let line = |&e: &usize| {
            let line = part.body.edge_line(e)?;
            // (in line with an edge there is nothing to measure)
            let off = cad_geom::vector::length(off_line(p, line.start, line.direction).into());
            (off > TOUCH).then(|| (far(e), e, line.direction))
        };
        let mut lines: Vec<(f64, usize, Vec3)> = border.iter().filter_map(line).collect();
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        let first = lines.first();
        let second = first.and_then(|first| lines.iter().find(|l| !directions_parallel(l.2.into(), first.2.into(), ALIKE)));
        let lines: Vec<usize> = first.into_iter().chain(second).map(|l| l.1).collect();
        // (the largest: the small ones round corners off)
        let rounds = border.iter().filter_map(|&e| Some((solidcraft_kernel::edge_circle(&part.body, e)?.radius, e)));
        let round = if lines.len() < 2 { rounds.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, e)| e) } else { None };
        Self { lines, round }
    }

    /// Dimensions point `i` of `sk` to `curves`, the edges' projections; one that could not be projected is left out.
    fn dimension(&self, sk: &mut Sketch, doc: &mut Document, i: usize, curves: &BTreeMap<usize, String>) -> Result<()> {
        let index = |sk: &Sketch, e: &usize| curves.get(e).and_then(|curve| sk.curve_index(curve));
        let mut way = None;
        for l in self.lines.iter().filter_map(|e| index(sk, e)).collect::<Vec<_>>() {
            let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|curve| curve.kind.clone()) else { continue };
            let (Some(a), Some(b), Some(p)) = (sk.point(a), sk.point(b), sk.point(i)) else { continue };
            let Some(run) = cad_geom::vector::unit(flat(b - a)) else { continue };
            let value = cad_geom::vector::length(off_line(flat(p).into(), flat(a).into(), run.into()).into());
            measured(sk, doc, ConstraintKind::PointLineDistance { p: i, l, value }, value)?;
            way = Some(run);
        }
        let centre = self.round.as_ref().and_then(|e| index(sk, e)).and_then(|c| match sk.curves.get(c)?.kind {
            CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. } => Some(c),
            _ => None,
        });
        centre.map_or(Ok(()), |c| from_centre(sk, doc, c, i, way))
    }
}

/// A vector of a sketch in its plane z = 0.
fn flat(v: Vec2) -> [f64; 3] {
    [v.x, v.y, 0.0]
}

/// Dimensions point `i` from the centre `c`: across and up, or only along `way`, the line it is dimensioned to already.
fn from_centre(sk: &mut Sketch, doc: &mut Document, c: usize, i: usize, way: Option<[f64; 3]>) -> Result<()> {
    const LEVEL: f64 = 1e-9;
    let (Some(from), Some(to)) = (sk.point(c), sk.point(i)) else { return Ok(()) };
    let by = to - from;
    let (across, up) = way.map_or((true, true), |[x, y, _]| (y.abs() < LEVEL, x.abs() < LEVEL));
    if across && by.x.abs() <= SAME {
        sk.add_constraint(ConstraintKind::VerticalPoints { p: c, q: i }, None)?;
    } else if across {
        measured(sk, doc, ConstraintKind::DistanceX { p: c, q: i, value: by.x.abs() }, by.x.abs())?;
    }
    if up && by.y.abs() <= SAME {
        sk.add_constraint(ConstraintKind::HorizontalPoints { p: c, q: i }, None)?;
    } else if up {
        measured(sk, doc, ConstraintKind::DistanceY { p: c, q: i, value: by.y.abs() }, by.y.abs())?;
    }
    // (an edge that runs askew: the straight distance, which holds nothing right over the centre)
    let value = from.dist(to);
    if !across && !up && way.and_then(|way| direction_cosine(flat(by), way)).is_some_and(|cos| cos.abs() > 0.1) {
        measured(sk, doc, ConstraintKind::Distance { p: c, q: i, value }, value)?;
    }
    Ok(())
}

/// The distance `value`, mm, of a clicked weld-on part in whole steps of a design in `units`; one under half a step stays.
pub fn weld_part_step(units: &str, value: f64) -> f64 {
    let inches = matches!(units, "in" | "ft");
    let (unit, step) = if inches { (25.4, STEP_IN) } else { (1.0, STEP) };
    // (by the steps in one unit, a whole number: 23 x 0.05 would be 1.1500000000000001)
    let per = (1.0 / step).round();
    let round = (value / unit * per).round() / per * unit;
    if round > 0.0 { round } else { value }
}

/// Adds the dimension `kind` with a parameter of its own at `value` in whole steps, as the Dimension tool does without a typed value.
fn measured(sk: &mut Sketch, doc: &mut Document, mut kind: ConstraintKind, value: f64) -> Result<()> {
    let value = weld_part_step(&doc.units, value);
    if let ConstraintKind::PointLineDistance { value: v, .. }
    | ConstraintKind::DistanceX { value: v, .. }
    | ConstraintKind::DistanceY { value: v, .. }
    | ConstraintKind::Distance { value: v, .. } = &mut kind
    {
        *v = value;
    }
    let (unit, expression) = doc.design_length(value);
    let name = doc.new_model_param(&expression, &unit)?;
    sk.add_constraint(kind, Some(name))?;
    Ok(())
}

/// A point made here, and where its sketch has it.
pub(super) struct Drawn {
    sketch: u64,
    point: String,
    pub at: Vec3,
}

/// The points made here that stand at `places`.
pub(super) fn drawn_at(state: &ModelState, places: &[[f64; 3]]) -> Vec<Drawn> {
    let own = state.sketches.iter().flat_map(|ss| {
        let own = ss.sketch.points.iter().filter(|p| p.link.is_none() && p.id.starts_with(POINT));
        own.map(move |p| Drawn { sketch: ss.feature, point: p.id.clone(), at: ss.plane.to_world(p.pos) })
    });
    own.filter(|drawn| places.iter().any(|at| drawn.at.dist(Vec3::from(*at)) < TOUCH)).collect()
}

/// Takes the points `gone`, whose parts are deleted, out of their sketches, but for those something else uses, and a sketch
/// that has nothing drawn in it any more out of the design.
///
/// # Errors
/// What `sketch.delete` refuses.
pub(super) fn take_out(s: &mut Session, gone: Vec<Drawn>) -> Result<()> {
    // (a sketch that is open is the user's to change)
    if s.active_sketch.is_some() {
        return Ok(());
    }
    let mut by_sketch: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for drawn in gone {
        by_sketch.entry(drawn.sketch).or_default().push(drawn.point);
    }
    for (id, mut points) in by_sketch {
        // (a feature built from the sketch may read all of its points)
        if s.doc.feature(id).is_none() || s.doc.features.iter().any(|f| f.id != id && f.kind.input_sketches().contains(&id)) {
            continue;
        }
        let sk = sketch_store::read(&s.doc, id)?;
        points.retain(|point| !used(&s.doc, id, sk, point));
        if points.is_empty() {
            continue;
        }
        let drawn = sk.points.iter().any(|p| p.link.is_none() && p.id != "origin" && !points.contains(&p.id))
            || sk.curves.iter().any(|curve| curve.link.is_none())
            || sk.wires.iter().any(|wire| wire.link.is_none())
            || sk.links.iter().any(|link| !matches!(link.source, LinkSource::Edge { .. }));
        if drawn {
            sketch::sketch_delete(s, &json!({"sketch": id, "entities": points}))?;
        } else {
            let doc = s.doc_mut();
            doc.delete_feature(id)?;
            doc.prune_model_params();
        }
    }
    Ok(())
}

/// Whether something of the user's uses `point` of the sketch `sk`, feature `id`: a curve or a constraint in the sketch, or a
/// feature, a weld or a joint that names it.
fn used(doc: &Document, id: u64, sk: &Sketch, point: &str) -> bool {
    let Some(i) = sk.point_index(point) else { return true };
    let own_point = |q: &usize| *q != i && sk.points.get(*q).is_some_and(|p| p.link.is_none());
    let own_curve = |c: &usize| sk.curves.get(*c).is_some_and(|curve| curve.link.is_none());
    let mut held = sk.constraints.iter().map(|c| c.kind.indices()).filter(|(points, _)| points.contains(&i));
    if sk.curves.iter().any(|curve| curve.kind.point_ids().contains(&i))
        || held.any(|(points, curves)| points.iter().any(own_point) || curves.iter().any(own_curve))
    {
        return true;
    }
    // (by its id wherever it is saved: another sketch's point of that id only keeps this one)
    let quoted = format!("\"{point}\"");
    let names = |text: serde_json::Result<String>| text.is_ok_and(|text| text.contains(&quoted));
    doc.features.iter().any(|f| f.id != id && names(serde_json::to_string(&f.kind)))
        || names(serde_json::to_string(&doc.welds))
        || names(serde_json::to_string(&doc.assembly.joints))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    /// A plate w x 100 x 8 from [0, 0], its top at z = 0; `w` is a parameter, 200 mm.
    fn plate() -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "200 mm", "unit": "mm"}));
        let plate = json!({"length": "w", "width": 100, "height": 8, "corner": [0, 0, -8], "operation": "new", "body_name": "Plate"});
        run(&mut s, "solid.box", plate);
        s
    }

    /// A round plate of 100, or with `flat` a D whose flat edge lies at y = -30, its middle at [0, 0], its top at z = 0.
    fn round(flat: bool) -> Session {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "r", "expression": "50 mm", "unit": "mm"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -8], "radius": "r", "height": 8, "operation": "new", "body_name": "Plate"}));
        if flat {
            run(&mut s, "solid.box", json!({"length": 200, "width": 40, "height": 20, "corner": [-100, -70, -14], "operation": "cut"}));
        }
        s
    }

    /// A stud at each of `at`, the foot of an M6 7.5 wide, with points.
    fn place(s: &mut Session, size: &str, at: &[[f64; 3]]) -> Value {
        run(s, "weld.part.place", json!({"kind": "stud_pt", "size": size, "length": 20, "at": at, "sketch": true}))
    }

    /// The names of the sketches, each with how many points made here it has.
    fn sketches(s: &Session) -> Vec<(String, usize)> {
        let own = |ss: &SolvedSketch| ss.sketch.points.iter().filter(|p| p.id.starts_with(POINT)).count();
        drawn(&s.doc, &s.model.state()).map(|ss| (ss.name.clone(), own(ss))).collect()
    }

    /// Where the feet of the part `made` stand, by x and then y.
    fn feet(s: &Session, made: &Value) -> Vec<[f64; 3]> {
        let mut feet: Vec<[f64; 3]> = super::super::keep::origins(s, made["component"].as_u64().unwrap()).into_iter().map(Into::into).collect();
        feet.sort_by(|a, b| a.partial_cmp(b).unwrap());
        feet
    }

    fn at(found: &[[f64; 3]], want: &[[f64; 3]]) -> bool {
        found.len() == want.len() && found.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    /// How many degrees of freedom sketch `n` has left, and how many dimensions it has.
    fn held(s: &Session, n: usize) -> (usize, usize) {
        let state = s.model.state();
        let ss = drawn(&s.doc, &state).nth(n).unwrap();
        (ss.report.dof, ss.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).count())
    }

    /// 100 places of two sizes in five goes: one sketch with 100 points, each held by two dimensions, its two projected edges
    /// not one for each go. Placing solves it once, beside what the part's own sketch takes. A place on another face makes the second sketch.
    #[test]
    fn weld_on_a_hundred_places_share_one_sketch() {
        let mut s = plate();
        for go in 0..5_u32 {
            let places: Vec<[f64; 3]> = (0..20).map(|n| [6.5 + 9.8 * f64::from(n), 6.5 + 9.8 * f64::from(go), 0.0]).collect();
            let undo = s.undo.len();
            let made = place(&mut s, if go % 2 == 0 { "M5" } else { "M6" }, &places);
            assert_eq!((made["left_out"].clone(), s.undo.len()), (json!([]), undo + 1), "{go}");
        }
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 100)]);
        assert_eq!(held(&s, 0), (0, 200));
        // (the left, the right and the front one)
        assert!(s.model.state().sketches[0].sketch.links.len() <= 4);
        sketch::solve_counts::take();
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[30, 80, 0]]}));
        let own = sketch::solve_counts::take().0;
        place(&mut s, "M6", &[[8.0, 80.0, 0.0]]);
        assert_eq!(sketch::solve_counts::take().0, own + 1);
        place(&mut s, "M6", &[[8.0, 50.0, -8.0]]);
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 101), ("Weld-on Parts2".to_owned(), 1)]);
    }

    /// The plate made wider: the stud 30 from its right edge and the row set out from 20 off it go along, those at the left
    /// edge stay. Undo brings all back.
    #[test]
    fn weld_on_points_follow_a_wider_plate() {
        let mut s = plate();
        let two = place(&mut s, "M6", &[[30.0, 20.0, 0.0], [170.0, 20.0, 0.0]]);
        let row = json!({"row": {"count": 2, "pitch": 30, "along": [0, 1, 0]}});
        let row = json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[180, 40, 0]], "layout": row, "sketch": true});
        let row = run(&mut s, "weld.part.place", row);
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 3)]);
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "260 mm"}));
        assert!(at(&feet(&s, &two), &[[30.0, 20.0, 0.0], [230.0, 20.0, 0.0]]), "{:?}", feet(&s, &two));
        assert!(at(&feet(&s, &row), &[[240.0, 40.0, 0.0], [240.0, 70.0, 0.0]]), "{:?}", feet(&s, &row));
        run(&mut s, "edit.undo", json!({}));
        assert!(at(&feet(&s, &two), &[[30.0, 20.0, 0.0], [170.0, 20.0, 0.0]]));
    }

    /// On a round plate a point is held from the centre, one right over it too, and stays as the plate grows; on a D from the flat edge and the
    /// centre of the arc.
    #[test]
    fn weld_on_points_on_a_round_and_a_d_shaped_plate() {
        for (flat, dimensions) in [(false, 3), (true, 3)] {
            let mut s = round(flat);
            let made = place(&mut s, "M6", &[[0.0, 20.0, 0.0], [25.0, -10.0, 0.0]]);
            assert_eq!(held(&s, 0), (0, dimensions), "{flat}");
            run(&mut s, "parameters.change", json!({"name": "r", "expression": "60 mm"}));
            assert!(at(&feet(&s, &made), &[[0.0, 20.0, 0.0], [25.0, -10.0, 0.0]]), "{flat}: {:?}", feet(&s, &made));
        }
    }

    /// The dimension of a point changed takes its part and the weld along, and no other.
    #[test]
    fn weld_on_a_moved_point_takes_its_part_along() {
        let mut s = plate();
        let two = place(&mut s, "M6", &[[30.0, 20.0, 0.0], [165.0, 60.0, 0.0]]);
        let name = s.doc.params.iter().find(|p| p.expr == "30 mm").unwrap().name.clone();
        run(&mut s, "parameters.change", json!({"name": name, "expression": "45 mm"}));
        assert!(at(&feet(&s, &two), &[[45.0, 20.0, 0.0], [165.0, 60.0, 0.0]]), "{:?}", feet(&s, &two));
        let (now, gone) = s.weld_to_edit(s.doc.welds[0].id).unwrap();
        let near = |x: f64, y: f64| now.picks["ring"].iter().any(|p| p.edge.is_some_and(|e| cad_geom::det::hypot(e[0] - x, e[1] - y) < 4.0));
        assert!(gone.is_empty() && near(45.0, 20.0) && near(165.0, 60.0));
    }

    /// One of two studs deleted takes its point, the last one the sketch and its dimensions; undo brings them back. A point the user has drawn a
    /// line from stays.
    #[test]
    fn weld_on_a_deleted_part_takes_its_point() {
        let mut s = plate();
        let params = s.doc.params.len();
        let one = place(&mut s, "M6", &[[30.0, 20.0, 0.0], [60.0, 20.0, 0.0]]);
        let two = place(&mut s, "M5", &[[90.0, 20.0, 0.0]]);
        run(&mut s, "selection.delete", json!({"occurrences": [one["occurrences"][0].to_string()]}));
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 2)]);
        run(&mut s, "component.delete", json!({"component": one["component"]}));
        run(&mut s, "component.delete", json!({"component": two["component"]}));
        assert!(sketches(&s).is_empty() && s.doc.params.len() == params);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 1)]);
        let (sketch, point) = {
            let ss = &s.model.state().sketches[0];
            (ss.feature, ss.sketch.points.iter().find(|p| p.id.starts_with(POINT)).unwrap().id.clone())
        };
        run(&mut s, "sketch.edit", json!({"sketch": sketch}));
        run(&mut s, "sketch.line", json!({"points": [point, [120, 60]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.delete", json!({"component": two["component"]}));
        assert_eq!(sketches(&s), [("Weld-on Parts1".to_owned(), 1)]);
    }

    /// The user's own sketch on the face, with a circle in it: a stud at its point makes no sketch and no point, a click beside
    /// it goes into that sketch, and the user's point stays when its stud is deleted.
    #[test]
    fn weld_on_points_go_into_the_user_s_sketch() {
        let mut s = plate();
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Mine"}))["sketch"].clone();
        run(&mut s, "sketch.circle.center", json!({"center": [100, 50], "radius": 10}));
        run(&mut s, "sketch.point", json!({"point": [30, 20], "id": "one"}));
        run(&mut s, "sketch.finish", json!({}));
        let one = place(&mut s, "M6", &[[30.0, 20.0, 0.0]]);
        assert_eq!(sketches(&s), [("Mine".to_owned(), 0)]);
        place(&mut s, "M5", &[[60.0, 20.0, 0.0]]);
        assert_eq!(sketches(&s), [("Mine".to_owned(), 1)]);
        run(&mut s, "component.delete", json!({"component": one["component"]}));
        assert!(s.model.state().sketches[0].sketch.point_index("one").is_some());
        // by its name too, but not on another face
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[90, 20, 0]], "sketch": "Mine"}));
        let under = json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[90, 20, -8]], "sketch": sketch});
        assert!(s.execute("weld.part.place", &under).is_err());
        assert_eq!(sketches(&s), [("Mine".to_owned(), 2)]);
    }

    /// A folded sheet: studs on its base and on its upright flange have a sketch each, in the face as it stands folded, and stay where they were
    /// clicked.
    #[test]
    fn weld_on_points_on_a_folded_sheet() {
        let mut s = Session::default();
        run(&mut s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 100]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"edges": [[200, 50, 1]], "height": 40}));
        // the middle of the flange's outer side
        let flange = {
            let state = s.model.state();
            let body = &state.bodies[0];
            let upright = |f: &usize| body.body.face_plane_normal(*f).ok().flatten().is_some_and(|n| Vec3::from(n.value).x.abs() > 0.999);
            let middles = (0..body.body.face_count()).filter(upright).filter_map(|f| solidcraft_doc::face_anchor::face_centroid(body, &[f]));
            middles.filter(|p| p.z.abs() > 10.0).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap()
        };
        let base = [[50.0, 40.0, 2.0], [90.0, 40.0, 2.0]];
        let upright = [38.0, 60.0].map(|y| [flange.x, y, flange.z]);
        for (n, places) in [base, upright].into_iter().enumerate() {
            let made = place(&mut s, "M6", &places);
            assert!(!made["notes"].to_string().contains(NO_SKETCH), "{made}");
            assert_eq!((sketches(&s).last().unwrap().1, held(&s, n + 1).0), (2, 0), "{:?}", sketches(&s));
            let feet = feet(&s, &made);
            assert!(feet.len() == 2 && places.iter().all(|p| feet.iter().any(|foot| at(&[*foot], &[*p]))), "{feet:?}");
        }
        assert_eq!(sketches(&s).len(), 3);
    }

    /// A place from a script makes no sketch, nor does one on a hole's rim or on a tube.
    #[test]
    fn weld_on_other_places_make_no_sketch() {
        let mut s = plate();
        run(&mut s, "solid.cylinder", json!({"base": [100, 50, -9], "radius": 5.5, "height": 10, "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 300, 0], "radius": 50, "height": 100, "operation": "new", "body_name": "Bar"}));
        run(&mut s, "weld.part.place", json!({"kind": "stud_pt", "size": "M6", "length": 20, "at": [[30, 20, 0]]}));
        run(&mut s, "weld.part.place", json!({"kind": "nut_hexagon", "size": "M8", "at": [[105.5, 50, 0]], "sketch": true}));
        place(&mut s, "M6", &[[50.0, 300.0, 50.0]]);
        assert!(sketches(&s).is_empty(), "{:?}", sketches(&s));
    }
}
