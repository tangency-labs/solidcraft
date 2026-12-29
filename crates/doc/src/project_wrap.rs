//! A flat sketch wrapped at its true size round a face that unrolls without stretching: a cylinder's, a
//! cone's, or a spline's with a straight line through every point
//! ([`LinkSource::WrappedOnFace`]). Which curves are wrapped, onto which face and where on it is
//! read here; the curves are the kernel's ([`crate::kernel::developables::wrap_curves`]).
//!
//! The face, and the edge or vertex the place follows, are found by the names the link keeps, and by
//! nothing else: the points in it are where they were picked, which only [`pick_wrap`] reads, for the
//! command that makes or edits the wrap (#43476). A name that finds nothing, or several things, loses
//! the wrap and asks for the pick again. What else says where the sketch lies is the link's
//! place, which only the command writes: a radius changed and changed back gives the first curves
//! again. Where on the face that is, is worked out in [`cad_geom::flat_place`].
//!
//! A spline face has no axis that would say what lies level with the sketch, or which side looks its way:
//! there the place is always a corner, a sketch point, or an edge along one of its straight lines
//! ([`Lies::Wall`]). Whether it unrolls is the kernel's to prove.

use super::round_face;
use crate::eval::{CurveChain, ModelState, SolvedSketch};
use crate::kernel::FaceSurface;
use crate::kernel::developables::{DevelopRefused, FlatPlace, StraightLine, WrapRefused, Wrapped, ruling_at, wrap_curves};
use crate::kernel::query::Query;
use crate::{DocError, ModelBody, Result, name_lookup, naming};
use cad_geom::flat_place::{EdgeGives, FlatPose, SideBy, along_up, height_of, looks_inward, on_side, upward};
use cad_geom::helix::RoundSurface;
use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::brep::Surface;
use solidcraft_sketch::{CurveKind, Link, LinkKind, LinkSource, WireCurve, WrapSide};

/// Most sketch curves one wrap takes: a long text's outlines.
const MAX_WRAPPED_CURVES: usize = 5000;

/// How far short of a whole turn still counts as one (radians).
const MET: f64 = 1e-6;

/// A sketch wrapped round a face, as its link resolves it.
#[derive(Clone, Debug)]
pub struct FaceWrap {
    /// The link's source as found again: the body named, the face's point on it, and the sketch
    /// curves each 3D curve comes from.
    pub source: LinkSource,
    /// Each 3D curve's points, for display.
    pub wires: Vec<Vec<Vec3>>,
    /// Each 3D curve's exact pieces, end to end.
    pub exact: Vec<Vec<WireCurve>>,
    /// How far round the face the curves reach together, in turns; none on a spline face that doesn't
    /// close on itself, which has no turns.
    pub turns: Option<f64>,
    /// At most how far a curve lies from the exact image of the sketch's, mm.
    pub bound: f64,
    /// The curves of the sketch that were not wrapped: construction and 3D curves.
    pub left_out: Vec<String>,
    /// What to say of the curves: that they reach a whole turn or more, and can lie over each other.
    pub notes: Vec<String>,
    /// The pieces of the face, on its body.
    faces: Vec<usize>,
}

impl FaceWrap {
    /// Whether the curves run past the edges of the face, all its pieces together, on the same surface, at a point they
    /// are drawn through.
    pub fn past_face(&self, st: &ModelState) -> bool {
        let LinkSource::WrappedOnFace { body, .. } = &self.source else { return false };
        let Some(target) = st.body(body) else { return false };
        let accept = (target.body.size() * 1e-5).max(1e-5);
        let query = Query::of(&target.body);
        self.wires.iter().flatten().any(|p| !self.faces.iter().any(|face| query.face_contains(*face, *p, accept)))
    }
}

/// The names a wrap's link keeps its picks by: of the face, and of the edge or vertex its place
/// follows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WrapNames {
    pub face: Option<String>,
    pub edge: Option<String>,
    pub vertex: Option<String>,
}

impl WrapNames {
    #[must_use]
    pub fn of(link: &Link) -> WrapNames {
        WrapNames { face: link.face_name.clone(), edge: link.edge_name.clone(), vertex: link.vertex_name.clone() }
    }

    pub fn keep_in(self, link: &mut Link) {
        (link.face_name, link.edge_name, link.vertex_name) = (self.face, self.edge, self.vertex);
    }
}

/// Why a wrap can't be made.
#[derive(Debug)]
pub(super) enum WrapFailed {
    /// A pick finds nothing any more, or does not say where the sketch lies: only a new pick helps.
    Asks {
        /// What is wrong, naming the pick: `the edge the sketch wrapped round `Bar` is placed by is gone`.
        wrong: String,
        /// The name that finds nothing; empty where it is no name that fails.
        name: String,
        /// What to do.
        then: &'static str,
        /// The sentence for one who is just making the wrap, where that can meet this: there is none
        /// to edit yet, and a point given found the pick.
        making: Option<String>,
    },
    /// Anything else, with the picks as they should be.
    Refused(DocError),
}

impl WrapFailed {
    /// The whole sentence, the lost pick made by the features `from`.
    pub(super) fn sentence(&self, from: &[String]) -> String {
        match self {
            WrapFailed::Asks { wrong, then, .. } if from.is_empty() => format!("{wrong}: {then}"),
            WrapFailed::Asks { wrong, then, .. } => format!("{wrong} (made by {}): {then}", from.join(", ")),
            WrapFailed::Refused(e) => e.to_string(),
        }
    }
}

impl From<DocError> for WrapFailed {
    fn from(e: DocError) -> Self {
        WrapFailed::Refused(e)
    }
}

/// For a command, which has just picked what the wrap is made of.
impl From<WrapFailed> for DocError {
    fn from(e: WrapFailed) -> Self {
        match e {
            WrapFailed::Asks { making: Some(making), .. } => DocError::Invalid(making),
            WrapFailed::Asks { .. } => DocError::Invalid(e.sentence(&[])),
            WrapFailed::Refused(e) => e,
        }
    }
}

const PICK_FACE: &str = "edit the wrap and pick the face again, or undo what removed it";
const PICK_ANCHOR: &str = "edit the wrap and pick another corner, edge or sketch point, or undo what removed it";
const PLACE_IT: &str = "edit the wrap and pick a corner, an edge or a sketch point to place it by";

