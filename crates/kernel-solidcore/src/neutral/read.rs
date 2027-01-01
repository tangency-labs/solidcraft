//! A neutral model read into a body.
//!
//! Each region of each model body is assembled on its own by solidcore's assembly stage
//! ([`solidcore_step::assembly`]), the code every body read from a file goes through (seams,
//! NURBS forms, tolerances measured on the geometry, the pcurves it lacks, the canonical order),
//! and the regions are then one record side by side. Wire edges and free vertices, which that
//! stage has no entry for, are added to the region's record after it ([`super::loose`]). Each record face and edge says which model
//! face or edge it came from, so the giver's ids come back against the record's, and one that was
//! split or made on the way is listed as such.
//!
//! The model is hostile until read: every id is looked up and refused where it names nothing, two
//! things or a thing of another owner; numbers are checked where they are used; counts are capped
//! as the STEP reader caps them. Each face, loop and coedge is used once, so the work grows with
//! the model's size alone. A face no shell lists is refused, never left out, and one the assembly
//! leaves out within the tolerance is named as not kept.

use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore_ops::label::curve_interval;
use solidcore_record::brep::{Brep, Curve, Curve2, Frame, Loop, MAX_SHELLS, MAX_SPLINE_CONTROLS, Region, Shell, Surface, VERSION};
use solidcore_step::assembly::{
    Assembly, Bound, Kind, Solid, SweptSurface, hyperbola_curve, parabola_curve, periodic_edge, spline_curve, spline_surface,
};
use solidcore_step::topology::{MAX_BOUNDS, MAX_FACES, MAX_FIT_TOLERANCE, MAX_LOOP, MIN_TOLERANCE};
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::{DefinitionKind, HandedOver, Item, NeutralBody, NotKept, NotKeptReason};

use solidcraft_kernel_services::brep::eval::CurveEval;

use super::cover::looked;
use super::loose::{Loose, nothing};
use super::prove::off_curve;
use super::rebuild::{Held, RECEIVED, Recipes, give, undone};
use super::{P3, along, cross, dot, unit};
use crate::body::Body;
use crate::placement::{Rigid, moved};
use crate::rigor::{Rigor, with_rigor};
use crate::{KernelError, Result};

/// Most placements one carrier is under.
pub(super) const MAX_PLACEMENTS: usize = 16;
/// How far a pcurve's ends may be from its edge's, of the interval's size, and be the edge's own.
const SAME_INTERVAL: f64 = 1e-9;
/// The least sine of the turn at a spline's joint that makes it a corner.
const CORNER: f64 = 1e-6;
/// How far a net may be from the line, circle or ellipse it says it is, mm, in a model that states
/// no wider tolerance: the design's own. One that does is taken at its word up to [`RECEIVED`].
const FORM: f64 = 1e-6;

pub(super) fn refused(what: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("reading the neutral model: {what}"))
}

/// The body of `given`'s model as solidcore holds it, its faces and edges by their record
/// indices.
pub fn from_neutral(given: &NeutralBody) -> Result<HandedOver<Body>> {
    let r = Reader::new(&given.model)?;
    // Said before the shell it is missing from is found open.
    let listed: HashSet<&str> = given.model.shells.iter().flat_map(|s| &s.faces).map(String::as_str).collect();
    if let Some(f) = given.model.faces.iter().find(|f| !listed.contains(f.id.as_str())) {
        return Err(refused(format!("face {} is listed by no shell", f.id)));
    }
    let mut parts = Vec::new();
    let mut used = Used::default();
    let mut extrusions = Vec::new();
    for b in &given.model.bodies {
        r.body(b, &mut used, &mut parts, &mut extrusions).map_err(|e| in_body(&b.id, e))?;
    }
    // Nothing of the model is left out in silence.
    if let Some(f) = given.model.faces.iter().find(|f| !used.faces.contains(f.id.as_str())) {
        return Err(refused(format!("face {} is in no body", f.id)));
    }
    if parts.is_empty() {
        return Err(refused("no body in it"));
    }
    let Read { brep: record, faces, edges } = side_by_side(parts)?;
    if record.faces.is_empty() {
        return Err(refused("a body of edges or points alone, and a body here has at least one face"));
    }
    for s in &given.model.shells {
        if let Some(e) = s.wire_edges.iter().find(|e| !used.wire_edges.contains(e.as_str())) {
            return Err(refused(format!("wire edge {e} is in no body")));
        }
        if let Some(v) = s.free_vertices.iter().find(|v| !used.free_vertices.contains(v.as_str())) {
            return Err(refused(format!("free vertex {v} is in no body")));
        }
    }
    let of_faces = originals(&given.faces, &r.ids.faces, "face")?;
    let of_edges = originals(&given.edges, &r.ids.edges, "edge")?;
    let from = faces;
    let read: HashSet<usize> = from.iter().copied().flatten().collect();
    let gone = left_out(&given.model.faces, &read, &of_faces)?;
    let (faces, made_faces) = against(&from, &of_faces);
    let unnamed_edges = unnamed(&edges, &of_edges);
    let (edges, made_edges) = against(&edges, &of_edges);
    // By the original face; where the giver named none, by each face of the body read that is it.
    let unnamed_faces = unnamed(&from, &of_faces);
    let of_face = |f: usize, kind, why: String| -> Vec<NotKept> {
        let items = match of_faces.get(&f) {
            Some(id) => vec![Item::Face(*id)],
            None => unnamed_faces.get(&f).into_iter().flatten().map(|made| Item::MadeFace(*made)).collect(),
        };
        items.into_iter().map(|item| NotKept { item, kind, reason: NotKeptReason::Other(why.clone()) }).collect()
    };
    let mut not_kept: Vec<NotKept> = extrusions
        .into_iter()
        .filter(|f| read.contains(f))
        .flat_map(|f| of_face(f, DefinitionKind::Extrusion, "solidcore's record has no extrusion, and holds its exact spline".into()))
        .collect();
    // Proved whatever the calling design builds with: a claim taken as stated is no proof.
    let (body, lost) = with_rigor(Rigor::Certified, || defined(&r, record, &from))?;
    not_kept.extend(lost.into_iter().flat_map(|(f, kind, why)| of_face(f, kind, why)));
    not_kept.extend(gone);
    let held: HashSet<u64> = edges.iter().map(|(from, _)| *from).collect();
    for (index, edge) in given.model.edges.iter().enumerate() {
        let Some(id) = of_edges.get(&index) else {
            if let Some(made) = unnamed_edges.get(&index)
                && let Some((kind, reason)) = r.edge_form(edge)?
            {
                not_kept.extend(made.iter().map(|made| NotKept { item: Item::MadeEdge(*made), kind, reason: reason.clone() }));
            }
            continue;
        };
        if !used.edges.contains(&index) && !used.wire_edges.contains(edge.id.as_str()) {
            return Err(refused(format!("edge {} is in no body", edge.id)));
        }
        let lost = if held.contains(id) {
            r.edge_form(edge)?
        } else if r.collapses(edge)? {
            Some((DefinitionKind::Point, NotKeptReason::Other("solidcore's record has a vertex there, and no edge".into())))
        } else {
            not_kept.push(no_edge(*id));
            None
        };
        not_kept.extend(lost.map(|(kind, reason)| NotKept { item: Item::Edge(*id), kind, reason }));
    }
    Ok(HandedOver { body, faces, edges, made_faces, made_edges, not_kept })
}

/// The body of `record`, each face read from a surface with a definition given it where solidcore
/// proves the face's net is it; and the model faces that stand on their nets alone, with what they
/// were and why. `from` says which model face each of the record's is.
fn defined(r: &Reader<'_>, record: Brep, from: &[Option<usize>]) -> Result<(Body, Vec<(usize, DefinitionKind, String)>)> {
    let held = r.definitions()?;
    // By the model's face, so one split into pieces is named once.
    let mut lost = BTreeMap::new();
    let (mut with, mut given) = (record, Vec::new());
    for (face, at) in from.iter().enumerate() {
        let Some((at, held)) = at.and_then(|at| Some((at, held.get(&at)?))) else { continue };
        let done = match &held.label {
            Ok(label) => give(&mut with, face, label.clone(), held.moved)?,
            Err(why) => Err(why.clone()),
        };
        match done {
            Ok(()) => given.push((face, at, held.kind)),
            Err(why) => {
                lost.entry(at).or_insert((held.kind, why));
            }
        }
    }
    let listed = |lost: BTreeMap<usize, (DefinitionKind, String)>| lost.into_iter().map(|(f, (kind, why))| (f, kind, why)).collect();
    if given.is_empty() {
        return Ok((Body::from_record(with)?, listed(lost)));
    }
    // The kernel's own import is the last to say whether it takes the definitions.
    let taken = Body::from_record(with.clone()).and_then(|body| body.smlib().map(|_| body));
    match taken {
        Ok(body) => Ok((body, listed(lost))),
        Err(e @ KernelError::Stopped(_)) => Err(e),
        Err(e) => {
            for (face, at, kind) in given {
                undone(&mut with, face);
                lost.entry(at).or_insert((kind, format!("solidcore refused the body with its definitions ({e})")));
            }
            Ok((Body::from_record(with)?, listed(lost)))
        }
    }
}

