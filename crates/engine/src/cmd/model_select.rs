//! Select (`model.select`, RFC #32260 PR 2): one face and edge query that every host shares (MCP,
//! the CLI, the Python and TypeScript clients, scripts). It finds faces or edges by the geometry
//! they lie on, which way they face or run, how far they reach along a direction, the feature that
//! made them, their area or length and the faces they touch, on one state of the design read once,
//! and returns their persistent names and pick points. `mode: one` returns exactly one match or
//! refuses, naming every candidate with what tells them apart; it never picks the first.
//!
//! The rows are `model.faces`' and `model.edges`' own ([`super::inspect::face_rows`],
//! [`super::inspect::edge_rows`]); directions are the kernel's exact surfaces and curves, and the
//! vector maths is solidcore's (`cad_geom::vector`). This file only composes them.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::vector::{EFF_ZERO_SQ, angle_between, arc_reach_along, direction_between, reach_along, unit};
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::ModelBody;
use solidcraft_doc::persistent_name::FaceName;
use solidcraft_kernel::points::{ClassifiedPoint, PointNormalFace};
use solidcraft_kernel::{EdgeCurveKind, FaceSurface};

use super::CommandSpec;
use super::inspect::{edge_rows, face_rows};
use crate::params::bad;
use crate::schema::inspect::SurfaceType;
use crate::schema::model_select::{
    GeometryType, MAX_ADJACENT, MAX_NAMED, MadeBy, Range, SelectKind, SelectMode, SelectParams, SelectResult, Selected,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "model.select";

const CONTRACT: TypedContract<SelectParams> = TypedContract::new();

/// How far `normal` or `axis` may be off by default (degrees).
const DEFAULT_ANGLE: f64 = 0.5;

/// The widest `angle_tolerance` taken (degrees).
const MAX_ANGLE: f64 = 45.0;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("model.select", "Find Faces or Edges", crate::checked!("model.select", select))
    .icon("select")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<SelectResult>)
    .params(
        "kind: face|edge; body?: name (default every solid body); type?: plane|cylinder|cone|sphere|torus|spline|other (faces), \
         line|circle|ellipse|polyline|spline|other (edges); normal?: [x,y,z] (faces: planar faces facing this way); \
         axis?: [x,y,z] (faces: cylinders and cones about this axis; edges: straight edges along it, circles about it; either sense); \
         furthest?: [x,y,z] (keep what reaches furthest along it; of faces tied there, those facing it there; of edges, those whose nearest point is furthest too; ties kept: [0,0,1] = a box's top and not its sides; faces must be plane, cylinder or cone); \
         feature?: id|name (faces it made, a copy's by the copying feature; edges of those faces); area?: {min?, max?} (faces, mm²); \
         length?: {min?, max?} (edges, mm); adjacent_to?: [face names] (faces sharing an edge with each; edges bounding each); \
         angle_tolerance?: degrees (default 0.5); mode?: all|one (one: exactly one match, else refused naming every candidate) \
         → {kind, count, matches: [{body, name (persistent), index, point (picks it), type, area|length, normal?, axis?, reach?, reach_nearest?, reach_slack? (with furthest), \
         made_by: [{id, name}], name_exact?}]}. Every filter must hold; furthest applies last. Read-only",
    )];

/// The query, checked: directions unit, ranges finite, keys that fit the kind.
struct Query {
    kind: SelectKind,
    geometry: Option<GeometryType>,
    normal: Option<[f64; 3]>,
    axis: Option<[f64; 3]>,
    furthest: Option<[f64; 3]>,
    feature: Option<u64>,
    size: Option<Range>,
    adjacent_to: Vec<String>,
    angle: f64,
    mode: SelectMode,
}

fn direction(key: &str, d: Option<crate::schema::types::Direction3>) -> Result<Option<[f64; 3]>> {
    d.map(|d| unit(d.0.into()).ok_or_else(|| bad(CMD, format!("`{key}` must be a direction, not zero")))).transpose()
}