fn asks(wrong: String, name: &str, then: &'static str) -> WrapFailed {
    WrapFailed::Asks { wrong, name: name.into(), then, making: None }
}

/// The place itself does not lie on the face.
fn misplaced(wrong: String, making: String) -> WrapFailed {
    WrapFailed::Asks { wrong, name: String::new(), then: PLACE_IT, making: Some(making) }
}

/// What a sketch is wrapped round.
enum Lies {
    /// A cylinder or a cone, about its axis.
    Round(RoundSurface),
    /// A spline surface: straight along its lines, which need not be parallel, where it unrolls.
    Wall(Box<Surface>),
}

/// A face to wrap round, found on a body: all the pieces it is in, on one surface.
struct RoundFace<'a> {
    target: &'a ModelBody,
    faces: Vec<usize>,
    surface: Lies,
    /// A point of it, and its outward direction there.
    outward: (Vec3, Vec3),
}

/// The spline surface of face `face` of `b`, where it is held as one.
fn spline_surface(b: &ModelBody, face: usize) -> Option<Surface> {
    let exact = b.body.face_exact(face)?;
    matches!(exact.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }).then_some(exact.surface)
}

/// `faces` of `target` as one face to wrap round; none where they are not all on one surface, or it is not
/// a cylinder, a cone or a spline.
fn as_round(target: &ModelBody, faces: Vec<usize>) -> Result<Option<RoundFace<'_>>> {
    let Some((first, rest)) = faces.split_first() else { return Ok(None) };
    let on = crate::kernel::face_surface(&target.body, *first);
    let surface = match on {
        Some(FaceSurface::Cylinder { origin, axis, radius }) => Lies::Round(RoundSurface::cylinder(origin.into(), axis.vec().into(), radius)),
        Some(FaceSurface::Cone { apex, axis, half_angle }) => Lies::Round(RoundSurface::cone(apex.into(), axis.vec().into(), half_angle)),
        Some(_) => return Ok(None),
        None => match spline_surface(target, *first) {
            Some(wall) => Lies::Wall(Box::new(wall)),
            None => return Ok(None),
        },
    };
    if !rest.is_empty() {
        let (region, tol) = (target.body.exact_bounds()?, tolerance(target));
        let same = |face: &usize| match &on {
            Some(on) => crate::kernel::face_surface(&target.body, *face).is_some_and(|other| crate::kernel::same_surface(on, &other, tol, &region)),
            None => {
                let both = target.body.face_exact(*first).zip(target.body.face_exact(*face));
                both.is_some_and(|(a, b)| crate::kernel::same_exact_surface(&a, &b, tol))
            }
        };
        if !rest.iter().all(same) {
            return Ok(None);
        }
    }
    let query = Query::of(&target.body);
    let spot = naming::face_spot(target, *first).map(|spot| spot.point);
    let outward = spot.and_then(|spot| {
        // The spot is in the face's mesh, a little off a curved face: its nearest point is on it.
        let (near, reach) = match &on {
            Some(on) => (on.nearest(spot).unwrap_or(spot), tolerance(target).max(1e-6)),
            None => (spot, target.body.size()),
        };
        let uv = query.face_uv(*first, near, reach)?;
        let at = if on.is_some() { near } else { query.face_point(*first, uv)? };
        Some((at, query.face_normal(*first, uv)?))
    });
    let outward = outward.ok_or_else(|| DocError::Invalid("the face can't be read".into()))?;
    Ok(Some(RoundFace { target, faces, surface, outward }))
}

/// How near two things on `b` must be to be one, mm.
fn tolerance(b: &ModelBody) -> f64 {
    b.body.tolerance().max(b.body.size() * 1e-6)
}

/// The body of `st` on which `read` finds something: the one called `body`, else the only other one
/// (a body that was joined to another, or got another name).
fn on_body<'a, T>(st: &'a ModelState, body: &str, read: impl Fn(&'a ModelBody) -> Option<T>) -> Option<T> {
    if let Some(found) = st.body(body).and_then(&read) {
        return Some(found);
    }
    let mut others = st.bodies.iter().filter(|b| b.name != body).filter_map(read);
    let found = others.next()?;
    others.next().is_none().then_some(found)
}

/// The face `name` names now.
fn named_face<'a>(st: &'a ModelState, body: &str, name: Option<&str>) -> std::result::Result<RoundFace<'a>, WrapFailed> {
    let round = format!("the sketch wrapped round `{body}`");
    let Some(name) = name else {
        return Err(asks(format!("the face of {round} was not saved by name"), "", PICK_FACE));
    };
    let called = |b: &'a ModelBody| Some((b, name_lookup::faces_called(b, name))).filter(|(_, faces)| !faces.is_empty());
    let (target, faces) = on_body(st, body, called).ok_or_else(|| asks(format!("the face {round} lies on is gone"), name, PICK_FACE))?;
    if faces.iter().all(|face| !matches!(surface_kind(target, *face), Round::Yes)) {
        let flat = faces.iter().all(|face| matches!(surface_kind(target, *face), Round::Flat));
        let why = if flat { flat_face() } else { not_round() };
        return Err(why.into());
    }
    as_round(target, faces)?.ok_or_else(|| asks(format!("the face {round} lies on is several round faces now"), name, PICK_FACE))
}

enum Round {
    Yes,
    Flat,
    No,
}

fn surface_kind(b: &ModelBody, face: usize) -> Round {
    match crate::kernel::face_surface(&b.body, face) {
        Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. }) => Round::Yes,
        Some(FaceSurface::Plane { .. }) => Round::Flat,
        // Whether it unrolls is asked when it is picked and wrapped round ([`ruling_at`]).
        None if spline_surface(b, face).is_some() => Round::Yes,
        _ => Round::No,
    }
}

/// What edge `edge` of `b` says of a place on `surface`: it runs round the face or along it.
fn edge_gives(b: &ModelBody, edge: usize, surface: &RoundSurface) -> Option<EdgeGives> {
    let tol = place_tolerance(b);
    if let Some(circle) = crate::kernel::edge_circle(&b.body, edge) {
        return EdgeGives::circle(surface, circle.center.into(), circle.axis.vec().into(), tol);
    }
    let (on, dir) = crate::kernel::datum::edge_line(&b.body, edge).ok()?;
    EdgeGives::line(surface, on.into(), dir.into(), tol)
}