/// The model's faces but those `read`, by index, as not kept: the assembly leaves out a face that
/// bounds nothing at the tolerance.
fn left_out(faces: &[model::Face], read: &HashSet<usize>, originals: &HashMap<usize, u64>) -> Result<Vec<NotKept>> {
    let mut gone = Vec::new();
    for (index, face) in faces.iter().enumerate().filter(|(i, _)| !read.contains(i)) {
        let unnamed = || refused(format!("face {} bounds nothing at the tolerance, and no face of the original is named for it", face.id));
        let item = Item::Face(*originals.get(&index).ok_or_else(unnamed)?);
        let reason = NotKeptReason::Other("solidcore left the face out, as it bounds nothing at the tolerance".into());
        gone.push(NotKept { item, kind: DefinitionKind::Whole, reason });
    }
    Ok(gone)
}

/// The original's edge `id` as not kept: no edge of the record is known to be it.
fn no_edge(id: u64) -> NotKept {
    let why = "solidcore has no edge known to be it: it has no length, is one with another within the tolerance, or was made again";
    NotKept { item: Item::Edge(id), kind: DefinitionKind::Whole, reason: NotKeptReason::Other(why.into()) }
}

/// A spline cut to its piece between the corners next to `[a, b]`, in the same parameter: the kernel makes an
/// edge again whose curve has a corner anywhere, past the edge's own ends too, and the edge read is then known to
/// be none of the original's.
fn between_corners(curve: Curve, [a, b]: [f64; 2]) -> Curve {
    match curve {
        Curve::Spline { knots, points } => {
            let (knots, points) = piece(knots, points, |p| *p, [a, b]);
            Curve::Spline { knots, points }
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let (knots, homogeneous) = piece(knots, homogeneous, |h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]], [a, b]);
            Curve::RationalSpline { knots, homogeneous }
        }
        other => other,
    }
}

/// [`between_corners`] on a net of control points, each at the place `at` gives. At a knot of the degree's
/// multiplicity the curve runs through a control point, and the net on either side is a curve of its own.
fn piece<T: Copy>(knots: Vec<f64>, points: Vec<T>, at: impl Fn(&T) -> P3, [a, b]: [f64; 2]) -> (Vec<f64>, Vec<T>) {
    let Some(degree) = knots.len().checked_sub(points.len() + 1).filter(|d| *d > 0) else { return (knots, points) };
    // The knot and its point, of the last corner before the edge and of the first after it.
    let (mut before, mut after) = (None, None);
    let mut i = degree + 1;
    while let Some(&k) = knots.get(i).filter(|_| i < points.len()) {
        let many = knots.iter().skip(i).take_while(|x| **x == k).count();
        if many == degree && (k <= a || k >= b) && turns(points.get(i - 2..=i).unwrap_or_default(), &at) {
            if k <= a {
                before = Some((k, i - 1));
            } else {
                after = after.or(Some((k, i - 1)));
            }
        }
        i += many;
    }
    if before.is_none() && after.is_none() {
        return (knots, points);
    }
    let ends = |k: f64| std::iter::repeat_n(k, degree + 1);
    // Point `j` at a full knot has that knot at the places `j + 1` to `j + degree`.
    let (from, skipped) = before.map_or((0, 0), |(_, j)| (j, j + degree + 1));
    let (to, left) = after.map_or((points.len() - 1, knots.len()), |(_, j)| (j, j + 1));
    let inner = knots.get(skipped..left).unwrap_or_default().iter().copied();
    let cut = before.into_iter().flat_map(|(k, _)| ends(k)).chain(inner).chain(after.into_iter().flat_map(|(k, _)| ends(k)));
    (cut.collect(), points.get(from..=to).unwrap_or_default().to_vec())
}

/// Whether the way from the first of three control points to the second turns on to the third.
fn turns<T>(points: &[T], at: &impl Fn(&T) -> P3) -> bool {
    let [p, q, r] = points else { return false };
    let (p, q, r) = (at(p), at(q), at(r));
    match (unit(super::sub(q, p)), unit(super::sub(r, q))) {
        (Some(into), Some(out)) => {
            let side = cross(into, out);
            dot(into, out) < 0.0 || dot(side, side).sqrt() > CORNER
        }
        _ => false,
    }
}

fn in_body(id: &str, e: KernelError) -> KernelError {
    match e {
        KernelError::Invalid(m) => KernelError::Invalid(format!("{m} (body {id})")),
        other => other,
    }
}

/// A record read, with the model index each of its faces and edges came from (`None`: the
/// assembly made it).
pub(super) struct Read {
    pub(super) brep: Brep,
    pub(super) faces: Vec<Option<usize>>,
    pub(super) edges: Vec<Option<usize>>,
}

impl Read {
    fn of(p: Solid) -> Read {
        for note in &p.notes {
            log::debug!("a body read from the neutral model: {note}");
        }
        let edges = if p.edge_origin.len() == p.brep.edges.len() {
            p.edge_origin.iter().map(|o| o.and_then(|o| usize::try_from(o).ok())).collect()
        } else {
            // The assembly rebuilt the edges and does not say which each is.
            vec![None; p.brep.edges.len()]
        };
        Read { faces: p.face_origin.iter().map(|&o| usize::try_from(o).ok()).collect(), edges, brep: p.brep }
    }
}

/// The parts as one record, every shell of each kept. (`solidcore_record`'s `compound` keeps the
/// material regions alone: a sheet, wire or point beside a solid is not in what it returns.)
pub(super) fn side_by_side(mut parts: Vec<Read>) -> Result<Read> {
    if parts.len() == 1
        && let Some(part) = parts.pop()
    {
        return Ok(part);
    }
    let mut all = Brep {
        version: VERSION,
        tolerance: parts.iter().map(|p| p.brep.tolerance).fold(0.0, f64::max),
        regions: vec![Region { shells: Vec::new(), void: false }],
        shells: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    };
    let (mut faces, mut edges) = (Vec::new(), Vec::new());
    for Read { brep, faces: from_faces, edges: from_edges } in parts {
        let next = |n: usize| u32::try_from(n).map_err(|_| refused("more items than a record holds"));
        let (s0, f0, e0, v0) = (next(all.shells.len())?, next(all.faces.len())?, next(all.edges.len())?, next(all.vertices.len())?);
        for (r, mut region) in brep.regions.into_iter().enumerate() {
            region.shells.iter_mut().for_each(|s| *s += s0);
            if r > 0 {
                all.regions.push(region);
            } else if let Some(around) = all.regions.first_mut() {
                around.shells.extend(region.shells);
            }
        }
        for mut shell in brep.shells {
            match &mut shell {
                Shell::Faces { faces, wires } => {
                    faces.iter_mut().for_each(|f| f.face += f0);
                    wires.iter_mut().for_each(|e| *e += e0);
                }
                Shell::Wire { edges } => edges.iter_mut().for_each(|e| *e += e0),
                Shell::Vertex { vertex } => *vertex += v0,
            }
            all.shells.push(shell);
        }
        for mut face in brep.faces {
            for l in &mut face.loops {
                match l {
                    Loop::Edges { edges } => edges.iter_mut().for_each(|u| u.edge += e0),
                    Loop::Vertex { vertex } => *vertex += v0,
                }
            }
            all.faces.push(face);
        }
        for mut edge in brep.edges {
            edge.vertices = edge.vertices.map(|v| v + v0);
            edge.uses.iter_mut().for_each(|u| u.face += f0);
            all.edges.push(edge);
        }
        all.vertices.extend(brep.vertices);
        faces.extend(from_faces);
        edges.extend(from_edges);
    }
    let part = all.canonical().map_err(|e| refused(format!("its bodies side by side: {e}")))?;
    let of = |from: &[Option<usize>], now: &[u32]| now.iter().map(|&i| from.get(i as usize).copied().flatten()).collect();
    Ok(Read { faces: of(&faces, &part.faces), edges: of(&edges, &part.edges), brep: part.brep })
}

/// The giver's id of each model item, by model index.
fn originals(named: &[(u64, String)], ids: &Ids<'_>, what: &str) -> Result<HashMap<usize, u64>> {
    let mut out = HashMap::with_capacity(named.len());
    let mut given = HashSet::with_capacity(named.len());
    for (id, name) in named {
        let i = ids.get(name)?;
        if out.insert(i, *id).is_some() || !given.insert(*id) {
            return Err(refused(format!("{what} {name} or its original {id} is named twice")));
        }
    }
    Ok(out)
}