fn range(key: &str, r: Option<Range>) -> Result<Option<Range>> {
    let Some(r) = r else { return Ok(None) };
    let ok = |x: Option<f64>| x.is_none_or(|x| x.is_finite() && x >= 0.0);
    if !ok(r.min) || !ok(r.max) {
        return Err(bad(CMD, format!("`{key}`: `min` and `max` must be finite and not negative")));
    }
    if let (Some(lo), Some(hi)) = (r.min, r.max)
        && lo > hi
    {
        return Err(bad(CMD, format!("`{key}`: `min` {lo} is more than `max` {hi}")));
    }
    Ok(Some(r))
}

impl Query {
    fn read(s: &Session, a: SelectParams) -> Result<Query> {
        let face = a.kind == SelectKind::Face;
        if !face && a.normal.is_some() {
            return Err(bad(CMD, "`normal` is for faces; for edges give `axis`, the way they run"));
        }
        if !face && a.area.is_some() {
            return Err(bad(CMD, "`area` is for faces; for edges give `length`"));
        }
        if face && a.length.is_some() {
            return Err(bad(CMD, "`length` is for edges; for faces give `area`"));
        }
        if let Some(g) = a.geometry {
            use GeometryType as G;
            let fits = match g {
                G::Plane | G::Cylinder | G::Cone | G::Sphere | G::Torus => face,
                G::Line | G::Circle | G::Ellipse | G::Polyline => !face,
                G::Spline | G::Other => true,
            };
            if !fits {
                let k = if face { "a face" } else { "an edge" };
                return Err(bad(
                    CMD,
                    format!(
                        "`type`: {k} is never `{}`; give one of {}",
                        type_word(g),
                        if face { "plane, cylinder, cone, sphere, torus, spline, other" } else { "line, circle, ellipse, polyline, spline, other" }
                    ),
                ));
            }
        }
        let angle = a.angle_tolerance.unwrap_or(DEFAULT_ANGLE);
        if !(angle.is_finite() && (0.0..=MAX_ANGLE).contains(&angle)) {
            return Err(bad(CMD, format!("`angle_tolerance` must be degrees from 0 to {MAX_ANGLE}")));
        }
        if a.adjacent_to.as_ref().is_some_and(|list| list.is_empty() || list.len() > MAX_ADJACENT) {
            return Err(bad(CMD, format!("`adjacent_to` must name 1 to {MAX_ADJACENT} faces")));
        }
        let adjacent_to = a.adjacent_to.clone().unwrap_or_default();
        if let Some(n) = adjacent_to.iter().find(|n| n.trim().is_empty()) {
            return Err(bad(CMD, format!("`adjacent_to`: `{n}` is not a face name")));
        }
        let feature = match &a.feature {
            None => None,
            Some(f) => Some(s.doc.find_feature(&f.0).map(|f| f.id).ok_or_else(|| bad(CMD, format!("`feature`: no feature `{}`", f.0)))?),
        };
        Ok(Query {
            kind: a.kind,
            geometry: a.geometry,
            normal: direction("normal", a.normal)?,
            axis: direction("axis", a.axis)?,
            furthest: direction("furthest", a.furthest)?,
            feature,
            size: if face { range("area", a.area)? } else { range("length", a.length)? },
            adjacent_to,
            angle,
            mode: a.mode.unwrap_or_default(),
        })
    }

    /// Whether `v` points within the angle of `d`, the same way or (with `either`) either way.
    fn along(&self, v: Option<[f64; 3]>, d: [f64; 3], either: bool) -> bool {
        let Some(angle) = v.and_then(|v| angle_between(v, d, EFF_ZERO_SQ)) else { return false };
        let off = if either { angle.min(std::f64::consts::PI - angle) } else { angle };
        off.to_degrees() <= self.angle
    }