fn place_tolerance(b: &ModelBody) -> f64 {
    tolerance(b).max(b.body.size() * 1e-5)
}

/// What the edges `edges` of `b` say of a place on `surface`, where they all say the same.
fn edges_give(b: &ModelBody, edges: &[usize], surface: &RoundSurface) -> Option<EdgeGives> {
    let mut all = edges.iter().map(|edge| edge_gives(b, *edge, surface));
    let first = all.next()??;
    let size = b.body.size();
    all.all(|other| other.is_some_and(|other| first.same(&other, place_tolerance(b), size))).then_some(first)
}

/// The straight line of the spline surface `wall` that the edges `edges` of `b` all run along; none where they
/// don't lie on it so.
fn wall_line(b: &ModelBody, edges: &[usize], wall: &Surface) -> Option<StraightLine> {
    let line = |edge: usize| {
        let (on, along) = crate::kernel::datum::edge_line(&b.body, edge).ok()?;
        Some(StraightLine { on: on.into(), along: along.into() })
    };
    let (first, rest) = edges.split_first()?;
    let (first, tol) = (line(*first)?, place_tolerance(b));
    let runs = ruling_at(wall, first.on).ok()?.same(&first, tol);
    (runs && rest.iter().all(|edge| line(*edge).is_some_and(|other| first.same(&other, tol)))).then_some(first)
}

/// What the edges `edges` of `b` say of a place on `surface`; none where they say nothing, or not all the
/// same.
fn edges_place(b: &ModelBody, edges: &[usize], surface: &Lies) -> Option<Placed> {
    match surface {
        Lies::Round(surface) => edges_give(b, edges, surface).map(|gives| Placed::By(Some(gives))),
        Lies::Wall(wall) => wall_line(b, edges, wall).map(Placed::Along),
    }
}

/// Where a wrap's anchor says the sketch lies.
enum Placed {
    /// At a point.
    At(Vec3),
    /// On a straight line of a spline face, level with the sketch.
    Along(StraightLine),
    /// As an edge says, or with none by the sketch alone.
    By(Option<EdgeGives>),
}

/// Where the anchor of the wrap round `body` is now, and the body it was found on.
fn anchor_place(
    st: &ModelState,
    body: &str,
    anchor: Option<&LinkSource>,
    names: &WrapNames,
    surface: &Lies,
) -> std::result::Result<(Placed, Option<String>), WrapFailed> {
    let by = |what: &str| format!("the {what} the sketch wrapped round `{body}` is placed by");
    let gone = |what: &str, name: &str| asks(format!("{} is gone", by(what)), name, PICK_ANCHOR);
    match anchor {
        None => Ok((Placed::By(None), None)),
        Some(LinkSource::SketchPoint { sketch, point }) => {
            let at = sketch_point(st, *sketch, point).ok_or_else(|| gone("sketch point", ""))?;
            Ok((Placed::At(at), None))
        }
        Some(LinkSource::Vertex { body: of, .. }) => {
            let name = names.vertex.as_deref().unwrap_or_default();
            let called = |b| Some((b, name_lookup::vertices_called(b, name))).filter(|(_, found)| !found.is_empty());
            let (b, found): (&ModelBody, _) = on_body(st, of, called).ok_or_else(|| gone("corner", name))?;
            let [vertex] = found[..] else {
                return Err(asks(format!("{} is several corners now", by("corner")), name, PICK_ANCHOR));
            };
            let at = b.body.vertex_point(vertex).ok_or_else(|| gone("corner", name))?;
            Ok((Placed::At(at), Some(b.name.clone())))
        }
        Some(LinkSource::Edge { body: of, .. }) => {
            let name = names.edge.as_deref().unwrap_or_default();
            let called = |b| Some((b, name_lookup::edges_called(b, name))).filter(|(_, found)| !found.is_empty());
            let (b, found): (&ModelBody, _) = on_body(st, of, called).ok_or_else(|| gone("edge", name))?;
            let placed = edges_place(b, &found, surface).ok_or_else(|| {
                let runs = if matches!(surface, Lies::Round(_)) { "round the face or along it at one place" } else { "along the face at one place" };
                asks(format!("{} no longer runs {runs}", by("edge")), name, PICK_ANCHOR)
            })?;
            Ok((placed, Some(b.name.clone())))
        }
        Some(_) => Err(not_an_anchor().into()),
    }
}

/// Where point `point` of sketch `sketch` is, a flat or a 3D one.
fn sketch_point(st: &ModelState, sketch: u64, point: &str) -> Option<Vec3> {
    let ss = st.sketch(sketch)?;
    if let Some(flat) = ss.sketch.resolve_point(point) {
        return Some(ss.plane.to_world(ss.sketch.point(flat)?));
    }
    let wire = ss.sketch.wires.get(ss.sketch.wire_index(point)?)?;
    wire.pts.first().copied().filter(|_| wire.pts.len() == 1)
}

/// The flat of the sketch where it stands.
fn pose(ss: &SolvedSketch) -> FlatPose {
    FlatPose { origin: ss.plane.origin.into(), x: ss.plane.x.into(), y: ss.plane.y.into() }
}

fn side_by(side: WrapSide) -> SideBy {
    match side {
        WrapSide::Front => SideBy::Front,
        WrapSide::Right => SideBy::Right,
    }
}

/// Where the sketch of the flat `flat`, wrapped round `body`, lies on the spline surface `wall`: the point, and
/// the straight line through it. `placed` is what its place says.
fn on_wall(
    wall: &Surface,
    placed: &Placed,
    anchor: Option<&LinkSource>,
    flat: &FlatPose,
    body: &str,
) -> std::result::Result<StraightLine, WrapFailed> {
    let near = match placed {
        Placed::At(at) => (*at).into(),
        Placed::Along(line) => line.nearest(flat.origin),
        Placed::By(_) => {
            return Err(misplaced(
                format!("the face the sketch wrapped round `{body}` lies on is a spline's now, which has no axis to lay the sketch by"),
                "a spline face has no axis to lay the sketch by: pick a corner, a sketch point or an edge along the face to place it by".into(),
            ));
        }
    };
    ruling_at(wall, near).map_err(|why| {
        let there = match why {
            DevelopRefused::Apex => "is where the face narrows to a point, or past that",
            DevelopRefused::NoDirection => "is as near to two places of the face",
            DevelopRefused::PastEnd => "lies past the end of the face",
            _ => return DocError::Invalid(refusal(WrapRefused { curve: None, why }, |_| String::new(), "")).into(),
        };
        let word = anchor_word(anchor);
        misplaced(
            format!("the {word} the sketch wrapped round `{body}` is placed by {there}"),
            format!("the {word} to place the sketch by {there}: pick another corner, edge or sketch point"),
        )
    })
}