/// Each record item against its original, and the record items without one.
fn against(from: &[Option<usize>], originals: &HashMap<usize, u64>) -> (Vec<(u64, u64)>, Vec<u64>) {
    let (mut pairs, mut made) = (Vec::with_capacity(from.len()), Vec::new());
    for (i, from) in (0_u64..).zip(from) {
        match from.and_then(|m| originals.get(&m)) {
            Some(original) => pairs.push((*original, i)),
            None => made.push(i),
        }
    }
    (pairs, made)
}

/// The record items made from each model item the giver named no original for.
fn unnamed(from: &[Option<usize>], originals: &HashMap<usize, u64>) -> HashMap<usize, Vec<u64>> {
    let mut out: HashMap<usize, Vec<u64>> = HashMap::new();
    for (i, from) in (0_u64..).zip(from) {
        if let Some(m) = from.filter(|m| !originals.contains_key(m)) {
            out.entry(m).or_default().push(i);
        }
    }
    out
}

/// One kind of the model's things by id.
pub(super) struct Ids<'m> {
    what: &'static str,
    at: HashMap<&'m str, usize>,
}

impl<'m> Ids<'m> {
    fn new(what: &'static str, ids: impl Iterator<Item = &'m String>) -> Result<Self> {
        let mut at = HashMap::new();
        for (i, id) in ids.enumerate() {
            if at.insert(id.as_str(), i).is_some() {
                return Err(refused(format!("two of its {what}s are named {id}")));
            }
        }
        Ok(Ids { what, at })
    }

    pub(super) fn get(&self, id: &str) -> Result<usize> {
        self.at.get(id).copied().ok_or_else(|| refused(format!("no {} {id}", self.what)))
    }

    pub(super) fn of<'a, T>(&self, items: &'a [T], id: &str) -> Result<(usize, &'a T)> {
        let i = self.get(id)?;
        items.get(i).map(|x| (i, x)).ok_or_else(|| refused(format!("no {} {id}", self.what)))
    }
}

pub(super) struct AllIds<'m> {
    regions: Ids<'m>,
    shells: Ids<'m>,
    pub(super) faces: Ids<'m>,
    loops: Ids<'m>,
    coedges: Ids<'m>,
    pub(super) edges: Ids<'m>,
    pub(super) vertices: Ids<'m>,
    curves: Ids<'m>,
    surfaces: Ids<'m>,
}

/// What has been listed so far: each thing has one owner, which lists it once.
#[derive(Default)]
pub(super) struct Used<'m> {
    regions: HashSet<&'m str>,
    shells: HashSet<&'m str>,
    faces: HashSet<&'m str>,
    loops: HashSet<&'m str>,
    coedges: HashSet<&'m str>,
    /// The edges of the faces read, by model index.
    edges: HashSet<usize>,
    pub(super) wire_edges: HashSet<&'m str>,
    pub(super) free_vertices: HashSet<&'m str>,
}

fn once<'m>(seen: &mut HashSet<&'m str>, what: &str, id: &'m str, owner: &str, lister: &str) -> Result<()> {
    if owner != lister {
        return Err(refused(format!("{what} {id} belongs to {owner}, and {lister} lists it")));
    }
    if seen.insert(id) { Ok(()) } else { Err(refused(format!("{what} {id} is listed twice"))) }
}

pub(super) struct Reader<'m> {
    pub(super) m: &'m model::Model,
    pub(super) ids: AllIds<'m>,
    /// One model unit in millimetres.
    mm: f64,
    /// What its surfaces with definitions are.
    recipes: Recipes<'m>,
}

/// A curve as the record takes it, or one without end that needs its edge's interval.
#[derive(Clone, Debug)]
pub(super) enum Carried {
    Curve {
        curve: Curve,
        periodic: bool,
    },
    /// A line, a circle or an ellipse, over the parameter of the `net` it was given on.
    Form {
        curve: Curve,
        net: Curve,
    },
    /// `origin + t direction`, `t` in the model's unit: the direction's length is the distance
    /// one of `t` goes.
    Line {
        origin: P3,
        direction: P3,
    },
    Parabola {
        vertex: P3,
        axis: P3,
        x: P3,
        focal: f64,
    },
    Hyperbola {
        centre: P3,
        axis: P3,
        x: P3,
        radii: [f64; 2],
    },
}

impl Carried {
    /// The curve where it is wanted without an interval: of a line, the piece 1 mm long from its
    /// origin. `None` for a parabola or hyperbola.
    fn whole(self) -> Option<Curve> {
        match self {
            Carried::Curve { curve, .. } | Carried::Form { curve, .. } => Some(curve),
            Carried::Line { origin, direction } => Some(Curve::Line { start: origin, end: along(origin, unit(direction)?, 1.0) }),
            Carried::Parabola { .. } | Carried::Hyperbola { .. } => None,
        }
    }
}

/// A surface as the record takes it, or one whose record form depends on the face it carries.
#[derive(Clone, Debug)]
enum OnSurface {
    Record(Surface),
    Swept(SweptSurface),
}

/// A model edge in an assembly.
#[derive(Clone, Copy, Debug)]
enum EdgeIs {
    Edge {
        index: u32,
        /// The record edge runs from the model edge's start to its end.
        along: bool,
        /// The model curve's parameter as the record's, and the record's interval; `None` where
        /// the record edge is on another parameter (a conic's form).
        param: Option<(Param, [f64; 2])>,
    },
    /// No length: it is its vertex.
    Point(u32),
}

/// A parameter mapped: `scale t + shift`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Param {
    scale: f64,
    shift: f64,
}

impl Param {
    fn at(self, t: f64) -> f64 {
        self.scale * t + self.shift
    }
}

impl<'m> Reader<'m> {
    fn new(m: &'m model::Model) -> Result<Self> {
        let mm = m.units.millimetres();
        if !(mm.is_finite() && mm > 0.0) {
            return Err(refused(format!("its unit is {mm} mm")));
        }
        Ok(Reader {
            m,
            ids: AllIds {
                regions: Ids::new("region", m.regions.iter().map(|x| &x.id))?,
                shells: Ids::new("shell", m.shells.iter().map(|x| &x.id))?,
                faces: Ids::new("face", m.faces.iter().map(|x| &x.id))?,
                loops: Ids::new("loop", m.loops.iter().map(|x| &x.id))?,
                coedges: Ids::new("coedge", m.coedges.iter().map(|x| &x.id))?,
                edges: Ids::new("edge", m.edges.iter().map(|x| &x.id))?,
                vertices: Ids::new("vertex", m.vertices.iter().map(|x| &x.id))?,
                curves: Ids::new("curve", m.curves.iter().map(|x| &x.id))?,
                surfaces: Ids::new("surface", m.surfaces.iter().map(|x| &x.id))?,
            },
            mm,
            recipes: Recipes::new(m, mm),
        })
    }

    /// Each region of `b`, read and placed.
    fn body(&self, b: &'m model::Body, used: &mut Used<'m>, parts: &mut Vec<Read>, extrusions: &mut Vec<usize>) -> Result<()> {
        let place = b.placement.as_ref().map(|p| self.rigid(p, "the body's placement")).transpose()?;
        for id in &b.regions {
            let (_, region) = self.ids.regions.of(&self.m.regions, id)?;
            once(&mut used.regions, "region", id, &region.body, &b.id)?;
            let mut part = self.region(region, b.kind, used, extrusions)?;
            if let Some(motion) = &place {
                part.brep = moved(&part.brep, motion).ok_or_else(|| refused("the body's placement does not move it exactly"))?;
            }
            parts.push(part);
        }
        Ok(())
    }