    fn in_size(&self, x: f64) -> bool {
        self.size.is_none_or(|r| r.min.is_none_or(|lo| x >= lo) && r.max.is_none_or(|hi| x <= hi))
    }
}

/// How far a face or an edge reaches along `furthest`: its furthest and its nearest point, a point
/// where it is furthest, and how far the reach may be off (mm). Straight edges and circles or arcs
/// are measured in closed form (`slack` 0), so the same shape gives the same numbers however it
/// was built; ellipses, splines and other curves are sampled, and `slack` is the sampling chord.
#[derive(Clone, Copy, Debug)]
struct Reach {
    far: f64,
    near: f64,
    at_far: [f64; 3],
    slack: f64,
}

/// A match, and with `furthest` how far it reaches.
struct Candidate {
    selected: Selected,
    reach: Option<Reach>,
    /// The body's modelling tolerance (mm): reaches closer than this are one.
    tolerance: f64,
}

/// What `furthest` reads of a body: each edge's reach along the direction.
struct Reaches {
    edges: Vec<Option<Reach>>,
}

impl Reaches {
    fn of(b: &ModelBody, d: [f64; 3]) -> Result<Reaches> {
        let tolerance = b.body.tolerance();
        // Where an arc's ends and middle must land for its orientation to count as read.
        let landing = (b.body.size() * 1e-6).max(tolerance).max(1e-9);
        let rows = edge_rows(b)?;
        let mut edges: Vec<Option<Reach>> = vec![None; rows.iter().map(|r| r.index + 1).max().unwrap_or(0)];
        let mut sampled = Vec::new();
        for row in &rows {
            let exact = match (b.body.edge_curve_kind(row.index), row.start, row.end) {
                (EdgeCurveKind::Line, Some(a), Some(z)) => reach_along(&[a, z], d),
                (EdgeCurveKind::Circle { center, axis, radius, span }, Some(a), Some(z)) => {
                    arc_reach_along(center.into(), Vec3::from(axis).into(), radius, span, [a, z], row.mid, d, landing)
                }
                _ => None,
            };
            match (exact, edges.get_mut(row.index)) {
                (Some(r), Some(slot)) => *slot = Some(Reach { far: r.far, near: r.near, at_far: r.at_far, slack: 0.0 }),
                _ => sampled.push(row.index),
            }
        }
        if !sampled.is_empty() {
            // Sampled finer than `model.edges` lists them: the reach may be short by this chord.
            let chord = (b.body.size() * 1e-4).max(1e-4);
            for e in b.body.edges(chord)?.iter().filter(|e| sampled.contains(&e.index)) {
                let points: Vec<[f64; 3]> = e.points.iter().map(|&p| p.into()).collect();
                let Some(r) = reach_along(&points, d) else { continue };
                // Every point level across the direction: nothing between the samples reaches further.
                let slack = if r.far - r.near <= tolerance { 0.0 } else { chord };
                if let Some(slot) = edges.get_mut(e.index) {
                    *slot = Some(Reach { far: r.far, near: r.near, at_far: r.at_far, slack });
                }
            }
        }
        Ok(Reaches { edges })
    }

    fn edge(&self, e: usize) -> Option<Reach> {
        self.edges.get(e).copied().flatten()
    }

    /// A face's reach over the edges that bound it (a plane's, a cylinder's or a cone's furthest
    /// and nearest points lie on its boundary), with the largest slack among its edges.
    fn face(&self, edges: &[usize]) -> Option<Reach> {
        let all: Vec<Reach> = edges.iter().filter_map(|&e| self.edge(e)).collect();
        let best = all.iter().copied().reduce(|a, b| if b.far > a.far { b } else { a })?;
        let near = all.iter().map(|r| r.near).reduce(f64::min)?;
        let slack = all.iter().map(|r| r.slack).fold(0.0, f64::max);
        Some(Reach { far: best.far, near, at_far: best.at_far, slack })
    }
}