/// Where the sketch of the flat `flat`, wrapped round `body`, lies on the cylinder or cone `surface`: as
/// `placed` says, and what that leaves open as the flat does, on the side `side` tells.
fn place_round(
    surface: &RoundSurface,
    placed: &Placed,
    up: [f64; 3],
    flat: &FlatPose,
    side: WrapSide,
    outward: &(Vec3, Vec3),
    body: &str,
) -> std::result::Result<[f64; 3], WrapFailed> {
    let gives = match placed {
        Placed::At(at) => return Ok((*at).into()),
        Placed::Along(line) => return Ok(line.nearest(flat.origin)),
        Placed::By(gives) => gives,
    };
    let height = match gives {
        Some(EdgeGives::Height(height)) => *height,
        _ => height_of(surface, flat.origin),
    };
    let inside = looks_inward(surface, outward.0.into(), outward.1.into());
    let way = match gives {
        Some(EdgeGives::Way(way)) => *way,
        _ => flat.way(up, side_by(side), inside).ok_or_else(|| {
            let along = match side {
                WrapSide::Front => "faces",
                WrapSide::Right => "has its x axis",
            };
            let wrong = format!("the sketch wrapped round `{body}` now {along} along the face's axis, which gives no side to lay it on");
            asks(wrong, "", PLACE_IT)
        })?,
    };
    on_side(surface, height, way).ok_or_else(|| {
        misplaced(
            format!("the sketch wrapped round `{body}` would lie level with the cone's tip or past it"),
            "the sketch would lie level with the cone's tip or past it: pick a corner, an edge or a sketch point below the tip to place it by".into(),
        )
    })
}

/// The curves a [`LinkSource::WrappedOnFace`] gives in `st`, its picks found by `names`.
///
/// # Errors
/// [`DocError::Unknown`] and [`DocError::Invalid`] for a sketch, curve or pick that is gone, a face
/// that doesn't unroll, a curve with no exact form, and what the kernel refuses, naming
/// the curve.
pub fn wrap_on_face(st: &ModelState, src: &LinkSource, names: &WrapNames) -> Result<FaceWrap> {
    Ok(wrap_by_name(st, src, names)?)
}

/// [`wrap_on_face`], telling a pick that must be made again from the other refusals.
pub(super) fn wrap_by_name(st: &ModelState, src: &LinkSource, names: &WrapNames) -> std::result::Result<FaceWrap, WrapFailed> {
    let LinkSource::WrappedOnFace { sketch, curves, body, place, .. } = src else {
        return Err(DocError::Invalid("not a wrapped sketch".into()).into());
    };
    let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
    let (ids, left_out) = wrapped_ids(ss, curves)?;
    let round = named_face(st, body, names.face.as_deref())?;
    let (target, face) = (round.target, round.faces.first().copied().unwrap_or_default());
    let query = Query::of(&target.body);
    let surface: &Surface = match (&round.surface, query.record().faces.get(face).map(|f| &f.surface)) {
        (Lies::Wall(wall), _) => wall,
        // A cylinder or a cone can be held as a spline.
        (
            Lies::Round(_),
            Some(surface @ (Surface::Cylinder { .. } | Surface::Cone { .. } | Surface::Spline { .. } | Surface::RationalSpline { .. })),
        ) => surface,
        _ => return Err(not_round().into()),
    };
    // Never so tight that ends the sketch counts as one point can't meet within it: they may be a
    // tolerance apart, and each fold may take a third of this.
    let accept = (target.body.size() * 1e-6).max(4.0 * crate::eval::CHAIN_ENDS_MEET);
    let up_along = |axis: [f64; 3]| {
        along_up(axis, place.sense.up.into()).ok_or_else(|| {
            let wrong = format!("the face the sketch wrapped round `{body}` lies on has turned square to the way that was up for the sketch");
            asks(wrong, "", "edit the wrap to choose the way up again")
        })
    };
    let (placed, anchor_body) = anchor_place(st, body, place.anchor.as_deref(), names, &round.surface)?;
    let by_point = matches!((&placed, &round.surface), (Placed::At(_), Lies::Round(_)));
    let (at, up): ([f64; 3], [f64; 3]) = match &round.surface {
        Lies::Wall(wall) => {
            let line = on_wall(wall, &placed, place.anchor.as_deref(), &pose(ss), body)?;
            (line.on, up_along(line.along)?)
        }
        Lies::Round(on) => {
            let up = up_along(on.axis)?;
            (place_round(on, &placed, up, &pose(ss), place.sense.side, &round.outward, body)?, up)
        }
    };
    let flat = FlatPlace {
        at,
        outward: (round.outward.0.into(), round.outward.1.into()),
        up,
        from: [place.from.x, place.from.y],
        angle: place.angle.to_radians(),
        flip: place.flip,
    };
    let mut wrap = FaceWrap {
        source: src.clone(),
        wires: Vec::new(),
        exact: Vec::new(),
        turns: None,
        bound: 0.0,
        left_out,
        notes: Vec::new(),
        faces: round.faces,
    };
    let mut made = Vec::new();
    let texts = text_outlines(ss);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    // One open curve can wind any number of turns, as a helix does, and never meet itself.
    let mut can_overlap = false;
    let chains = crate::eval::named_curve_chains(ss, &ids, MAX_WRAPPED_CURVES)?;
    // The sketch curve that a piece of a chain is of.
    let which = |[chain, piece]: [usize; 2]| {
        let curve = chains.get(chain).and_then(|c| c.ids.get(*c.of.get(piece)?));
        curve.cloned().unwrap_or_default()
    };
    let mut drawn = Vec::new();
    for (c, chain) in chains.iter().enumerate() {
        let pieces = chain.segs.iter().enumerate().map(|(i, seg)| {
            let piece = crate::kernel::sketch_record_curve(&Plane::XY, seg);
            piece.ok_or_else(|| DocError::Invalid(format!("curve `{}` has no exact form to wrap", which([c, i]))))
        });
        drawn.push((pieces.collect::<Result<Vec<_>>>()?, chain.closed));
    }
    // All in one call: a spline face is proved to unroll once.
    let tip = if matches!(round.surface, Lies::Round(_)) { "the cone's tip" } else { "where the face narrows to a point" };
    let anchor = by_point.then(|| anchor_word(place.anchor.as_deref()));
    let wrapped = wrap_curves(surface, &flat, &drawn, accept).map_err(|e| refused(e, which, tip, body, anchor))?;
    for (CurveChain { ids, closed, .. }, Wrapped { curves, bound, u }) in chains.into_iter().zip(wrapped) {
        // Drawn with no length, so there is nothing to wrap.
        if curves.is_empty() {
            continue;
        }
        can_overlap |= closed || !made.is_empty();
        if let Some([a, b]) = u {
            (lo, hi) = (lo.min(a), hi.max(b));
        }
        wrap.bound = wrap.bound.max(bound);
        let mut points: Vec<Vec3> = Vec::new();
        let mut exact = Vec::with_capacity(curves.len());
        for (curve, interval) in curves {
            let drawn =
                crate::kernel::piece_points(&crate::kernel::PointPiece::Spans(crate::kernel::curve_path(&curve, interval).map_err(DocError::from)?));
            points.extend(drawn.into_iter().skip(usize::from(!points.is_empty())));
            exact.push(WireCurve { curve, interval });
        }
        wrap.wires.push(points);
        wrap.exact.push(exact);
        made.push(outline_name(&texts, &ids).map_or(ids, |name| vec![name]));
    }
    if made.is_empty() {
        return Err(DocError::Invalid(format!("sketch {sketch} has no curves to wrap")).into());
    }
    wrap.turns = (lo <= hi).then(|| (hi - lo) / std::f64::consts::TAU);
    if let Some(turns) = wrap.turns
        && can_overlap
        && hi - lo > std::f64::consts::TAU - MET
    {
        wrap.notes.push(format!("the curves reach {turns:.2} turns round the face: from a whole turn on they can lie over each other"));
    }
    if let LinkSource::WrappedOnFace { body, place, made: kept, .. } = &mut wrap.source {
        body.clone_from(&target.name);
        if let (Some(LinkSource::Vertex { body, .. } | LinkSource::Edge { body, .. }), Some(now)) = (place.anchor.as_deref_mut(), anchor_body) {
            *body = now;
        }
        *kept = made;
    }
    Ok(wrap)
}