    /// How far apart two of the region's points may be and still be one: the model's stated
    /// tolerance, else the largest its faces state, else the finest solidcore reads a file at.
    fn tolerance(&self, shells: &[&'m model::Shell]) -> Result<f64> {
        let stated = match self.m.tolerance {
            Some(t) => Some(t),
            None => shells.iter().flat_map(|s| &s.faces).filter_map(|f| self.ids.faces.of(&self.m.faces, f).ok()?.1.tolerance).reduce(f64::max),
        };
        let t = self.length(stated.unwrap_or(0.0), "its tolerance")?;
        if t > MAX_FIT_TOLERANCE {
            return Err(refused(format!("its tolerance is {t} mm")));
        }
        Ok(t.max(MIN_TOLERANCE))
    }

    fn region(&self, region: &'m model::Region, kind: model::BodyKind, used: &mut Used<'m>, extrusions: &mut Vec<usize>) -> Result<Read> {
        if region.shells.len() > MAX_SHELLS {
            return Err(refused(format!("region {} has more than {MAX_SHELLS} shells", region.id)));
        }
        let mut shells = Vec::with_capacity(region.shells.len());
        for id in &region.shells {
            let (_, shell) = self.ids.shells.of(&self.m.shells, id)?;
            once(&mut used.shells, "shell", id, &shell.region, &region.id)?;
            if shell.faces.is_empty() && shell.wire_edges.is_empty() && shell.free_vertices.is_empty() {
                return Err(refused(format!("shell {id} has nothing in it")));
            }
            if kind == model::BodyKind::Wire && !shell.faces.is_empty() {
                return Err(refused(format!("shell {id} of a wire body has faces")));
            }
            if shell.faces.len() > MAX_FACES {
                return Err(refused(format!("shell {id} has more than {MAX_FACES} faces")));
            }
            shells.push(shell);
        }
        if kind == model::BodyKind::Solid && shells.first().is_none_or(|s| s.faces.is_empty()) {
            return Err(refused(format!("region {} of a solid has no outer shell of faces", region.id)));
        }
        let loose = shells.iter().any(|s| !(s.wire_edges.is_empty() && s.free_vertices.is_empty()));
        let tolerance = self.tolerance(&shells)?;
        let trims = solidcraft_smlib::pcurves::SmlibImportTrims;
        let mut b = Builder {
            r: self,
            // An edge in pieces has no one number: a thread's helix is kept whole as far as a
            // record's spline holds its pcurve.
            asm: Assembly::new(tolerance, Some(&trims)).cones_as_stored().wound_edges_whole_to(MAX_SPLINE_CONTROLS),
            vertices: HashMap::new(),
            one_with: HashMap::new(),
            edges: HashMap::new(),
        };
        b.join_collapsed(&shells)?;
        let mut made = Vec::with_capacity(shells.len());
        for shell in shells.iter().filter(|s| !s.faces.is_empty()) {
            let mut faces = Vec::with_capacity(shell.faces.len());
            for id in &shell.faces {
                let (index, face) = self.ids.faces.of(&self.m.faces, id)?;
                once(&mut used.faces, "face", id, &face.shell, &shell.id)?;
                faces.push(b.face(index, face, used, extrusions).map_err(|e| named("face", id, e))?);
            }
            made.push(faces);
        }
        let kind = match kind {
            model::BodyKind::Solid if made.len() > 1 => Kind::Voids,
            model::BodyKind::Solid => Kind::Solid,
            model::BodyKind::Sheet => Kind::Surface,
            model::BodyKind::General | model::BodyKind::Wire => Kind::General,
        };
        // Every vertex joined to another, on that one itself.
        for v in b.one_with.keys().copied().collect::<Vec<_>>() {
            b.root(v);
        }
        let (one_with, vertices, edges) = (b.one_with, b.vertices, b.edges);
        used.edges.extend(edges.keys());
        let read = if made.is_empty() { nothing(tolerance) } else { Read::of(b.asm.finish(0, String::new(), made, kind).map_err(refused)?) };
        if !loose {
            return Ok(read);
        }
        Loose::new(self, read, one_with, vertices.into_keys().collect(), edges.into_keys().collect())?.add(&shells, used)
    }

    /// Whether an edge has no length: no curve, or a curve that is a point.
    fn collapses(&self, edge: &model::Edge) -> Result<bool> {
        let id = match &edge.carrier {
            model::EdgeCarrier::Free | model::EdgeCarrier::Endpoints(_) => return Ok(true),
            model::EdgeCarrier::Curve(id) | model::EdgeCarrier::Bounded { curve: id, .. } => id,
        };
        let mut id = id;
        for _ in 0..=MAX_PLACEMENTS {
            match &self.ids.curves.of(&self.m.curves, id)?.1.carrier {
                model::CurveCarrier::Degenerate { .. } => return Ok(true),
                model::CurveCarrier::Placed { basis, .. } => id = basis,
                _ => return Ok(false),
            }
        }
        Err(refused(format!("curve {id} is under more than {MAX_PLACEMENTS} placements")))
    }

    /// A length of the model in millimetres: finite and not negative.
    pub(super) fn length(&self, x: f64, what: &str) -> Result<f64> {
        let l = x * self.mm;
        if l.is_finite() && l >= 0.0 { Ok(l) } else { Err(refused(format!("{what} is {x}"))) }
    }

    /// A length above zero.
    fn size(&self, x: f64, what: &str) -> Result<f64> {
        let l = self.length(x, what)?;
        if l > 0.0 { Ok(l) } else { Err(refused(format!("{what} is {x}"))) }
    }

    pub(super) fn point(&self, p: P3) -> Result<P3> {
        let q = p.map(|x| x * self.mm);
        if q.iter().all(|x| x.is_finite()) { Ok(q) } else { Err(refused("a point that is not finite")) }
    }

    fn frame(&self, f: &model::Frame) -> Result<Frame> {
        frame(f, self.mm)
    }

    /// A placement as a motion in millimetres; one that scales, shears or reflects is refused.
    fn rigid(&self, p: &model::Placement, what: &str) -> Result<Rigid> {
        rigid(p, self.mm).ok_or_else(|| refused(format!("{what} is not a rotation and a translation")))
    }

    /// What each face on a surface with a definition is, where its body is placed, by the model's
    /// index of the face.
    fn definitions(&self) -> Result<HashMap<usize, Held>> {
        let mut out = HashMap::new();
        for b in &self.m.bodies {
            let place = b.placement.as_ref().map(|p| self.rigid(p, "the body's placement")).transpose()?;
            for region in &b.regions {
                for shell in &self.ids.regions.of(&self.m.regions, region)?.1.shells {
                    for face in &self.ids.shells.of(&self.m.shells, shell)?.1.faces {
                        let (index, face) = self.ids.faces.of(&self.m.faces, face)?;
                        if let Some(mut held) = self.held(&face.surface)? {
                            if let Some(motion) = &place {
                                held.moved_by(motion);
                            }
                            out.insert(index, held);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// What surface `id` is where it has a definition, moved by the placements it is under.
    fn held(&self, id: &str) -> Result<Option<Held>> {
        let (mut index, mut s) = self.ids.surfaces.of(&self.m.surfaces, id)?;
        let mut placed = Vec::new();
        while let model::SurfaceCarrier::Placed { basis, placement } = &s.carrier {
            if placed.len() >= MAX_PLACEMENTS {
                return Err(refused(format!("surface {id} is under more than {MAX_PLACEMENTS} placements")));
            }
            placed.push(self.rigid(placement, "a surface's placement")?);
            (index, s) = self.ids.surfaces.of(&self.m.surfaces, basis)?;
        }
        let model::SurfaceCarrier::Defined(d) = &s.carrier else { return Ok(None) };
        let mut held = self.recipes.read(index, d);
        placed.iter().rev().for_each(|motion| held.moved_by(motion));
        Ok(Some(held))
    }

    /// What `edge` loses by being on a curve that is a net and the line, circle or ellipse it is
    /// a net of: the net where solidcore holds that curve, else what it was.
    fn edge_form(&self, edge: &model::Edge) -> Result<Option<(DefinitionKind, NotKeptReason)>> {
        let (model::EdgeCarrier::Curve(id) | model::EdgeCarrier::Bounded { curve: id, .. }) = &edge.carrier else { return Ok(None) };
        let (mut index, mut c) = self.ids.curves.of(&self.m.curves, id)?;
        for _ in 0..=MAX_PLACEMENTS {
            match &c.carrier {
                model::CurveCarrier::Placed { basis, .. } => (index, c) = self.ids.curves.of(&self.m.curves, basis)?,
                model::CurveCarrier::Form(f) => {
                    return Ok(Some(match self.exact(index, f)? {
                        Ok((Curve::Line { .. }, _)) => (DefinitionKind::Line, NotKeptReason::FormParameters),
                        Ok(_) => (DefinitionKind::Conic, NotKeptReason::FormParameters),
                        Err(why) => (self.form_kind(&f.exact), NotKeptReason::Other(why)),
                    }));
                }
                _ => break,
            }
        }
        Ok(None)
    }

    /// What a net said to be the curve `id` was said to be.
    fn form_kind(&self, id: &str) -> DefinitionKind {
        match self.curve(id, 1) {
            Ok(Some(Carried::Line { .. })) => DefinitionKind::Line,
            _ => DefinitionKind::Conic,
        }
    }

    /// The line, circle or ellipse the model's curve `index`, `f`, says its net is, run the way
    /// the net runs, and the net; or why it is taken for the net alone.
    fn exact(&self, index: usize, f: &model::definition::CurveForm) -> Result<std::result::Result<(Curve, Curve), String>> {
        if let Some(why) = self.recipes.curve_fault(index) {
            return Ok(Err(why.to_owned()));
        }
        if f.net.periodic {
            return Ok(Err("its net is periodic".into()));
        }
        let net = self.spline(&f.net, f.weighted)?;
        let Some(curve) = self.curve(&f.exact, 1)?.and_then(Carried::whole) else {
            return Ok(Err(format!("{} is no line, circle or ellipse", f.exact)));
        };
        // One run the other way is the same curve turned over.
        let turned = match &curve {
            Curve::Line { start, end } => Curve::Line { start: *end, end: *start },
            Curve::Circle { frame, radius } => Curve::Circle { frame: turned_over(frame), radius: *radius },
            Curve::Ellipse { frame, radii } => Curve::Ellipse { frame: turned_over(frame), radii: *radii },
            _ => return Ok(Err(format!("{} is no line, circle or ellipse", f.exact))),
        };
        let near = self.length(self.m.tolerance.unwrap_or(0.0), "its tolerance")?.clamp(FORM, RECEIVED);
        let curve = [curve, turned].into_iter().find(|c| off_curve(c, &net).is_some_and(|off| off <= near));
        Ok(curve.map(|c| (c, net)).ok_or_else(|| format!("its net is not {}", f.exact)))
    }

    /// A spline of the model's; `weighted`: its points are multiplied by their weights.
    fn spline(&self, n: &model::NurbsCurve, weighted: bool) -> Result<Curve> {
        let points = n.points.iter().map(|p| self.point(*p)).collect::<Result<Vec<_>>>()?;
        if let (true, Some(w)) = (weighted, &n.weights) {
            let sound = w.len() == points.len() && w.iter().all(|w| w.is_finite() && *w > 0.0);
            if !sound {
                return Err(refused("a curve's weights"));
            }
            if clamped(&n.knots, n.degree as usize, points.len()) {
                let homogeneous = points.iter().zip(w).map(|(p, w)| [p[0], p[1], p[2], *w]).collect();
                return Ok(Curve::RationalSpline { knots: n.knots.clone(), homogeneous });
            }
            let points: Vec<P3> = points.iter().zip(w).map(|(p, w)| p.map(|x| x / w)).collect();
            return spline_curve(n.degree as usize, n.knots.clone(), &points, Some(w)).map_err(refused);
        }
        spline_curve(n.degree as usize, n.knots.clone(), &points, n.weights.as_deref()).map_err(refused)
    }

    /// A net of the model's, to the bit where its points are multiplied by their weights, as the
    /// record has them.
    fn net(&self, id: &str, n: &model::NurbsSurface, weighted: bool) -> Result<Surface> {
        if n.u_periodic || n.v_periodic {
            return Err(refused(format!("surface {id} is a periodic NURBS surface, which solidcore does not read yet")));
        }
        let mut points = n.points.iter().map(|row| row.iter().map(|p| self.point(*p)).collect()).collect::<Result<Vec<Vec<_>>>>()?;
        let degrees = [n.u_degree as usize, n.v_degree as usize];
        if let (true, Some(w)) = (weighted, &n.weights) {
            let across = points.first().map_or(0, Vec::len);
            let whole = w.len() == points.len() && points.iter().zip(w).all(|(p, w)| p.len() == across && w.len() == across);
            if !(whole && w.iter().flatten().all(|w| w.is_finite() && *w > 0.0)) {
                return Err(refused(format!("surface {id}'s weights")));
            }
            if clamped(&n.u_knots, degrees[0], points.len()) && clamped(&n.v_knots, degrees[1], across) {
                let row = |(p, w): (&Vec<P3>, &Vec<f64>)| p.iter().zip(w).map(|(p, w)| [p[0], p[1], p[2], *w]).collect();
                let homogeneous = points.iter().zip(w).map(row).collect();
                return Ok(Surface::RationalSpline { u_knots: n.u_knots.clone(), v_knots: n.v_knots.clone(), homogeneous });
            }
            for (p, w) in points.iter_mut().flatten().zip(w.iter().flatten()) {
                *p = p.map(|x| x / w);
            }
        }
        spline_surface(degrees, [n.u_knots.clone(), n.v_knots.clone()], &points, n.weights.as_deref()).map_err(refused)
    }

    /// Curve `id`, or `None` for one of no length.
    pub(super) fn curve(&self, id: &str, depth: usize) -> Result<Option<Carried>> {
        use model::CurveCarrier as From;
        let (index, c) = self.ids.curves.of(&self.m.curves, id)?;
        let whole = |curve| Some(Carried::Curve { curve, periodic: false });
        Ok(match &c.carrier {
            From::Line { origin, direction } => {
                unit(*direction).ok_or_else(|| refused(format!("line {id} has no direction")))?;
                Some(Carried::Line { origin: self.point(*origin)?, direction: *direction })
            }
            From::Circle { frame, radius } => whole(Curve::Circle { frame: self.frame(frame)?, radius: self.size(*radius, "a circle's radius")? }),
            From::Ellipse { frame, major, minor } => whole(Curve::Ellipse {
                frame: self.frame(frame)?,
                radii: [self.size(*major, "an ellipse's radius")?, self.size(*minor, "an ellipse's radius")?],
            }),
            From::Parabola { frame, focal } => {
                let f = self.frame(frame)?;
                Some(Carried::Parabola {
                    vertex: f.origin,
                    axis: cross(f.x_axis, f.y_axis),
                    x: f.x_axis,
                    focal: self.size(*focal, "a parabola's focal distance")?,
                })
            }
            From::Hyperbola { frame, major, minor } => {
                let f = self.frame(frame)?;
                let radii = [self.size(*major, "a hyperbola's radius")?, self.size(*minor, "a hyperbola's radius")?];
                Some(Carried::Hyperbola { centre: f.origin, axis: cross(f.x_axis, f.y_axis), x: f.x_axis, radii })
            }
            From::Nurbs(n) => Some(Carried::Curve { curve: self.spline(n, false)?, periodic: n.periodic }),
            From::NurbsWeighted(n) => Some(Carried::Curve { curve: self.spline(n, true)?, periodic: n.periodic }),
            From::Form(f) => Some(match self.exact(index, f)? {
                Ok((curve, net)) => Carried::Form { curve, net },
                Err(_) => Carried::Curve { curve: self.spline(&f.net, f.weighted)?, periodic: f.net.periodic },
            }),
            From::Polyline { points } => whole(Curve::Polyline { points: points.iter().map(|p| self.point(*p)).collect::<Result<_>>()? }),
            From::Degenerate { .. } => None,
            From::Placed { basis, placement } => {
                if depth >= MAX_PLACEMENTS {
                    return Err(refused(format!("curve {id} is under more than {MAX_PLACEMENTS} placements")));
                }
                let motion = self.rigid(placement, "a curve's placement")?;
                match self.curve(basis, depth + 1)? {
                    None => None,
                    Some(Carried::Curve { curve, periodic }) => Some(Carried::Curve { curve: placed_curve(&motion, &curve)?, periodic }),
                    Some(Carried::Form { curve, net }) => {
                        Some(Carried::Form { curve: placed_curve(&motion, &curve)?, net: placed_curve(&motion, &net)? })
                    }
                    Some(Carried::Line { origin, direction }) => {
                        Some(Carried::Line { origin: motion.point(origin), direction: motion.direction(direction) })
                    }
                    Some(Carried::Parabola { vertex, axis, x, focal }) => {
                        Some(Carried::Parabola { vertex: motion.point(vertex), axis: motion.direction(axis), x: motion.direction(x), focal })
                    }
                    Some(Carried::Hyperbola { centre, axis, x, radii }) => {
                        Some(Carried::Hyperbola { centre: motion.point(centre), axis: motion.direction(axis), x: motion.direction(x), radii })
                    }
                }
            }
            From::Other { kind } => return Err(refused(format!("curve {id} is a {kind}, which solidcore does not read"))),
        })
    }

    /// A curve over an edge's `interval` on it as the record takes it, the interval there, and the
    /// model's parameter as the record's (`None` where the record's edge is on another one).
    pub(super) fn bounded(&self, carried: Carried, [a, b]: [f64; 2]) -> Result<(Curve, [f64; 2], Option<Param>)> {
        if !(a.is_finite() && b.is_finite() && a < b) {
            return Err(refused(format!("an edge from {a} to {b} on its curve")));
        }
        let (i, same) = ([a, b], Some(Param { scale: 1.0, shift: 0.0 }));
        Ok(match carried {
            // One of a line's parameter goes the direction's length, in the model's unit; the
            // record's runs 0 to 1.
            Carried::Line { origin, direction } => {
                let [start, end] = [a, b].map(|t| along(origin, direction, t * self.mm));
                let param = Param { scale: 1.0 / (b - a), shift: -a / (b - a) };
                if !start.iter().chain(&end).chain([&param.scale, &param.shift]).all(|x| x.is_finite()) {
                    return Err(refused(format!("an edge from {a} to {b} on a line of direction {direction:?}, which is not finite")));
                }
                (Curve::Line { start, end }, [0.0, 1.0], Some(param))
            }
            Carried::Form { curve, net } => {
                let [a, b] = on_exact(&curve, &net, i).ok_or_else(|| refused(format!("an edge from {a} to {b} on its curve's net")))?;
                match curve {
                    Curve::Line { start, end } => {
                        let d = super::sub(end, start);
                        (Curve::Line { start: along(start, d, a), end: along(start, d, b) }, [0.0, 1.0], None)
                    }
                    curve => (curve, [a, b], None),
                }
            }
            Carried::Curve { curve, periodic: true } => {
                let (curve, i) = periodic_edge(curve, i).map_err(refused)?;
                (curve, i, None)
            }
            Carried::Curve { curve, periodic: false } => {
                let conic = matches!(curve, Curve::Circle { .. } | Curve::Ellipse { .. });
                (between_corners(curve, i), i, if conic { None } else { same })
            }
            Carried::Parabola { vertex, axis, x, focal } => (parabola_curve(vertex, axis, x, focal, i), i, same),
            Carried::Hyperbola { centre, axis, x, radii } => (hyperbola_curve(centre, axis, x, radii, i), i, None),
        })
    }

    /// The profile of a swept surface.
    fn profile(&self, id: &str) -> Result<Curve> {
        let carried = self.curve(id, 0)?.ok_or_else(|| refused(format!("the profile {id} has no length")))?;
        carried.whole().ok_or_else(|| refused(format!("the profile {id} is a parabola or hyperbola without its extent")))
    }

    /// Surface `id`, and whether it is an extrusion.
    fn surface(&self, id: &str, depth: usize) -> Result<(OnSurface, bool)> {
        use model::SurfaceCarrier as From;
        let (_, s) = self.ids.surfaces.of(&self.m.surfaces, id)?;
        let record = |s| (OnSurface::Record(s), false);
        Ok(match &s.carrier {
            From::Plane { frame } => {
                let f = self.frame(frame)?;
                record(Surface::Plane { origin: f.origin, u_axis: f.x_axis, v_axis: f.y_axis })
            }
            From::Cylinder { frame, radius } => {
                record(Surface::Cylinder { frame: self.frame(frame)?, radius: self.size(*radius, "a cylinder's radius")? })
            }
            From::Cone { frame, radius, half_angle } => {
                let mut f = self.frame(frame)?;
                let radius = self.length(*radius, "a cone's radius")?;
                if !(half_angle.abs() < std::f64::consts::FRAC_PI_2) {
                    return Err(refused(format!("a cone's half angle is {half_angle}")));
                }
                if *half_angle == 0.0 {
                    // A cone of no angle is the cylinder over its section.
                    record(Surface::Cylinder { frame: f, radius: self.size(radius / self.mm, "a cone of no angle's radius")? })
                } else {
                    if *half_angle < 0.0 {
                        // One narrowing along its axis widens the other way: turned over about x.
                        f.y_axis = f.y_axis.map(|y| -y);
                    }
                    (OnSurface::Swept(SweptSurface::Cone { frame: f, radius, half_angle: half_angle.abs() }), false)
                }
            }
            From::Sphere { frame, radius } => record(Surface::Sphere { frame: self.frame(frame)?, radius: self.size(*radius, "a sphere's radius")? }),
            From::Torus { frame, major, minor } => {
                let f = self.frame(frame)?;
                let (major, minor) = (self.length(*major, "a torus's radius")?, self.size(*minor, "a torus's tube radius")?);
                if major > minor {
                    record(Surface::Torus { frame: f, major_radius: major, minor_radius: minor, tube_start: 0.0 })
                } else {
                    // The tube reaches the axis: its circle turned about the axis, as the STEP
                    // reader reads one, with the same normal. The face's boundary keeps the sheet.
                    let axis = cross(f.x_axis, f.y_axis);
                    let circle = Frame { origin: along(f.origin, f.x_axis, major), x_axis: f.x_axis, y_axis: axis };
                    let profile = Curve::Circle { frame: circle, radius: minor };
                    (OnSurface::Swept(SweptSurface::Revolution { profile, origin: f.origin, axis }), false)
                }
            }
            From::Nurbs(n) => record(self.net(id, n, false)?),
            From::NurbsWeighted(n) => record(self.net(id, n, true)?),
            // Its net; what it is comes back once the body stands ([`Reader::definitions`]).
            From::Defined(d) => record(self.net(id, &d.net, d.weighted)?),
            From::Extrusion { profile, vector } => {
                let direction = unit(*vector).ok_or_else(|| refused("an extrusion along nothing"))?;
                (OnSurface::Swept(SweptSurface::LinearSweep { profile: self.profile(profile)?, direction }), true)
            }
            From::Revolution { profile, origin, axis } => {
                let axis = unit(*axis).ok_or_else(|| refused("a revolution without an axis"))?;
                (OnSurface::Swept(SweptSurface::Revolution { profile: self.profile(profile)?, origin: self.point(*origin)?, axis }), false)
            }
            From::Placed { basis, placement } => {
                if depth >= MAX_PLACEMENTS {
                    return Err(refused(format!("surface {id} is under more than {MAX_PLACEMENTS} placements")));
                }
                let motion = self.rigid(placement, "a surface's placement")?;
                let (basis, extruded) = self.surface(basis, depth + 1)?;
                (placed_surface(&motion, basis)?, extruded)
            }
            From::Other { kind } => return Err(refused(format!("surface {id} is a {kind}, which solidcore does not read"))),
        })
    }
}

/// `f` as the record has one, its x axis made square to its axis.
pub(super) fn frame(f: &model::Frame, mm: f64) -> Result<Frame> {
    let z = unit(f.axis).ok_or_else(|| refused("a frame without an axis"))?;
    let x = unit(f.x).ok_or_else(|| refused("a frame without an x axis"))?;
    let across = along(x, z, -dot(x, z));
    if !(dot(across, across) > 1e-18) {
        return Err(refused("a frame whose x axis is along its z axis"));
    }
    let x_axis = unit(across).ok_or_else(|| refused("a frame without an x axis"))?;
    let origin = f.origin.map(|x| x * mm);
    if !origin.iter().all(|x| x.is_finite()) {
        return Err(refused("a point that is not finite"));
    }
    Ok(Frame { origin, x_axis, y_axis: cross(z, x_axis) })
}

/// A placement in a unit of `mm` as a motion in millimetres; `None` for one that scales, shears or
/// reflects.
pub(super) fn rigid(p: &model::Placement, mm: f64) -> Option<Rigid> {
    let [x, y, z] = p.rows;
    let columns = [[x[0], y[0], z[0], 0.0], [x[1], y[1], z[1], 0.0], [x[2], y[2], z[2], 0.0], [x[3] * mm, y[3] * mm, z[3] * mm, 1.0]];
    Rigid::of_matrix(&columns)
}

/// Whether `knots` fit `points` control points at `degree`, rise, and are held at both ends: a
/// spline the record takes as it is.
fn clamped(knots: &[f64], degree: usize, points: usize) -> bool {
    let ends = |k: &[f64]| k.windows(2).all(|w| matches!(w, [a, b] if a == b));
    degree >= 1
        && points > degree
        && knots.len() == points + degree + 1
        && knots.iter().all(|k| k.is_finite())
        && knots.windows(2).all(|w| matches!(w, [a, b] if a <= b))
        && knots.get(..=degree).is_some_and(ends)
        && knots.get(points..).is_some_and(ends)
        && knots.get(degree) < knots.get(points)
}

/// A frame whose angles run the other way.
fn turned_over(f: &Frame) -> Frame {
    Frame { y_axis: f.y_axis.map(|y| -y), ..*f }
}

/// The `interval` of `net` on the line, circle or ellipse `curve` it is: its angles, forward, or
/// how far along the line's own piece.
fn on_exact(curve: &Curve, net: &Curve, interval: [f64; 2]) -> Option<[f64; 2]> {
    let Curve::Line { start, end } = curve else { return curve_interval(curve, Some(net), interval) };
    let (net, d) = (CurveEval::new(net).ok()?, super::sub(*end, *start));
    let at = |t: f64| net.point(t).map(|p| dot(super::sub([p.x, p.y, p.z], *start), d) / dot(d, d));
    Some([at(interval[0])?, at(interval[1])?])
}

pub(super) fn named(what: &str, id: &str, e: KernelError) -> KernelError {
    match e {
        KernelError::Invalid(m) => KernelError::Invalid(format!("{m} ({what} {id})")),
        other => other,
    }
}

fn placed_curve(motion: &Rigid, c: &Curve) -> Result<Curve> {
    motion.curve(c).ok_or_else(|| refused("a placement that does not move its curve exactly"))
}

fn placed_surface(motion: &Rigid, s: OnSurface) -> Result<OnSurface> {
    Ok(match s {
        OnSurface::Record(s) => OnSurface::Record(motion.surface(&s).ok_or_else(|| refused("a placement that does not move its surface exactly"))?),
        OnSurface::Swept(SweptSurface::Cone { frame, radius, half_angle }) => {
            let frame = Frame { origin: motion.point(frame.origin), x_axis: motion.direction(frame.x_axis), y_axis: motion.direction(frame.y_axis) };
            OnSurface::Swept(SweptSurface::Cone { frame, radius, half_angle })
        }
        OnSurface::Swept(SweptSurface::Revolution { profile, origin, axis }) => OnSurface::Swept(SweptSurface::Revolution {
            profile: placed_curve(motion, &profile)?,
            origin: motion.point(origin),
            axis: motion.direction(axis),
        }),
        OnSurface::Swept(SweptSurface::LinearSweep { profile, direction }) => {
            OnSurface::Swept(SweptSurface::LinearSweep { profile: placed_curve(motion, &profile)?, direction: motion.direction(direction) })
        }
    })
}

/// One region being assembled.
struct Builder<'r, 'm, 't> {
    r: &'r Reader<'m>,
    asm: Assembly<'t>,
    /// Model vertex → the assembly's.
    vertices: HashMap<usize, u32>,
    /// Model vertex → the one it is the same as: the other end of an edge of no length.
    one_with: HashMap<usize, usize>,
    /// Model edge → what it is in the assembly.
    edges: HashMap<usize, EdgeIs>,
}

/// A loop as the assembly takes it: its bound, and a pcurve or none for each use.
type BoundUses = (Bound, Vec<Option<Curve2>>);

impl<'m> Builder<'_, 'm, '_> {
    /// The two ends of each edge of no length in the region's loops made one vertex. Ends apart
    /// stay apart, and the edge is refused when it is read. What is listed twice is refused before it
    /// is walked again, so this is as much work as the model is large.
    fn join_collapsed(&mut self, shells: &[&'m model::Shell]) -> Result<()> {
        let r = self.r;
        let mut seen = Used::default();
        for (shell, id) in shells.iter().flat_map(|s| s.faces.iter().map(move |f| (s, f))) {
            let (_, face) = r.ids.faces.of(&r.m.faces, id)?;
            once(&mut seen.faces, "face", id, &face.shell, &shell.id)?;
            for l in loops_of(face).0 {
                let (_, of) = r.ids.loops.of(&r.m.loops, l)?;
                once(&mut seen.loops, "loop", l, &of.face, &face.id)?;
                let model::Boundary::Ring(ring) = &of.boundary else { continue };
                for c in ring.iter().take(MAX_LOOP) {
                    let (_, coedge) = r.ids.coedges.of(&r.m.coedges, looked(c))?;
                    let (_, edge) = r.ids.edges.of(&r.m.edges, &coedge.edge)?;
                    if !r.collapses(edge)? {
                        continue;
                    }
                    let (a, b) = (self.root(r.ids.vertices.get(&edge.start)?), self.root(r.ids.vertices.get(&edge.end)?));
                    if a != b && self.apart(a, b)? <= self.asm.tolerance() {
                        self.one_with.insert(b, a);
                    }
                }
            }
        }
        Ok(())
    }

    fn root(&mut self, v: usize) -> usize {
        let mut root = v;
        while let Some(&to) = self.one_with.get(&root) {
            root = to;
        }
        // Every vertex on the way points at the root, so a chain is walked once.
        let mut at = v;
        while at != root {
            at = self.one_with.insert(at, root).unwrap_or(root);
        }
        root
    }

    fn place(&self, v: usize) -> Result<P3> {
        let vertex = self.r.m.vertices.get(v).ok_or_else(|| refused("no such vertex"))?;
        self.r.point(vertex.point)
    }

    fn apart(&self, a: usize, b: usize) -> Result<f64> {
        let d = super::sub(self.place(a)?, self.place(b)?);
        Ok(dot(d, d).sqrt())
    }

    /// A stated tolerance in millimetres where it is above the region's, else 0.
    fn beyond(&self, tolerance: Option<f64>, what: &str) -> Result<f64> {
        let t = self.r.length(tolerance.unwrap_or(0.0), what)?;
        Ok(if t > self.asm.tolerance() { t } else { 0.0 })
    }

    fn vertex(&mut self, id: &str) -> Result<u32> {
        let v = self.r.ids.vertices.get(id)?;
        let v = self.root(v);
        if let Some(made) = self.vertices.get(&v) {
            return Ok(*made);
        }
        let made = self.asm.add_vertex(self.place(v)?).map_err(refused)?;
        let stated = self.r.m.vertices.get(v).and_then(|x| x.tolerance);
        let t = self.beyond(stated, "a vertex's tolerance")?;
        if t > 0.0 {
            self.asm.hold_deviation(&Bound::Vertex(made), t).map_err(refused)?;
        }
        self.vertices.insert(v, made);
        Ok(made)
    }

    fn edge(&mut self, id: &str) -> Result<EdgeIs> {
        let (index, edge) = self.r.ids.edges.of(&self.r.m.edges, id)?;
        if let Some(made) = self.edges.get(&index) {
            return Ok(*made);
        }
        let ends = [self.vertex(&edge.start)?, self.vertex(&edge.end)?];
        let (curve, interval) = match &edge.carrier {
            model::EdgeCarrier::Free | model::EdgeCarrier::Endpoints(_) => (None, None),
            model::EdgeCarrier::Curve(c) => (self.r.curve(c, 0)?, None),
            model::EdgeCarrier::Bounded { curve, interval } => (self.r.curve(curve, 0)?, Some(*interval)),
        };
        let made = match curve {
            None if ends[0] == ends[1] => EdgeIs::Point(ends[0]),
            None => return Err(refused("an edge without a curve between two vertices apart")),
            Some(curve) => {
                let (index, along, param) = self.add_edge(index as u64, curve, interval, ends)?;
                let t = self.beyond(edge.tolerance, "an edge's tolerance")?;
                if t > 0.0 {
                    self.asm.hold_deviation(&Bound::Edges(vec![(index, true)]), t).map_err(refused)?;
                }
                EdgeIs::Edge { index, along, param }
            }
        };
        self.edges.insert(index, made);
        Ok(made)
    }

    #[allow(clippy::type_complexity)]
    fn add_edge(
        &mut self,
        origin: u64,
        carried: Carried,
        interval: Option<[f64; 2]>,
        ends: [u32; 2],
    ) -> Result<(u32, bool, Option<(Param, [f64; 2])>)> {
        let Some(interval) = interval else {
            // Where the model gives no parameters, the vertices say where the edge is.
            let curve = carried.whole().ok_or_else(|| refused("an edge on a parabola or hyperbola without its parameters"))?;
            let (e, along) = self.asm.add_edge_on(origin, curve, ends).map_err(refused)?;
            return Ok((e, along, None));
        };
        let (curve, interval, param) = self.r.bounded(carried, interval)?;
        let (e, along) = self.asm.add_edge(origin, curve, interval, ends).map_err(refused)?;
        Ok((e, along, param.map(|p| (p, interval))))
    }

    /// Face `face` in the assembly, and the side of its surface it is.
    fn face(&mut self, index: usize, face: &'m model::Face, used: &mut Used<'m>, extrusions: &mut Vec<usize>) -> Result<(u32, bool)> {
        let origin = index as u64;
        let (surface, extruded) = self.r.surface(&face.surface, 0)?;
        let (loops, outer) = loops_of(face);
        if loops.len() > MAX_BOUNDS {
            return Err(refused(format!("more than {MAX_BOUNDS} loops")));
        }
        if loops.is_empty() && !matches!(surface, OnSurface::Record(Surface::Sphere { .. })) {
            return Err(refused("no boundary, on a surface that is not a whole sphere"));
        }
        // The model's pcurves are taken where its chart is the record's (u, v).
        let charted = self.r.m.units == model::LengthUnit::Millimetre
            && matches!(
                self.r.ids.surfaces.of(&self.r.m.surfaces, &face.surface)?.1.carrier,
                model::SurfaceCarrier::Plane { .. }
                    | model::SurfaceCarrier::Nurbs(_)
                    | model::SurfaceCarrier::NurbsWeighted(_)
                    | model::SurfaceCarrier::Defined(_)
            );
        let mut bounds: Vec<BoundUses> = Vec::with_capacity(loops.len());
        for id in loops {
            bounds.push(self.bound(id, face, charted, used).map_err(|e| named("loop", id, e))?);
        }
        let t = self.beyond(face.tolerance, "a face's tolerance")?;
        if t > 0.0 {
            // The record has no tolerance of a face's own: its edges hold it.
            for (bound, _) in &bounds {
                self.asm.hold_deviation(bound, t).map_err(refused)?;
            }
        }
        let (surface, reversed) = match surface {
            OnSurface::Record(s) => (s, false),
            OnSurface::Swept(s) => {
                let about: Vec<Bound> = bounds.iter().map(|(b, _)| b.clone()).collect();
                self.asm.swept_surface(&s, &about).map_err(refused)?
            }
        };
        // An extruded line or circle is the plane or cylinder it is; any other is its spline.
        if extruded && matches!(surface, Surface::Spline { .. } | Surface::RationalSpline { .. }) {
            extrusions.push(index);
        }
        // The record's loops run about its surface's own normal.
        let side = (face.sense == model::Sense::Forward) != reversed;
        if !side {
            for (bound, pcurves) in &mut bounds {
                if let Bound::Edges(uses) = bound {
                    uses.reverse();
                    uses.iter_mut().for_each(|u| u.1 = !u.1);
                    pcurves.reverse();
                }
            }
        }
        let given = bounds.iter().any(|(_, p)| p.iter().any(Option::is_some));
        let pcurves = bounds.iter().filter(|(b, _)| matches!(b, Bound::Edges(_))).map(|(_, p)| p.clone()).collect();
        let bounds = bounds.into_iter().map(|(b, _)| b).collect();
        let made = if given {
            self.asm.add_face_with_pcurves(origin, surface, bounds, outer, side, pcurves)
        } else {
            self.asm.add_face(origin, surface, bounds, outer, side)
        };
        Ok((made.map_err(refused)?, side))
    }

    /// Loop `id` in traversal order, its edges of no length left out; a loop of nothing else, or
    /// of a vertex, is that vertex.
    fn bound(&mut self, id: &'m str, face: &model::Face, charted: bool, used: &mut Used<'m>) -> Result<BoundUses> {
        let r = self.r;
        let (_, l) = r.ids.loops.of(&r.m.loops, id)?;
        once(&mut used.loops, "loop", id, &l.face, &face.id)?;
        let ring = match &l.boundary {
            model::Boundary::Vertex(v) => return Ok((Bound::Vertex(self.vertex(v)?), Vec::new())),
            model::Boundary::Ring(ring) => ring,
        };
        if ring.len() > MAX_LOOP {
            return Err(refused(format!("more than {MAX_LOOP} edges")));
        }
        let (mut uses, mut pcurves, mut point) = (Vec::with_capacity(ring.len()), Vec::with_capacity(ring.len()), None);
        for c in ring {
            let (_, coedge) = r.ids.coedges.of(&r.m.coedges, c)?;
            once(&mut used.coedges, "coedge", c, &coedge.owner_loop, &l.id)?;
            match self.edge(&coedge.edge).map_err(|e| named("edge", &coedge.edge, e))? {
                EdgeIs::Point(v) => point = Some(v),
                EdgeIs::Edge { index, along, param } => {
                    uses.push((index, (coedge.sense == model::Sense::Forward) == along));
                    pcurves.push(match (&coedge.pcurve, param) {
                        (Some(p), Some((param, interval))) if charted => pcurve(p, param, interval).map_err(|e| named("coedge", c, e))?,
                        _ => None,
                    });
                }
            }
        }
        match (uses.is_empty(), point) {
            (false, _) => Ok((Bound::Edges(uses), pcurves)),
            (true, Some(v)) => Ok((Bound::Vertex(v), Vec::new())),
            (true, None) => Err(refused("no edges")),
        }
    }
}

/// A face's loops, and which of them the model says is the outer one.
pub(super) fn loops_of(face: &model::Face) -> (Vec<&String>, Option<usize>) {
    match &face.loops {
        model::FaceLoops::Unspecified(loops) => (loops.iter().collect(), None),
        model::FaceLoops::Classified { outer, inner } => (std::iter::once(outer).chain(inner).collect(), Some(0)),
    }
}

/// A model pcurve over the record edge's `interval`, its parameter through `param`; `None` where
/// it does not run over just that interval, or is a conic's (the assembly then makes its own from
/// the edge and the surface).
fn pcurve(p: &model::Pcurve, param: Param, interval: [f64; 2]) -> Result<Option<Curve2>> {
    let finite = |points: &[[f64; 2]]| points.iter().flatten().all(|x| x.is_finite());
    match p {
        model::Pcurve::Circle { .. } | model::Pcurve::Ellipse { .. } => Ok(None),
        model::Pcurve::Line { origin, direction } => {
            let [a, b] = interval;
            let at = |t: f64| {
                let t = (t - param.shift) / param.scale;
                [origin[0] + t * direction[0], origin[1] + t * direction[1]]
            };
            let points = vec![at(a), at(b)];
            if !finite(&points) {
                return Err(refused("a pcurve that is not finite"));
            }
            Ok(Some(Curve2::Spline { knots: vec![a, a, b, b], points }))
        }
        model::Pcurve::Nurbs(n) | model::Pcurve::NurbsWeighted(n) => {
            let degree = n.degree as usize;
            if degree < 1 || n.points.len() <= degree || n.knots.len() != n.points.len() + degree + 1 || !finite(&n.points) {
                return Err(refused("a pcurve whose degree, knots and points do not go together"));
            }
            let mut knots: Vec<f64> = n.knots.iter().map(|t| param.at(*t)).collect();
            if knots.windows(2).any(|w| !matches!(w, [a, b] if a <= b)) {
                return Err(refused("a pcurve whose knots do not ascend"));
            }
            let near = SAME_INTERVAL * interval[0].abs().max(interval[1].abs()).max(1.0);
            let last = knots.len() - degree - 1;
            // The edge's own ends, to the last bit, where the pcurve's are those to rounding.
            for (end, ends) in [(interval[0], 0..degree + 1), (interval[1], last..knots.len())] {
                for k in knots.get_mut(ends).into_iter().flatten() {
                    if (*k - end).abs() > near {
                        return Ok(None);
                    }
                    *k = end;
                }
            }
            // A knot of its own that close to an end may now be past it.
            if knots.windows(2).any(|w| w[0] > w[1]) {
                return Ok(None);
            }
            match &n.weights {
                None => Ok(Some(Curve2::Spline { knots, points: n.points.clone() })),
                Some(w) if w.len() == n.points.len() && w.iter().all(|w| w.is_finite() && *w > 0.0) => {
                    let weighted = matches!(p, model::Pcurve::NurbsWeighted(_));
                    let stored = |x: f64, w: f64| if weighted { x } else { x * w };
                    let homogeneous = n.points.iter().zip(w).map(|(p, w)| [stored(p[0], *w), stored(p[1], *w), *w]).collect();
                    Ok(Some(Curve2::RationalSpline { knots, homogeneous }))
                }
                Some(_) => Err(refused("a pcurve's weights")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rational_pcurve_is_read_with_its_points_stated_either_way() {
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let (points, weights) = (vec![[1.0, 0.0], [3.0, 5.0], [0.0, 1.0]], vec![1.0, 0.5, 2.0]);
        let times = vec![[1.0, 0.0], [1.5, 2.5], [0.0, 2.0]];
        let of = |points| model::NurbsPcurve { degree: 2, knots: knots.clone(), points, weights: Some(weights.clone()) };
        for made in [model::Pcurve::Nurbs(of(points)), model::Pcurve::NurbsWeighted(of(times.clone()))] {
            let read = pcurve(&made, Param { scale: 1.0, shift: 0.0 }, [0.0, 1.0]).unwrap();
            let Some(Curve2::RationalSpline { knots: on, homogeneous }) = read else { panic!("{made:?} read as {read:?}") };
            assert_eq!(on, knots);
            let want: Vec<[f64; 3]> = times.iter().zip(&weights).map(|(p, w)| [p[0], p[1], *w]).collect();
            assert_eq!(homogeneous, want, "{made:?}");
        }
    }

    #[test]
    fn a_pcurve_with_a_knot_beside_its_end_is_not_taken() {
        // Its end is 5e-10 past the edge's, and brought onto that. A knot of its own half way
        // between the two would then be after its end.
        let at = |inner: f64| {
            let knots = vec![0.0, 0.0, inner, 1.0 + 5e-10, 1.0 + 5e-10];
            let points = vec![[0.0, 0.0], [0.5, 1.0], [1.0, 1.0]];
            let made = model::Pcurve::Nurbs(model::NurbsPcurve { degree: 1, knots, points, weights: None });
            pcurve(&made, Param { scale: 1.0, shift: 0.0 }, [0.0, 1.0]).unwrap()
        };
        assert!(at(1.0 + 2.5e-10).is_none(), "the assembly makes its own");
        let Some(Curve2::Spline { knots, .. }) = at(0.5) else { panic!("a spline") };
        assert_eq!(knots, [0.0, 0.0, 0.5, 1.0, 1.0]);
    }
}