fn surface_geometry(t: SurfaceType) -> GeometryType {
    match t {
        SurfaceType::Plane => GeometryType::Plane,
        SurfaceType::Cylinder => GeometryType::Cylinder,
        SurfaceType::Cone => GeometryType::Cone,
        SurfaceType::Sphere => GeometryType::Sphere,
        SurfaceType::Torus => GeometryType::Torus,
        SurfaceType::Spline => GeometryType::Spline,
        SurfaceType::Other => GeometryType::Other,
    }
}

fn curve_geometry(k: EdgeCurveKind) -> GeometryType {
    match k {
        EdgeCurveKind::Line => GeometryType::Line,
        EdgeCurveKind::Polyline => GeometryType::Polyline,
        EdgeCurveKind::Circle { .. } => GeometryType::Circle,
        EdgeCurveKind::Ellipse => GeometryType::Ellipse,
        EdgeCurveKind::Spline => GeometryType::Spline,
        EdgeCurveKind::Other => GeometryType::Other,
    }
}

fn type_word(g: GeometryType) -> String {
    serde_json::to_value(g).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// The feature that made the face called `name`, as the name says.
fn maker(name: Option<&String>) -> Option<u64> {
    FaceName::parse(name?).ok()?.feature().map(|f| f.0)
}

/// Each face's edges and each edge's faces, from the body's topology.
struct Topology {
    face_edges: Vec<Vec<usize>>,
    edge_faces: Vec<Vec<usize>>,
}

impl Topology {
    fn of(b: &ModelBody) -> Topology {
        let t = b.body.topology();
        let mut face_edges = vec![Vec::new(); t.face_count()];
        let edge_faces: Vec<Vec<usize>> = (0..t.edge_count())
            .map(|e| {
                let mut faces = t.edge_faces(e);
                faces.sort_unstable();
                faces.dedup();
                for &f in &faces {
                    if let Some(list) = face_edges.get_mut(f) {
                        list.push(e);
                    }
                }
                faces
            })
            .collect();
        Topology { face_edges, edge_faces }
    }

    fn neighbours(&self, face: usize) -> BTreeSet<usize> {
        let edges = self.face_edges.get(face).map_or(&[][..], Vec::as_slice);
        edges.iter().flat_map(|&e| self.edge_faces.get(e).into_iter().flatten().copied()).filter(|&f| f != face).collect()
    }
}

/// The faces of `b` called each of `names`; `None` when a name is on no face of `b`.
fn named_faces(names: &[String], face_names: &[String]) -> Option<Vec<usize>> {
    names.iter().map(|n| face_names.iter().position(|f| f == n)).collect()
}

fn faces_of(b: &ModelBody, q: &Query, out: &mut Vec<Candidate>, adjacency_found: &mut bool) -> Result<()> {
    let rows = face_rows(b)?;
    let topology = (!q.adjacent_to.is_empty() || q.furthest.is_some()).then(|| Topology::of(b));
    let around = match (&topology, q.adjacent_to.is_empty()) {
        (Some(_), false) => {
            let names = solidcraft_doc::naming::face_names(b);
            match named_faces(&q.adjacent_to, &names) {
                Some(faces) => Some(faces),
                None => return Ok(()),
            }
        }
        _ => None,
    };
    *adjacency_found |= around.is_some();
    let reaches = q.furthest.map(|d| Reaches::of(b, d)).transpose()?;
    for row in rows {
        let geometry = surface_geometry(row.surface_type);
        if q.geometry.is_some_and(|g| g != geometry) {
            continue;
        }
        let (normal, axis) = match solidcraft_kernel::face_surface(&b.body, row.index) {
            Some(FaceSurface::Plane { normal, .. }) => (Some(Vec3::from(normal).into()), None),
            Some(FaceSurface::Cylinder { axis, .. } | FaceSurface::Cone { axis, .. }) => (None, Some(Vec3::from(axis).into())),
            _ => (None, None),
        };
        if q.normal.is_some_and(|d| !q.along(normal, d, false)) || q.axis.is_some_and(|d| !q.along(axis, d, true)) {
            continue;
        }
        let made = maker(row.name.as_ref());
        if q.feature.is_some_and(|f| made != Some(f)) || !q.in_size(row.area) {
            continue;
        }
        if let (Some(t), Some(around)) = (&topology, &around) {
            let next = t.neighbours(row.index);
            if !around.iter().all(|f| next.contains(f)) {
                continue;
            }
        }
        let reach = match (&reaches, &topology) {
            (Some(r), Some(t)) => {
                if !matches!(geometry, GeometryType::Plane | GeometryType::Cylinder | GeometryType::Cone) {
                    return Err(bad(
                        CMD,
                        format!(
                            "`furthest` measures a face on its edges, which holds for planes, cylinders and cones only; `{}` on `{}` is a {}: add `type` to leave it out",
                            row.name.as_deref().unwrap_or("?"),
                            b.name,
                            type_word(geometry)
                        ),
                    ));
                }
                let edges = t.face_edges.get(row.index).map_or(&[][..], Vec::as_slice);
                Some(r.face(edges).ok_or_else(|| {
                    bad(CMD, format!("`furthest`: `{}` on `{}` has no edges to measure", row.name.as_deref().unwrap_or("?"), b.name))
                })?)
            }
            _ => None,
        };
        out.push(Candidate {
            selected: Selected {
                body: b.name.clone(),
                name: row.name,
                index: row.index,
                point: row.point,
                geometry,
                area: Some(row.area),
                length: None,
                normal,
                axis,
                reach: reach.map(|r| r.far),
                reach_nearest: reach.map(|r| r.near),
                reach_slack: reach.map(|r| r.slack),
                made_by: made.map(|id| MadeBy { id, name: None }).into_iter().collect(),
                name_exact: Some(row.exact),
            },
            reach,
            tolerance: b.body.tolerance(),
        });
    }
    Ok(())
}

fn edges_of(b: &ModelBody, q: &Query, out: &mut Vec<Candidate>, adjacency_found: &mut bool) -> Result<()> {
    let rows = edge_rows(b)?;
    let topology = Topology::of(b);
    let face_names = solidcraft_doc::naming::face_names(b);
    let around = if q.adjacent_to.is_empty() {
        None
    } else {
        match named_faces(&q.adjacent_to, &face_names) {
            Some(faces) => Some(faces),
            None => return Ok(()),
        }
    };
    *adjacency_found |= around.is_some();
    let reaches = q.furthest.map(|d| Reaches::of(b, d)).transpose()?;
    for row in rows {
        let curve = b.body.edge_curve_kind(row.index);
        let geometry = curve_geometry(curve);
        if q.geometry.is_some_and(|g| g != geometry) {
            continue;
        }
        let axis = match curve {
            EdgeCurveKind::Line => row.start.zip(row.end).and_then(|(a, z)| direction_between(a, z)),
            EdgeCurveKind::Circle { axis, .. } => Some(Vec3::from(axis).into()),
            _ => None,
        };
        if q.axis.is_some_and(|d| !q.along(axis, d, true)) || !q.in_size(row.length) {
            continue;
        }
        let faces = topology.edge_faces.get(row.index).map_or(&[][..], Vec::as_slice);
        if around.as_ref().is_some_and(|around| !around.iter().all(|f| faces.contains(f))) {
            continue;
        }
        let makers: BTreeSet<u64> = faces.iter().filter_map(|&f| maker(face_names.get(f))).collect();
        if q.feature.is_some_and(|f| !makers.contains(&f)) {
            continue;
        }
        let reach = match &reaches {
            Some(r) => Some(r.edge(row.index).ok_or_else(|| {
                bad(CMD, format!("`furthest`: edge `{}` on `{}` has no points to measure", row.name.as_deref().unwrap_or("?"), b.name))
            })?),
            None => None,
        };
        out.push(Candidate {
            selected: Selected {
                body: b.name.clone(),
                name: row.name,
                index: row.index,
                point: Some(row.mid),
                geometry,
                area: None,
                length: Some(row.length),
                normal: None,
                axis,
                reach: reach.map(|r| r.far),
                reach_nearest: reach.map(|r| r.near),
                reach_slack: reach.map(|r| r.slack),
                made_by: makers.into_iter().map(|id| MadeBy { id, name: None }).collect(),
                name_exact: None,
            },
            reach,
            tolerance: b.body.tolerance(),
        });
    }
    Ok(())
}

/// Of `found`, those whose `value` is greatest, ties kept: every candidate within the largest
/// slack and tolerance among them of the best. The threshold is taken over all of `found`, so the
/// result does not depend on their order.
fn keep_greatest(found: Vec<Candidate>, value: impl Fn(&Reach) -> f64) -> Vec<Candidate> {
    let of = |c: &Candidate| c.reach.as_ref().map_or(f64::NEG_INFINITY, &value);
    let top = found.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
    let slack = found.iter().filter_map(|c| c.reach.map(|r| r.slack)).fold(0.0, f64::max);
    let tolerance = found.iter().map(|c| c.tolerance).fold(0.0, f64::max);
    found.into_iter().filter(|c| top - of(c) <= 2.0 * slack + tolerance).collect()
}

/// Whether face `c` faces `d` where it reaches furthest: its outward normal there (a plane's own,
/// a cylinder's or cone's from the kernel at that point) within the angle tolerance of `d`.
fn faces_along(st: &solidcraft_doc::ModelState, c: &Candidate, q: &Query, d: [f64; 3]) -> bool {
    if let Some(n) = c.selected.normal {
        return q.along(Some(n), d, false);
    }
    let (Some(b), Some(r)) = (st.body(&c.selected.body), c.reach) else { return false };
    let normal = match b.body.classify_points_with_normals(&[Vec3::from(r.at_far)], Some(PointNormalFace::Index(c.selected.index))) {
        Ok(v) => match v.first() {
            Some(ClassifiedPoint::On { normal, .. }) => Some(normal.value),
            _ => None,
        },
        Err(_) => None,
    };
    q.along(normal, d, false)
}

/// The candidates that lie furthest along `d`: those whose furthest point reaches furthest. Of
/// faces tied there, the ones that face `d` at that point win where any does: the top of a box
/// along +Z, not the sides that meet it at the top edge; a cylinder's side along a radial
/// direction, not the caps whose rims touch the same line. Edges tied there are narrowed by their
/// nearest point instead (a box's top edges, not the upright ones). Ties that are left are kept.
fn keep_furthest(st: &solidcraft_doc::ModelState, found: Vec<Candidate>, q: &Query, d: [f64; 3]) -> Vec<Candidate> {
    let tied = keep_greatest(found, |r| r.far);
    match q.kind {
        SelectKind::Face => {
            let facing: Vec<bool> = tied.iter().map(|c| faces_along(st, c, q, d)).collect();
            if facing.iter().any(|f| *f) { tied.into_iter().zip(facing).filter(|(_, f)| *f).map(|(c, _)| c).collect() } else { tied }
        }
        SelectKind::Edge => keep_greatest(tied, |r| r.near),
    }
}

/// A number for a message: up to four decimals, trailing zeros dropped.
fn num(x: f64) -> String {
    let t = format!("{x:.4}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.to_string() }
}

fn vector(v: [f64; 3]) -> String {
    format!("[{}, {}, {}]", num(v[0]), num(v[1]), num(v[2]))
}

/// One candidate as a refusal names it, with what tells it apart.
fn described(c: &Selected) -> String {
    let mut parts = vec![type_word(c.geometry)];
    if let Some(p) = c.point {
        parts.push(format!("at {}", vector(p)));
    }
    if let Some(n) = c.normal {
        parts.push(format!("normal {}", vector(n)));
    }
    if let Some(a) = c.axis {
        parts.push(format!("axis {}", vector(a)));
    }
    if let Some(a) = c.area {
        parts.push(format!("area {} mm²", num(a)));
    }
    if let Some(l) = c.length {
        parts.push(format!("length {} mm", num(l)));
    }
    if let (Some(far), Some(near)) = (c.reach, c.reach_nearest) {
        parts.push(format!("reach {} (nearest {})", num(far), num(near)));
    }
    let made: Vec<String> = c.made_by.iter().map(|m| m.name.clone().unwrap_or_else(|| format!("F{}", m.id))).collect();
    if !made.is_empty() {
        parts.push(format!("made by {}", made.join(", ")));
    }
    format!("`{}` on `{}` ({})", c.name.as_deref().unwrap_or("(unnamed)"), c.body, parts.join(", "))
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    query(s, p)
}

/// Run a `model.select` query read-only against the current `Session` (used by Script Recorder
/// pick synthesis to verify uniqueness against exact kernel geometry).
pub(crate) fn query(s: &Session, p: &Value) -> Result<Value> {
    let args: SelectParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let body = args.body.clone();
    let q = Query::read(s, args)?;
    // One state of the design for the whole query: every row, name and reach comes from it.
    let st = s.world_state()?;
    let bodies: Vec<&ModelBody> = match &body {
        Some(n) => {
            let b = st.body(n).ok_or_else(|| bad(CMD, format!("no body `{n}`")))?;
            if b.body.is_mesh() {
                return Err(bad(CMD, format!("`{n}` is a mesh body: it has no faces or edges to select")));
            }
            vec![b]
        }
        None => st.bodies.iter().filter(|b| !b.body.is_mesh()).collect(),
    };
    let mut found = Vec::new();
    let mut adjacency_found = false;
    for b in &bodies {
        match q.kind {
            SelectKind::Face => faces_of(b, &q, &mut found, &mut adjacency_found)?,
            SelectKind::Edge => edges_of(b, &q, &mut found, &mut adjacency_found)?,
        }
    }
    if !q.adjacent_to.is_empty() && !adjacency_found {
        let scope = body.as_deref().map_or_else(|| "any solid body".to_string(), |n| format!("`{n}`"));
        return Err(bad(CMD, format!("`adjacent_to`: no face of {scope} has all of the names {}", q.adjacent_to.join(", "))));
    }
    if let Some(d) = q.furthest {
        found = keep_furthest(&st, found, &q, d);
    }
    let mut matches: Vec<Selected> = found.into_iter().map(|c| c.selected).collect();
    let names: BTreeMap<u64, String> = s.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
    for m in &mut matches {
        for by in &mut m.made_by {
            by.name = names.get(&by.id).cloned();
        }
    }
    let what = match q.kind {
        SelectKind::Face => "face",
        SelectKind::Edge => "edge",
    };
    if q.mode == SelectMode::One && matches.len() != 1 {
        if matches.is_empty() {
            let scope = body.as_deref().map_or_else(|| "any solid body".to_string(), |n| format!("`{n}`"));
            return Err(bad(CMD, format!("no {what} of {scope} matches; `mode: one` needs exactly one")));
        }
        let listed: Vec<String> = matches.iter().take(MAX_NAMED).map(described).collect();
        let more = matches.len().saturating_sub(MAX_NAMED);
        let tail = if more > 0 { format!("; and {more} more (`mode: all` lists them)") } else { String::new() };
        return Err(bad(
            CMD,
            format!(
                "{} {what}s match and `mode: one` needs exactly one; tell them apart with another filter: {}{tail}",
                matches.len(),
                listed.join("; ")
            ),
        ));
    }
    let reply = SelectResult { kind: q.kind, count: matches.len(), matches, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
#[path = "model_select_tests.rs"]
mod tests;