/// The curves of each outline of the sketch's texts, in the order of its curves, by the name the
/// outline has whatever letters it is drawn with: its text's id and its place in the text.
fn text_outlines(ss: &SolvedSketch) -> Vec<(String, Vec<String>)> {
    let sk = &ss.sketch;
    let mut out = Vec::new();
    for link in sk.links.iter().filter(|link| link.kind == LinkKind::Text) {
        let ids: Vec<String> = sk.link_curves(&link.id).into_iter().filter_map(|i| Some(sk.curves.get(i)?.id.clone())).collect();
        // One with more curves than a wrap takes is not wrapped whole.
        let Ok(chains) = crate::eval::named_curve_chains(ss, &ids, MAX_WRAPPED_CURVES) else { continue };
        out.extend(chains.into_iter().enumerate().map(|(k, chain)| (format!("{}_{}", link.id, k + 1), sorted(chain.ids))));
    }
    out
}

/// The wrap `src` as a link keeps it ([`super::Resolved`]), its picks found by `names`.
pub(super) fn resolved(st: &ModelState, src: &LinkSource, names: WrapNames) -> std::result::Result<super::Resolved, WrapFailed> {
    let FaceWrap { source, wires, exact, notes, .. } = wrap_by_name(st, src, &names)?;
    Ok(super::Resolved { source, wires, exact, notes, wrap_names: Some(names), ..Default::default() })
}

/// [`resolved`] for a command that has picked the wrap ([`pick_wrap`]).
///
/// # Errors
/// As [`wrap_on_face`].
pub fn resolve_wrap(st: &ModelState, src: &LinkSource, names: WrapNames) -> Result<super::Resolved> {
    Ok(resolved(st, src, names)?)
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort_unstable();
    ids
}

/// The name of the text outline that the curves `ids` are, all of it.
fn outline_name(texts: &[(String, Vec<String>)], ids: &[String]) -> Option<String> {
    let ids = sorted(ids.to_vec());
    texts.iter().find(|(_, curves)| *curves == ids).map(|(name, _)| name.clone())
}

/// The wrap `src` with its picks found by their points, as a command that makes or edits it gives
/// them: the names to keep them by, and the choices of [`solidcraft_sketch::WrapSense`]. `old` is the
/// link being edited: a pick it already has, at the same point, is the one its name finds, wherever
/// that is now (where the name finds nothing it is a new pick), and a choice is kept while what it was made for is.
///
/// # Errors
/// [`DocError::Invalid`] where a point finds nothing, or what it finds has no name of its own.
pub fn pick_wrap(st: &ModelState, src: &LinkSource, old: Option<&Link>) -> Result<(LinkSource, WrapNames)> {
    let mut picked = src.clone();
    let LinkSource::WrappedOnFace { sketch, body, at, place, .. } = &mut picked else {
        return Err(DocError::Invalid("not a wrapped sketch".into()));
    };
    let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
    let before = old.and_then(|link| match &link.source {
        LinkSource::WrappedOnFace { sketch, body, at, place, .. } => Some((link, *sketch, body, *at, place)),
        _ => None,
    });
    let mut names = WrapNames::default();

    // The face.
    let same_pick = before.filter(|(_, _, of, was, _)| same_spot(*was, *at) && (body.is_empty() || body == *of));
    let kept_face = same_pick.and_then(|(link, _, of, ..)| Some((link, named_face(st, of, link.face_name.as_deref()).ok()?)));
    let round = if let Some((link, round)) = kept_face {
        names.face.clone_from(&link.face_name);
        round
    } else {
        let (target, face, _) = round_face(st, body, *at, "a wrap")?;
        match surface_kind(target, face) {
            Round::Yes => {}
            Round::Flat => return Err(flat_face()),
            Round::No => return Err(not_round()),
        }
        let (name, round) = face_name(target, face)?;
        names.face = Some(name);
        round
    };
    body.clone_from(&round.target.name);
    // One that doesn't unroll is refused for that, before a place on it is asked for.
    if let Lies::Wall(wall) = &round.surface {
        ruling_at(wall, round.outward.0.into()).map_err(|why| DocError::Invalid(refusal(WrapRefused { curve: None, why }, |_| String::new(), "")))?;
    }
    let same_face = before.is_some_and(|(link, _, of, ..)| link.face_name == names.face && *of == *body);

    // What its place follows.
    let same_anchor = before.filter(|(link, .., was)| {
        same_pick_of(place.anchor.as_deref(), was.anchor.as_deref())
            && anchor_place(st, body, was.anchor.as_deref(), &WrapNames::of(link), &round.surface).is_ok()
    });
    if let Some((link, .., was)) = same_anchor {
        place.anchor.clone_from(&was.anchor);
        (names.edge, names.vertex) = (link.edge_name.clone(), link.vertex_name.clone());
    } else if let Some(anchor) = place.anchor.as_deref_mut() {
        pick_anchor(st, body, anchor, &round.surface, &mut names)?;
    }

    // The choices.
    let flat = pose(ss);
    let axis = match &round.surface {
        Lies::Round(surface) => surface.axis,
        Lies::Wall(wall) => {
            let (placed, _) = anchor_place(st, body, place.anchor.as_deref(), &names, &round.surface)?;
            on_wall(wall, &placed, place.anchor.as_deref(), &flat, body)?.along
        }
    };
    let kept_up = before.filter(|_| same_face).and_then(|(.., was)| along_up(axis, was.sense.up.into()).map(|_| was.sense.up));
    place.sense.up = kept_up.unwrap_or_else(|| upward(axis).into());
    if matches!(round.surface, Lies::Wall(_)) {
        // What it is placed by says all of it.
        place.sense.side = WrapSide::Front;
        return Ok((picked, names));
    }
    let up = along_up(axis, place.sense.up.into()).unwrap_or(axis);
    let same_sketch = before.is_some_and(|(_, was, ..)| was == *sketch);
    let kept_side = same_anchor.filter(|_| same_sketch).map(|(.., was)| was.sense.side);
    place.sense.side =
        kept_side.filter(|side| flat.way(up, side_by(*side), false).is_some()).unwrap_or_else(|| match SideBy::first(axis, flat.normal()) {
            SideBy::Front => WrapSide::Front,
            SideBy::Right => WrapSide::Right,
        });
    Ok((picked, names))
}

/// Whether two points are one but for the rounding of a sketch's frame, through which a window
/// sends a saved one back.
#[must_use]
pub fn same_spot(a: Vec3, b: Vec3) -> bool {
    a.dist(b) <= 1e-9 * (1.0 + a.len())
}

/// Where the picks a wrap keeps are now, for a window that shows them.
#[derive(Clone, Debug)]
pub struct WrapShown {
    /// The face's body, and a point of the face; none when the name finds nothing.
    pub face: Option<(String, Vec3)>,
    /// What it is placed by, its point where it is now. None where it has no anchor, or lost it.
    pub anchor: Option<LinkSource>,
    /// It has an anchor whose name finds nothing.
    pub anchor_lost: bool,
}

/// Where the picks of the wrap `link` are in `st`; `None` for another link.
#[must_use]
pub fn wrap_shown(st: &ModelState, link: &Link) -> Option<WrapShown> {
    let LinkSource::WrappedOnFace { body, at, place, .. } = &link.source else { return None };
    let names = WrapNames::of(link);
    let round = named_face(st, body, names.face.as_deref()).ok();
    let face = round.as_ref().map(|round| {
        // Where it was picked while the face is still there, else inside the face.
        let query = Query::of(&round.target.body);
        let near = tolerance(round.target).max(1e-6);
        let first = round.faces.first().and_then(|face| crate::kernel::face_surface(&round.target.body, *face));
        let kept = first.map_or(Some(*at), |on| on.nearest(*at)).filter(|p| round.faces.iter().any(|face| query.face_contains(*face, *p, near)));
        (round.target.name.clone(), kept.unwrap_or(round.outward.0))
    });
    let anchor = place.anchor.as_deref();
    let found = round.and_then(|round| {
        let (placed, on) = anchor_place(st, body, anchor, &names, &round.surface).ok()?;
        let of = on.unwrap_or_default();
        match (anchor?, placed) {
            (LinkSource::Vertex { .. }, Placed::At(at)) => Some(LinkSource::Vertex { body: of, at }),
            (LinkSource::Edge { at, .. }, _) => {
                let b = st.body(&of)?;
                let edges = name_lookup::edges_called(b, names.edge.as_deref()?);
                let near = edges.into_iter().filter_map(|edge| crate::kernel::edge_closest_point(&b.body, edge, *at).ok().flatten());
                let at = near.min_by(|p, q| p.dist(*at).total_cmp(&q.dist(*at)))?;
                Some(LinkSource::Edge { body: of, at })
            }
            (point, _) => Some(point.clone()),
        }
    });
    Some(WrapShown { face, anchor_lost: anchor.is_some() && found.is_none(), anchor: found })
}

/// Whether `now` is the pick `was`, made at the same point; it need not say the body.
fn same_pick_of(now: Option<&LinkSource>, was: Option<&LinkSource>) -> bool {
    match (now, was) {
        (Some(LinkSource::Vertex { body, at }), Some(LinkSource::Vertex { body: of, at: was }))
        | (Some(LinkSource::Edge { body, at }), Some(LinkSource::Edge { body: of, at: was })) => {
            same_spot(*at, *was) && (body.is_empty() || body == of)
        }
        _ => now == was,
    }
}

/// The name that finds face `face` of `target` again, and the whole face it finds: of a face in
/// pieces the face they are of, where that is on one surface.
fn face_name(target: &ModelBody, face: usize) -> Result<(String, RoundFace<'_>)> {
    let own = naming::face_names(target).get(face).cloned().unwrap_or_default();
    let whole = name_lookup::split_face_own_name(&own);
    let untied = if crate::piece_names::has_tie_number(&own) { own.rsplit_once('#').map(|(name, _)| name.to_string()) } else { None };
    for name in [Some(whole), untied, Some(own)].into_iter().flatten().filter(|name| !name.is_empty()) {
        let faces = name_lookup::faces_called(target, &name);
        if faces.contains(&face)
            && let Some(round) = as_round(target, faces)?
        {
            return Ok((name, round));
        }
    }
    Err(DocError::Invalid(format!(
        "this face of `{}` can't be told from another one by its name, so the wrap could not find it again: pick another face",
        target.name
    )))
}

/// Finds the vertex or edge `anchor` by its point, and its name.
fn pick_anchor(st: &ModelState, body: &str, anchor: &mut LinkSource, surface: &Lies, names: &mut WrapNames) -> Result<()> {
    match anchor {
        LinkSource::SketchPoint { sketch, point } => {
            sketch_point(st, *sketch, point).ok_or_else(|| lost(&format!("sketch point {point}")))?;
        }
        LinkSource::Vertex { body: of, at } => {
            let (b, vertex) = nearest(st, of, body, |b| naming::vertex_near(b, *at)).ok_or_else(|| nothing_at("corner", *at))?;
            let index = naming::vertex_name_index(b);
            let own = index.names.get(vertex).cloned().unwrap_or_default();
            let faces: std::collections::BTreeSet<_> = index.incident.get(vertex).into_iter().flatten().collect();
            let finds = |name: &String| name_lookup::vertices_called(b, name) == [vertex];
            let name = [crate::piece_names::strip_qualifiers(&own), own].into_iter().find(finds).filter(|_| faces.len() >= 3);
            names.vertex = Some(name.ok_or_else(|| {
                DocError::Invalid(format!("this corner of `{}` can't be told from another one by its name: pick an edge or a sketch point", b.name))
            })?);
            of.clone_from(&b.name);
        }
        LinkSource::Edge { body: of, at } => {
            let on_edge = |b: &ModelBody| {
                let reach = name_lookup::pick_reach(b);
                let near = crate::kernel::comb_edge_near(&b.body, *at).ok().flatten();
                near.filter(|(d, _)| *d <= reach).map(|(d, edge)| (edge, d))
            };
            let (b, edge) = nearest(st, of, body, on_edge).ok_or_else(|| nothing_at("edge", *at))?;
            if edges_place(b, &[edge], surface).is_none() {
                let runs = match surface {
                    Lies::Round(_) => "runs neither round the face's axis nor along the face",
                    Lies::Wall(_) => "isn't one of the straight lines along the face",
                };
                return Err(DocError::Invalid(format!(
                    "this edge {runs}, so it gives no place on it: pick one that does, a corner or a sketch point"
                )));
            }
            let own = naming::edge_name_index(b).names.get(edge).cloned().unwrap_or_default();
            let finds = |name: &String| {
                let found = name_lookup::edges_called(b, name);
                found.contains(&edge) && edges_place(b, &found, surface).is_some()
            };
            let name = [crate::piece_names::strip_edge_piece(&own), crate::piece_names::strip_edge_number(&own).to_string()].into_iter().find(finds);
            names.edge = Some(name.ok_or_else(|| {
                DocError::Invalid(format!("this edge of `{}` can't be told from another one by its name: pick a corner or a sketch point", b.name))
            })?);
            of.clone_from(&b.name);
        }
        _ => return Err(not_an_anchor()),
    }
    Ok(())
}

/// The item `near` finds nearest on a solid or surface body: on `named` alone if it is given, else on
/// `first` where that has one, else on any.
fn nearest<'a>(st: &'a ModelState, named: &str, first: &str, near: impl Fn(&ModelBody) -> Option<(usize, f64)>) -> Option<(&'a ModelBody, usize)> {
    let on = |b: &'a ModelBody| near(b).map(|(item, distance)| (b, item, distance));
    let bodies = || st.bodies.iter().filter(|b| !b.body.is_mesh());
    if !named.is_empty() {
        return bodies().find(|b| b.name == named).and_then(on).map(|(b, item, _)| (b, item));
    }
    let found = bodies().find(|b| b.name == first).and_then(on);
    found.or_else(|| bodies().filter_map(on).min_by(|a, b| a.2.total_cmp(&b.2))).map(|(b, item, _)| (b, item))
}

/// What a bare point says a wrap round `body` is placed by: the corner there, else a point of the
/// sketches `sketches`, else the edge, within the reach of a pick.
///
/// # Errors
/// [`DocError::Invalid`] where there is none of them.
pub fn wrap_anchor_at(st: &ModelState, body: &str, at: Vec3, sketches: &[u64]) -> Result<LinkSource> {
    if nearest(st, "", body, |b| naming::vertex_near(b, at)).is_some() {
        return Ok(LinkSource::Vertex { body: String::new(), at });
    }
    let reach = st.bodies.iter().find(|b| b.name == body).or(st.bodies.first()).map_or(1e-3, name_lookup::pick_reach);
    let mut best: Option<(f64, LinkSource)> = None;
    for ss in sketches.iter().filter_map(|id| st.sketch(*id)) {
        for (i, p) in ss.sketch.points.iter().enumerate() {
            // A letter's points are not ones to refer to: new words are drawn with new ones.
            if p.link.as_deref().and_then(|link| ss.sketch.link(link)).is_some_and(|link| link.kind == LinkKind::Text) {
                continue;
            }
            let d = ss.sketch.point(i).map_or(f64::INFINITY, |flat| ss.plane.to_world(flat).dist(at));
            if d <= reach && best.as_ref().is_none_or(|(least, _)| d < *least) {
                best = Some((d, LinkSource::SketchPoint { sketch: ss.feature, point: p.id.clone() }));
            }
        }
    }
    if let Some((_, point)) = best {
        return Ok(point);
    }
    let on_edge = |b: &ModelBody| {
        let near = crate::kernel::comb_edge_near(&b.body, at).ok().flatten();
        near.filter(|(d, _)| *d <= name_lookup::pick_reach(b)).map(|(d, edge)| (edge, d))
    };
    if nearest(st, "", body, on_edge).is_some() {
        return Ok(LinkSource::Edge { body: String::new(), at });
    }
    Err(nothing_at("corner, edge or sketch point", at))
}

fn nothing_at(what: &str, at: Vec3) -> DocError {
    DocError::Invalid(format!(
        "there is no {what} at ({}, {}, {}): a wrap is placed by a corner, an edge or a sketch point, which it can find again when the model changes, not by a spot on a face; leave the anchor out to lay it on the side the sketch faces",
        at.x, at.y, at.z
    ))
}

fn not_an_anchor() -> DocError {
    DocError::Invalid("a wrap is placed by a corner, an edge or a sketch point".into())
}

fn lost(what: &str) -> DocError {
    DocError::Invalid(format!("{what} no longer exists"))
}

fn flat_face() -> DocError {
    DocError::Invalid("the face is flat: draw the sketch on it, or project it".into())
}

fn not_round() -> DocError {
    DocError::Invalid("a sketch wraps round a cylindrical or conical face, or a spline face with straight lines along it: those unroll without stretching, so pick one".into())
}

/// What a wrap's place follows, in words.
fn anchor_word(anchor: Option<&LinkSource>) -> &'static str {
    match anchor {
        Some(LinkSource::Vertex { .. }) => "corner",
        Some(LinkSource::Edge { .. }) => "edge",
        _ => "sketch point",
    }
}

/// [`refusal`]; one of the place itself, given by a point (`anchor`), asks for another.
fn refused(e: WrapRefused, which: impl Fn([usize; 2]) -> String, tip: &str, body: &str, anchor: Option<&str>) -> WrapFailed {
    if let (None, Some(anchor), DevelopRefused::Apex | DevelopRefused::NoDirection) = (e.curve, anchor, &e.why) {
        let there = if matches!(e.why, DevelopRefused::Apex) { "at the cone's tip or past it" } else { "on the face's axis" };
        return misplaced(
            format!("the {anchor} the sketch wrapped round `{body}` is placed by is {there}"),
            format!("the {anchor} to place the sketch by is {there}: pick another corner, edge or sketch point"),
        );
    }
    DocError::Invalid(refusal(e, which, tip)).into()
}

/// The curves to wrap: those listed, or all but the construction curves; and the ones left out.
fn wrapped_ids(ss: &SolvedSketch, listed: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    let sk = &ss.sketch;
    let (ids, left_out): (Vec<String>, Vec<String>) = if listed.is_empty() {
        let (taken, construction): (Vec<_>, Vec<_>) = sk.curves.iter().partition(|c| !c.construction);
        let ids = |curves: Vec<&solidcraft_sketch::Curve>| -> Vec<String> { curves.into_iter().map(|c| c.id.clone()).collect() };
        let mut left_out = ids(construction);
        left_out.extend(sk.wires.iter().map(|w| w.id.clone()));
        (ids(taken), left_out)
    } else {
        (listed.to_vec(), Vec::new())
    };
    // A curve listed twice is wrapped once.
    let mut seen = std::collections::BTreeSet::new();
    let ids: Vec<String> = ids.into_iter().filter(|id| seen.insert(id.clone())).collect();
    for id in &ids {
        if sk.wire_index(id).is_some() {
            return Err(DocError::Invalid(format!("`{id}` is a 3D curve: only the sketch's flat curves wrap")));
        }
        let ci = sk.curve_index(id).ok_or_else(|| lost(&format!("sketch curve {id}")))?;
        // A spline the sketch can only give as a polyline would be wrapped as its chords.
        let spline = sk.curves.get(ci).is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. }));
        if spline && sk.exact_segs(ci).is_none() {
            return Err(DocError::Invalid(format!("spline `{id}` has no exact form to wrap: lower its degree, or draw it as a fit spline")));
        }
    }
    Ok((ids, left_out))
}

/// What the kernel's refusal means for the sketch; `which` names the sketch curve a piece is of, and `tip`
/// is where the face narrows to a point, in words.
fn refusal(e: WrapRefused, which: impl Fn([usize; 2]) -> String, tip: &str) -> String {
    let Some(curve) = e.curve.map(which) else {
        return match e.why {
            DevelopRefused::Apex => "the sketch would lie at the cone's tip or past it".into(),
            DevelopRefused::NoDirection => "the sketch would lie on the face's axis".into(),
            DevelopRefused::NoKernel => "this build has no kernel to wrap curves with".into(),
            DevelopRefused::NotFinite => "the sketch can't be laid there: a number of its place is out of range".into(),
            DevelopRefused::Stretches | DevelopRefused::NoRulings => {
                "the face stretches when it is laid flat, or isn't made along straight lines, so a sketch can't keep its size on it: pick a cylinder, a cone or the side of an extruded curve (the side of a spline extruded with a taper doesn't unroll exactly)".into()
            }
            DevelopRefused::Crease => "the face has a sharp edge inside it, so it doesn't unroll in one piece: pick another face".into(),
            DevelopRefused::PastEnd => "the sketch would lie past the end of the face".into(),
            DevelopRefused::Radius
            | DevelopRefused::HalfAngle
            | DevelopRefused::BehindApex
            | DevelopRefused::NotCertified
            | DevelopRefused::Unreadable => "the face's surface can't be read".into(),
        };
    };
    match e.why {
        DevelopRefused::Apex => format!("curve `{curve}` reaches {tip}: move the sketch away from it"),
        DevelopRefused::BehindApex => {
            format!("curve `{curve}` runs behind {tip}, seen from the anchor: move the anchor or the sketch, or draw it smaller")
        }
        DevelopRefused::NotCertified => format!("curve `{curve}` can't be followed closely enough round this face"),
        DevelopRefused::PastEnd => {
            format!("curve `{curve}` runs past the end of the face, where the surface stops: move the sketch, place it elsewhere, or draw it smaller")
        }
        DevelopRefused::NotFinite
        | DevelopRefused::Unreadable
        | DevelopRefused::Stretches
        | DevelopRefused::Crease
        | DevelopRefused::NoRulings
        | DevelopRefused::Radius
        | DevelopRefused::HalfAngle
        | DevelopRefused::NoDirection
        | DevelopRefused::NoKernel => format!("curve `{curve}` can't be wrapped round this face"),
    }
}
