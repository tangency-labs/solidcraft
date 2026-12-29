//! A Single hole placed by distances from reference edges (#37): up to two straight edges of the
//! face it is drilled into, each with the distance of the hole's centre from that edge's line,
//! measured in the face's plane. The edges are found again by their persistent names, else by
//! their stored points, so the hole follows them when the part changes.

use cad_values::Vec3;
use solidcraft_geom::prelude::*;

use crate::kernel::KernelError;
use crate::{DocError, ModelBody, ModelState, Result};

/// The most reference edges a hole takes.
pub const MAX_HOLE_REFERENCES: usize = 2;

/// A reference edge's line in the face's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReferenceLine {
    /// For an axis, whether `toward` is its negative side ([`crate::HoleReference::negative_side`]).
    pub negative_side: bool,
    /// A point on the line: the edge's middle, moved into the face's plane.
    pub point: Vec3,
    /// Along the edge (unit).
    pub along: Vec3,
    /// In the plane, square to the edge, toward the side the face is on (unit): the way the
    /// distance grows.
    pub toward: Vec3,
}

impl ReferenceLine {
    /// How far `p` is from the line, toward the face's side (negative on the other side).
    pub fn distance(&self, p: Vec3) -> f64 {
        (p - self.point).dot(self.toward)
    }

    /// The point of the line nearest `p`.
    pub fn foot(&self, p: Vec3) -> Vec3 {
        self.point + self.along * (p - self.point).dot(self.along)
    }
}

/// The face a referenced hole is drilled into (its plane) and its reference edges' lines.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceFrame {
    /// The body and the face (its index).
    pub body: String,
    pub face: usize,
    /// A point on the face's plane.
    pub origin: Vec3,
    /// The face's outward unit normal.
    pub normal: Vec3,
    pub lines: Vec<ReferenceLine>,
    /// The reference edges found (their canonical indices in the body), one per line.
    pub edges: Vec<usize>,
}

impl ReferenceFrame {
    /// `p` moved square onto the face's plane.
    pub fn onto_plane(&self, p: Vec3) -> Vec3 {
        p - self.normal * (p - self.origin).dot(self.normal)
    }

    /// How far `p` is from each line (see [`ReferenceLine::distance`]).
    pub fn distances(&self, p: Vec3) -> Vec<f64> {
        let p = self.onto_plane(p);
        self.lines.iter().map(|l| l.distance(p)).collect()
    }

    /// The hole's centre at `distances` (one per line) from the lines, in the face's plane. With
    /// one line, `near` moves square to it (it keeps its place along the edge); with two, the
    /// centre is where both distances hold.
    pub fn place(&self, near: Vec3, distances: &[f64]) -> Result<Vec3> {
        if let Some((i, _)) = distances.iter().enumerate().find(|(_, d)| !(d.is_finite() && **d >= 0.0 && **d < 1e9)) {
            return Err(DocError::Invalid(format!("reference distance {} must be a length of 0 or more", i + 1)));
        }
        let p = self.onto_plane(near);
        match (self.lines.as_slice(), distances) {
            ([], []) => Ok(p),
            ([a], [d]) => Ok(p + a.toward * (d - a.distance(p))),
            ([a, b], [d1, d2]) => {
                // p + r1 * a.toward + s * e2, with e2 square to a in the plane: a's distance is
                // then d1, and s gives b's.
                let (r1, r2) = (d1 - a.distance(p), d2 - b.distance(p));
                let e2 = self.normal.cross(a.toward);
                let across = b.toward.dot(e2);
                if across.abs() < 1e-6 {
                    return Err(DocError::Invalid("the reference edges are parallel: pick edges that cross".into()));
                }
                Ok(p + a.toward * r1 + e2 * ((r2 - r1 * a.toward.dot(b.toward)) / across))
            }
            _ => Err(DocError::Invalid("a hole takes one distance for each reference edge".into())),
        }
    }
}

/// One straight reference of a hole: an edge of its face (a point on it and, when it has one,
/// its persistent name), or one of the design's axes (#33236).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineRef<'a> {
    Edge(Vec3, Option<&'a str>),
    /// One of the design's axes: through the origin (`through`), along `along`, both where the
    /// placement resolving it puts them (moved with the body when a seed is taken back, #34880
    /// review).
    /// `positive` points into the positive side of the design's three axes, carried alike: a
    /// hole on the axis itself has no side of its own, and its distance grows there, or on the
    /// other side with `negative_side` ([`crate::HoleReference::negative_side`]).
    Axis {
        through: Vec3,
        along: Vec3,
        positive: Vec3,
        negative_side: bool,
    },
}

/// The reference frame of a hole placed at `at` (on the surface), drilled along `dir` (into the
/// material), from its reference edges: a point on each edge and, when it has one, the edge's
/// persistent name. A fresh pick (`exact`) must lie on its edge; a stored one is found by its
/// name, else the edge nearest its point. The face is the flat face under `at` that faces the
/// drill, else the one the edges border.
pub fn reference_frame(st: &ModelState, at: Vec3, dir: Vec3, edges: &[(Vec3, Option<&str>)], exact: bool) -> Result<ReferenceFrame> {
    let refs: Vec<LineRef> = edges.iter().map(|&(p, name)| LineRef::Edge(p, name)).collect();
    reference_frame_with(st, at, dir, &refs, exact)
}

/// [`reference_frame`] from references that may also be the design's axes (#33236). An axis's
/// line is the axis taken onto the face's plane; its distance grows toward the side of it the
/// hole is on, as for an edge the face does not border; from a hole on the axis (a distance of 0),
/// toward the side it was picked on. [`ReferenceFrame::edges`] lists the edges found, in order,
/// without the axes.
pub fn reference_frame_with(st: &ModelState, at: Vec3, dir: Vec3, refs: &[LineRef], exact: bool) -> Result<ReferenceFrame> {
    reference_frame_in(st, at, dir, refs, exact, &[])
}

/// [`reference_frame_with`] on one of the bodies `scope` names, when it names any (as
/// [`origin_frame`] takes its body): a feature that names the bodies it cuts measures its
/// references on them, so a body overlapping them at `at` that it leaves alone can't take the
/// face (#34880 review). Empty or `["*"]`: every body, and every body too for an edge that none
/// of those has ([`body_of_edges`]).
pub fn reference_frame_in(st: &ModelState, at: Vec3, dir: Vec3, refs: &[LineRef], exact: bool, scope: &[String]) -> Result<ReferenceFrame> {
    if refs.len() > MAX_HOLE_REFERENCES {
        return Err(DocError::Invalid(format!("a hole takes at most {MAX_HOLE_REFERENCES} reference edges")));
    }
    let dir: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
    let finite = |r: &LineRef| match r {
        LineRef::Edge(p, _) => p.is_finite(),
        LineRef::Axis { through, along, positive, .. } => through.is_finite() && along.is_finite() && positive.is_finite(),
    };
    if !at.is_finite() || !refs.iter().all(finite) {
        return Err(DocError::Invalid("reference edges need finite points".into()));
    }
    let picks: Vec<Pick> = refs.iter().filter_map(|r| if let LineRef::Edge(p, name) = r { Some((*p, *name)) } else { None }).collect();
    let b = body_of_edges(st, at, &picks, scope)?.ok_or_else(|| DocError::Invalid("no body at the hole for its reference edges".into()))?;
    let size = b.body.size().max(1e-9);
    // Each reference's edge, `None` for an axis; the edges count from 1 in the messages, in the
    // order the references are given.
    let mut found = Vec::with_capacity(refs.len());
    for (k, r) in refs.iter().enumerate() {
        found.push(match r {
            LineRef::Edge(p, name) => Some(find_edge(b, k, *p, *name, exact)?),
            LineRef::Axis { .. } => None,
        });
    }
    let edges: Vec<(Vec3, Vec3, usize)> = found.iter().flatten().copied().collect();
    let (face, origin, normal) = flat_face(b, at, dir, &edges)?.ok_or_else(|| {
        DocError::Invalid("reference edges need the hole on a flat face: no flat face facing the drill at the hole or along its edges".into())
    })?;
    use cad_geom::hole_lines;
    let (o3, n3) = (origin.into(), normal.into());
    // The side of a line (through `mid`, square to it along `across`) the hole is on.
    let hole_side = |mid: Vec3, across: Vec3| hole_lines::side_of(at.into(), mid.into(), across.into());
    let mut lines = Vec::with_capacity(refs.len());
    for (k, (r, edge)) in refs.iter().zip(&found).enumerate() {
        let line = match (r, edge) {
            (_, Some((a, z, _))) => {
                let l = hole_lines::edge_on_plane((*a).into(), (*z).into(), o3, n3)
                    .ok_or_else(|| DocError::Invalid(format!("reference edge {} is square to the face", k + 1)))?;
                let (mid, along, across) = (Vec3::from(l.point), Vec3::from(l.along), Vec3::from(l.across));
                // The side the face is on next to the edge; an edge the face doesn't border (or
                // borders on both sides) takes the side the hole is on.
                let side = face_side(b, face, mid, across, normal, size).unwrap_or_else(|| hole_side(mid, across));
                ReferenceLine { point: mid, along, toward: across * side, negative_side: false }
            }
            (LineRef::Axis { through, along: axis, positive, negative_side }, None) => {
                // The axis taken onto the face's plane: its part along the face, through the
                // origin's foot on the plane.
                let square = || DocError::Invalid(format!("reference {} is an axis square to the face: pick an axis along it", k + 1));
                let l = hole_lines::axis_on_plane((*through).into(), (*axis).into(), o3, n3).ok_or_else(square)?;
                let (point, along, across) = (Vec3::from(l.point), Vec3::from(l.along), Vec3::from(l.across));
                // On the axis the hole has no side of its own: the one it was picked on, so that a
                // distance raised from 0 moves it there (#34880 review). Pinned by
                // `a_feature_on_an_axis_leaves_it_on_the_side_it_was_picked`.
                let tol = (size * 1e-9).max(1e-9);
                let (side, negative_side) = hole_lines::side_of_or(at.into(), l.point, l.across, (*positive).into(), *negative_side, tol);
                ReferenceLine { point, along, toward: across * side, negative_side }
            }
            (LineRef::Edge(..), None) => return Err(DocError::Invalid(format!("reference edge {} no longer exists", k + 1))),
        };
        lines.push(line);
    }
    if let [a, b] = lines.as_slice()
        && !cad_geom::hole_lines::directions_cross(a.along.into(), b.along.into())
    {
        return Err(DocError::Invalid("the reference edges are parallel: pick edges that cross".into()));
    }
    Ok(ReferenceFrame { body: b.name.clone(), face, origin, normal, lines, edges: edges.iter().map(|(_, _, i)| *i).collect() })
}

/// The frame of the design's origin as a hole's reference (#33236), for a hole at `at` (on its
/// face) drilled along `dir`: as a reference circle's ([`circle_frame`]) whose centre is the
/// origin, moved along the drill onto the face's plane through `at`. Its offsets are measured
/// along the same directions as a circle's, square to the drill, so the drill must be square to a
/// flat face at `at`: on a tilted drill they would leave the face (#34880 review). With `carry`
/// (a seed resolved as the body was carried, [`datum_origin`]) the origin and the world
/// directions the offsets start from move and turn with it. It names the body the hole is
/// drilled into and no edge.
pub fn origin_frame(st: &ModelState, at: Vec3, dir: Vec3, carry: Option<&crate::Mat>, scope: &[String]) -> Result<CircleFrame> {
    let origin = datum_origin(carry);
    let down: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
    if !at.is_finite() {
        return Err(DocError::Invalid("the origin reference needs a finite hole point".into()));
    }
    let b = body_in(st, at, scope)?.ok_or_else(|| {
        DocError::Invalid(
            "the origin reference places a hole, or a cylinder's or cone's base, on a flat face, and no body is there: a base in empty space is placed from the origin by its own point".into(),
        )
    })?;
    // (a hole replayed in its own opening finds no face at `at` at all, while a point on a face
    // the drill runs along finds that face but no flat face it enters: that one is refused)
    let square = || DocError::Invalid("the origin reference needs the drill square to the face: tilt the hole or pick edges instead".into());
    match flat_face(b, at, down, &[])? {
        Some((_, _, normal)) if cad_geom::affine::direction_cosine(normal.into(), down.into()).is_none_or(|c| c.abs() < 1.0 - 1e-9) => {
            return Err(square());
        }
        Some(_) => {}
        None => {
            let tol = (b.body.size().max(1e-9) * 1e-4).max(1e-6);
            if nearest_exact_face(b, at, tol)?.is_some() {
                return Err(square());
            }
        }
    }
    let [x, y] = offset_axes_turned(down, carry)?;
    let lift = solidcraft_kernel::affine::distance_along(origin.into(), down.into(), at.into());
    let centre: Vec3 = solidcraft_kernel::affine::parallelogram_point(origin.into(), down.into(), x.into(), lift, 0.0).into();
    Ok(CircleFrame { body: b.name.clone(), edge: None, centre, x, y, radius: 0.0 })
}

/// The directions a reference circle's or the origin's offset is measured along, for a drill
/// along `down`: X along world X's part square to the drill (world Y's where the drill is along
/// world X), and Y the axis out of the material crossed with it.
fn offset_axes(down: Vec3) -> Result<[Vec3; 2]> {
    offset_axes_turned(down, None)
}

/// [`offset_axes`], with world X and Y turned by `carry` when given ([`origin_frame`],
/// [`CircleFrame::turned`]).
fn offset_axes_turned(down: Vec3, carry: Option<&crate::Mat>) -> Result<[Vec3; 2]> {
    let turned = |v: Vec3| -> [f64; 3] { carry.map_or(v, |m| crate::apply_vector(m, v)).into() };
    // The kernel's frame about the drill: its `y` is the offset's X, and its `x` the offset's Y.
    let [y, x] = solidcraft_kernel::affine::frame_axes(down.into(), turned(Vec3::new(1.0, 0.0, 0.0)))
        .or_else(|_| solidcraft_kernel::affine::frame_axes(down.into(), turned(Vec3::new(0.0, 1.0, 0.0))))
        .map_err(|_| DocError::Invalid("the reference circle's plane".into()))?;
    Ok([Vec3::from(x), Vec3::from(y)])
}

/// A reference circle's frame (#18047): its centre on the hole's face, and the directions its
/// offset is measured along.
#[derive(Clone, Debug, PartialEq)]
pub struct CircleFrame {
    /// The body and the circle's edge (its index in [`solidcraft_kernel::Body::edges`]); `None`
    /// for the design's origin ([`origin_frame`]).
    pub body: String,
    pub edge: Option<usize>,
    /// The circle's centre, on the hole's face (see [`circle_frame`]).
    pub centre: Vec3,
    /// Square to the circle's axis: world X projected, else world Y where the axis is world X.
    pub x: Vec3,
    /// Square to the circle's axis: the axis out of the material (against the drill) crossed
    /// with `x`.
    pub y: Vec3,
    pub radius: f64,
}

impl CircleFrame {
    /// The point at `offset` (X, Y) from the centre, on the hole's face.
    pub fn place(&self, offset: [f64; 2]) -> Result<Vec3> {
        let [ox, oy] = offset;
        if !(ox.is_finite() && ox.abs() < 1e9) {
            return Err(DocError::Invalid("the circle offset's X must be a length".into()));
        }
        if !(oy.is_finite() && oy.abs() < 1e9) {
            return Err(DocError::Invalid("the circle offset's Y must be a length".into()));
        }
        Ok(solidcraft_kernel::affine::parallelogram_point(self.centre.into(), self.x.into(), self.y.into(), ox, oy).into())
    }

    /// The circle with its offset measured along world X and Y as `carry` turns them, for a drill
    /// along `dir`, already turned: a feature resolved where the Moves after it carried its body has
    /// its offset turned with that body, as the origin's is ([`origin_frame`]). Unchanged without
    /// `carry`. Pinned by `copies_keep_their_offset_from_a_circle_on_a_turned_body`.
    pub(crate) fn turned(self, dir: Vec3, carry: Option<&crate::Mat>) -> Result<Self> {
        if carry.is_none() {
            return Ok(self);
        }
        let down: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
        let [x, y] = offset_axes_turned(down, carry)?;
        Ok(Self { x, y, ..self })
    }

    /// The offset (X, Y) of `p` from the centre.
    pub fn offset_of(&self, p: Vec3) -> [f64; 2] {
        let along = |axis: Vec3| solidcraft_kernel::affine::distance_along(self.centre.into(), axis.into(), p.into());
        [along(self.x), along(self.y)]
    }
}

/// The frame of the circle or arc edge at `edge` (a point on it, and its persistent name when it
/// has one), for a hole at `at` (on its face) drilled along `dir`. Its centre is the circle's
/// centre moved along the axis onto the face's plane through `at`, so the circle may lie at
/// another height than the face: the rim at a boss's foot places a hole on its top just as well. A fresh pick (`exact`) must lie on its edge; a stored one is found by its
/// name, else the edge nearest its point. The edge must be a circle or an arc whose axis is along
/// the drill. Read from the edge's exact curve.
pub fn circle_frame(st: &ModelState, at: Vec3, dir: Vec3, edge: (Vec3, Option<&str>), exact: bool) -> Result<CircleFrame> {
    circle_frame_in(st, at, dir, edge, exact, &[])
}

/// [`circle_frame`] on one of the bodies `scope` names, when it names any, as
/// [`reference_frame_in`] measures straight references and [`reference_names`] names the edge:
/// where two bodies meet at the hole and both have an edge at the pick, the circle is the one on
/// the body the feature cuts, which its edge name was given on (#34880 review). Empty or `["*"]`:
/// every body, and every body too for a circle that none of those has ([`body_of_edges`]).
pub fn circle_frame_in(st: &ModelState, at: Vec3, dir: Vec3, edge: (Vec3, Option<&str>), exact: bool, scope: &[String]) -> Result<CircleFrame> {
    let (p, name) = edge;
    let down: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
    if !at.is_finite() || !p.is_finite() {
        return Err(DocError::Invalid("a reference circle needs a finite point".into()));
    }
    let b = body_of_edges(st, at, &[edge], scope)?.ok_or_else(|| DocError::Invalid("no body at the hole for its reference circle".into()))?;
    let size = b.body.size().max(1e-9);
    let index = match name.filter(|n| !n.is_empty()) {
        Some(n) => crate::naming::locate_edge(b, n, p).map_err(|_| DocError::reselect(n))?.edge,
        None => {
            let reach = if exact { (size * 1e-2).max(1e-3) } else { size * 0.25 };
            match b.body.nearest_edge(p, (size * 1e-4).max(1e-6)) {
                Ok(Some((i, d))) if d <= reach => i,
                Err(e @ KernelError::Stopped(_)) => return Err(e.into()),
                _ if exact => return Err(DocError::Invalid(format!("reference circle: no edge at [{}, {}, {}]", p.x, p.y, p.z))),
                _ => return Err(DocError::Invalid("the reference circle no longer exists".into())),
            }
        }
    };
    let c = crate::kernel::edge_circle(&b.body, index)
        .ok_or_else(|| DocError::Invalid("the reference edge is not a circle or an arc: pick a round edge".into()))?;
    let axis: Vec3 = *c.axis;
    if solidcraft_kernel::affine::distance_along([0.0; 3], down.into(), axis.into()).abs() < 1.0 - 1e-6 {
        return Err(DocError::Invalid("the reference circle's axis is not along the hole's direction: pick a circle square to it".into()));
    }
    let [x, y] = offset_axes(down)?;
    // The circle's axis (along the drill) meets the face's plane through the hole's point at the
    // centre: the circle's centre moved along the drill by the hole point's distance along it.
    let lift = solidcraft_kernel::affine::distance_along(c.center.into(), down.into(), at.into());
    let centre: Vec3 = solidcraft_kernel::affine::parallelogram_point(c.center.into(), down.into(), x.into(), lift, 0.0).into();
    Ok(CircleFrame { body: b.name.clone(), edge: Some(index), centre, x, y, radius: c.radius })
}

/// Whether `p` lies on the flat face a reference frame was made for, its openings counted as
/// face: a hole may go on the centre of one already drilled there (#8919). Decided on the face's
/// exact surface and trim, then on the face with its inner loops taken away.
pub fn on_reference_face(st: &ModelState, frame: &ReferenceFrame, p: Vec3) -> bool {
    let Some(b) = st.bodies.iter().find(|b| b.name == frame.body) else { return false };
    lies_on_face(b, frame.face, p)
}

/// Whether `p` lies on the flat face a hole placed from the design's origin goes into at `at`
/// (drilled along `dir`), its openings counted as face, as [`on_reference_face`] decides for
/// reference edges: an offset that takes the centre off that face is refused, not drilled into
/// nothing (#34880 review). `None` where no such face is found at `at`: a base in empty space,
/// which a placement that must lie on a face refuses (#34880 review), while a hole replayed in
/// its own opening does not ask.
pub fn on_origin_face(st: &ModelState, at: Vec3, dir: Vec3, p: Vec3, scope: &[String]) -> Result<Option<bool>> {
    let down: Vec3 = solidcraft_kernel::affine::directed_unit(dir.into()).ok_or_else(|| DocError::Invalid("hole direction".into()))?.into();
    let Some(b) = body_in(st, at, scope)? else { return Ok(None) };
    let Some((face, _, _)) = flat_face(b, at, down, &[])? else { return Ok(None) };
    Ok(Some(lies_on_face(b, face, p)))
}

/// Whether `p` lies on face `face` of `b`, or in one of its openings: decided on the face's exact
/// surface and trim, then on the face with its inner loops taken away.
fn lies_on_face(b: &ModelBody, face: usize, p: Vec3) -> bool {
    let tol = (b.body.size() * 1e-4).max(1e-6);
    if matches!(b.body.point_lies_on_face(face, p, tol), Ok(Some(_))) {
        return true;
    }
    // Not on the face itself: maybe in one of its openings. Untrim fails on a face without one.
    crate::kernel::untrim(&b.body, face, crate::kernel::UntrimHoles::All, false, false)
        .is_ok_and(|whole| matches!(whole.point_lies_on_face(0, p, tol), Ok(Some(_))))
}

/// The persistent names of the edges at `edges`, on the body the hole at `at` is drilled into
/// (empty where an edge has none).
pub fn reference_edge_names(st: &ModelState, at: Vec3, edges: &[Vec3], scope: &[String]) -> Vec<String> {
    // a part scope is its part's bodies, as evaluation reads it
    let scope = crate::scope_bodies(st, scope);
    // found as the placement finds it, so the name and the place come from the same body
    let picks: Vec<Pick> = edges.iter().map(|&p| (p, None)).collect();
    match body_of_edges(st, at, &picks, &scope) {
        Ok(Some(b)) => crate::naming::edge_names_at(b, edges),
        _ => Vec::new(),
    }
}

/// The point `base` names, each coordinate read in `doc`'s length unit as the feature reads it
/// (#34482): a base saved with its unit (an inch design writes one) is where it says, where a
/// plain number parse found no number (#34880 review).
pub fn base_point(doc: &crate::Document, base: &crate::PointExpr) -> Option<Vec3> {
    let length = crate::expr::Kind::Length;
    let vals = doc.evaluation_values();
    let c = |e: &crate::Expr| crate::Document::eval_as_features(&vals, e.as_str(), length).ok();
    let [x, y, z] = base;
    Some(Vec3::new(c(x)?, c(y)?, c(z)?))
}

/// The persistent names of a cylinder's (#6380) or a cone's (#24230) reference edges, on the body
/// it stands on at `base` ([`base_point`]).
pub fn cylinder_edge_names(
    doc: &crate::Document,
    st: &ModelState,
    base: &crate::PointExpr,
    references: &[crate::HoleReference],
    scope: &[String],
) -> Vec<String> {
    reference_names(st, base_point(doc, base).unwrap_or(Vec3::ZERO), references, scope)
}

/// The persistent names of a hole's (or a cylinder's) references, one per reference, on the body
/// at `at`: an edge's name, empty for one with none and for the design's datums (#33236), which
/// are found by what they are, not by name. The body is one of those `scope` names (the feature's
/// participants; empty or `*` for every body), as [`reference_frame_in`] measures the references
/// on it: two parts drawn alike overlap in their own frames, and an edge named on the other part's
/// body would not be found on the one drilled (#34880). An edge none of those has is named on the
/// body that has it, where the placement finds it too ([`body_of_edges`]).
pub fn reference_names(st: &ModelState, at: Vec3, references: &[crate::HoleReference], scope: &[String]) -> Vec<String> {
    // The body is found from the real edges alone, as the placement finds it: a datum's point
    // (the origin) would pull it toward a body near the origin (#34880 review).
    let edges: Vec<Vec3> = references.iter().filter(|r| r.datum.is_none()).map(|r| r.edge.0).collect();
    let named = reference_edge_names(st, at, &edges, scope);
    // no body found for the edges: no names, as for any reference that finds none
    if named.len() < edges.len() {
        return Vec::new();
    }
    let mut found = named.into_iter();
    references.iter().map(|r| if r.datum.is_some() { String::new() } else { found.next().unwrap_or_default() }).collect()
}

/// [`reference_names`] for references sent again (`timeline.edit`): an edge sent at the point it was
/// saved at (one of `saved`, named in `names`) keeps its edge's name while that edge is still on
/// the body, for another edge may lie at the point by now. The body is then found by that name
/// too, as the placement finds it. Any other point names the edge it lies on.
pub fn resent_reference_names(
    st: &ModelState,
    at: Vec3,
    references: &[crate::HoleReference],
    saved: &[crate::HoleReference],
    names: &[String],
    scope: &[String],
) -> Vec<String> {
    let mut out = reference_names(st, at, references, scope);
    // The nearest of them: two edges may be picked closer together than the reading of a number.
    let kept = |p: Vec3| {
        let named = || saved.iter().zip(names).filter(|(r, n)| r.datum.is_none() && !n.is_empty());
        let nearest = cad_geom::hole_lines::nearest_within(named().map(|(r, _)| r.edge.0.into()), p.into(), 1e-9)?;
        named().nth(nearest).map(|(_, n)| n.as_str())
    };
    let mut picks: Vec<Pick> = references.iter().filter(|r| r.datum.is_none()).map(|r| (r.edge.0, kept(r.edge.0))).collect();
    if picks.iter().all(|(_, name)| name.is_none()) {
        return out;
    }
    let scope = crate::scope_bodies(st, scope);
    let Ok(Some(mut b)) = body_of_edges(st, at, &picks, &scope) else { return out };
    let has = |b: &ModelBody, (p, name): Pick| name.is_some_and(|n| crate::naming::locate_edge(b, n, p).is_ok());
    // an edge that is gone is no longer looked for: the body is then the one its point is on
    if picks.iter().any(|&(p, name)| name.is_some() && !has(b, (p, name))) {
        for pick in &mut picks {
            if !has(b, *pick) {
                pick.1 = None;
            }
        }
        let Ok(Some(found)) = body_of_edges(st, at, &picks, &scope) else { return out };
        b = found;
    }
    // named on that one body, a new pick by the edge at its point
    let there = crate::naming::edge_names_at(b, &picks.iter().map(|&(p, _)| p).collect::<Vec<_>>());
    out.resize(references.len(), String::new());
    let edges = out.iter_mut().zip(references).filter(|(_, r)| r.datum.is_none()).map(|(slot, _)| slot);
    for (k, (slot, &pick)) in edges.zip(&picks).enumerate() {
        *slot = match pick.1.filter(|_| has(b, pick)) {
            Some(n) => n.to_string(),
            None => there.get(k).cloned().unwrap_or_default(),
        };
    }
    out
}

/// A hole's straight references as [`reference_frame_with`] takes them: an edge with its stored
/// name (`names`, one per reference), or the axis a datum names (#33236), moved by `carry` when
/// given (a seed resolved as the body was carried, [`datum_origin`]).
pub fn line_refs<'a>(references: &[crate::HoleReference], names: &'a [String], carry: Option<&crate::Mat>) -> Vec<LineRef<'a>> {
    references
        .iter()
        .enumerate()
        .map(|(i, r)| match r.datum.and_then(crate::HoleDatum::axis) {
            Some(axis) => {
                let turned = |v: Vec3| carry.map_or(v, |m| crate::apply_vector(m, v));
                LineRef::Axis {
                    through: datum_origin(carry),
                    along: turned(axis),
                    positive: turned(Vec3::new(1.0, 1.0, 1.0)),
                    negative_side: r.negative_side,
                }
            }
            None => LineRef::Edge(r.edge.0, names.get(i).map(String::as_str)),
        })
        .collect()
}

/// The side of an axis a feature was picked on ([`crate::HoleReference::negative_side`]), taken from
/// the references it had to those an edit sends for the same axis: the edit cannot say it, and at
/// a distance of 0 the place does not show it (#34880 review).
pub fn keep_axis_sides(before: &[crate::HoleReference], now: &mut [crate::HoleReference]) {
    for r in now.iter_mut().filter(|r| r.datum.is_some()) {
        r.negative_side |= before.iter().any(|b| b.datum == r.datum && b.negative_side);
    }
}

/// The design's origin as a hole's references see it: where `carry` takes it, when a seed is
/// resolved as the body was carried by the Moves after the hole, so the origin and axes follow the
/// body as its edges do; else the origin itself.
pub fn datum_origin(carry: Option<&crate::Mat>) -> Vec3 {
    carry.map_or(Vec3::ZERO, |m| crate::apply_point(m, Vec3::ZERO))
}

/// The body the origin reference of a feature at `p` measures on: the nearest among the bodies
/// `scope` names when it names any: a hole that names the bodies it cuts takes its face there, so a
/// body overlapping them at `p` that the hole leaves alone can't take it (#34880 review). Empty or
/// `["*"]`: every body.
fn body_in<'a>(st: &'a ModelState, p: Vec3, scope: &[String]) -> Result<Option<&'a ModelBody>> {
    Ok(nearest_with_edges(&bodies_near(st, p, |b| in_scope(scope, &b.name))?, &[]).map(|(b, _)| b))
}

/// Whether the body `name` is among those `scope` names: every body for an empty scope or `*`.
fn in_scope(scope: &[String], name: &str) -> bool {
    scope.is_empty() || scope.iter().any(|s| s == "*" || s == name)
}

/// The bodies feature `f` measures its references on, as evaluation places it and its dialog
/// shows it (#34880 review): a Hole's, Cylinder's or Cone's participants, a part scope as that
/// part's bodies, and with target features those they make now; for a Hole that names none, the
/// bodies it cuts by default, its component's own ([`ModelBody::in_default_scope`]), not another
/// component's body that shares its face. Empty (every body) for any other feature, and for a Hole
/// whose component holds no body. Pinned by
/// `references_are_measured_on_the_bodies_the_target_features_make`.
pub fn reference_scope(st: &ModelState, f: &crate::Feature) -> Vec<String> {
    use crate::FeatureKind;
    match f.kind {
        FeatureKind::Hole { .. } | FeatureKind::Cylinder { .. } | FeatureKind::Cone { .. } if !f.participant_features.is_empty() => {
            // The names a feature with target features cuts, as evaluation resolves them: neither
            // every body nor a part's stands beside them.
            let mut names: Vec<String> = f.participants.iter().filter(|n| *n != "*" && !n.starts_with(crate::PART_SCOPE)).cloned().collect();
            for made in f.participant_features.iter().flat_map(|id| st.feature_body_names(id.0)) {
                if !names.iter().any(|n| n == made) {
                    names.push(made.to_string());
                }
            }
            names
        }
        FeatureKind::Hole { .. } if f.participants.is_empty() => st.bodies.iter().filter(|b| b.in_default_scope(f)).map(|b| b.name.clone()).collect(),
        FeatureKind::Hole { .. } | FeatureKind::Cylinder { .. } | FeatureKind::Cone { .. } => {
            crate::eval::scope_bodies(st, &f.participants).into_owned()
        }
        _ => Vec::new(),
    }
}

/// Carries the design's origin and axes that `kind`'s references are measured from (#33236) by `m`,
/// the map its geometry was just taken by: the hole, cylinder or cone keeps its place in the
/// world while its offsets and distances stay as written. Composed onto the frame an earlier move
/// gave them. Every command that takes a feature into another frame calls it: Move Features, a
/// paste, and a copy of a component a root feature cuts (#34880 review). Pinned by
/// `a_copied_component_keeps_a_hole_from_the_air_placed_from_the_origin_or_the_axes`.
pub fn carry_datums(kind: &mut crate::FeatureKind, m: &crate::Mat) {
    use crate::FeatureKind;
    if let FeatureKind::Hole { references, .. } | FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. } = kind {
        for r in references.iter_mut().filter(|r| r.datum.is_some()) {
            r.datum_frame = Some(r.datum_frame.map_or(*m, |d| crate::mat_mul(m, &d)));
            // its point is the origin, which the design does not save, not a pick the map moves
            r.edge = crate::Position(Vec3::ZERO);
        }
    }
}

/// The model a hole's position, and so its references and the face it starts on, are found in: for
/// one placed from the air, whose position is in the frame of its component `component`, the
/// bodies where that component sees them, as evaluation drills it. Every other feature's position
/// is in the frame of the body it stands on: the model itself (#34880 review). Pinned by
/// `a_hole_from_the_air_over_a_moved_component_is_placed_from_its_references` and
/// `resetting_the_direction_of_a_hole_from_the_air_reads_the_face_where_its_component_shows_it`.
pub fn reference_state<'a>(doc: &crate::Document, st: &'a ModelState, kind: &crate::FeatureKind, component: u64) -> std::borrow::Cow<'a, ModelState> {
    match kind {
        crate::FeatureKind::Hole { position_in_component: true, .. } => {
            crate::state_in_frame(doc, st, component).unwrap_or(std::borrow::Cow::Borrowed(st))
        }
        _ => std::borrow::Cow::Borrowed(st),
    }
}

/// A picked reference edge: a point on it, and its stored name when it has one.
type Pick<'a> = (Vec3, Option<&'a str>);

/// How a body has the edges a feature's references name, worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HasEdges {
    /// One of them is not on it: no edge of that name, or no edge at the point of one without.
    NotAll,
    /// All are on it, one of them by its name alone: that edge has moved off its point since.
    ByName,
    /// All are on it, each through its point.
    AtPoints,
}

/// How `b` has the edges `picks`, each looked up as [`find_edge`] does.
fn has_edges(b: &ModelBody, picks: &[Pick]) -> HasEdges {
    let reach = (b.body.size() * 1e-2).max(1e-3);
    let one = |&(p, name): &Pick| match name.filter(|n| !n.is_empty()).map(|n| crate::naming::locate_edge(b, n, p)) {
        Some(Ok(hit)) if hit.on_point => HasEdges::AtPoints,
        Some(Ok(_)) => HasEdges::ByName,
        Some(Err(_)) => HasEdges::NotAll,
        None if matches!(b.body.nearest_edge(p, (b.body.size() * 1e-4).max(1e-6)), Ok(Some((_, d))) if d <= reach) => HasEdges::AtPoints,
        None => HasEdges::NotAll,
    };
    picks.iter().map(one).min().unwrap_or(HasEdges::AtPoints)
}

/// A (non-mesh) body near a feature: its place in the design's list, how far its surface is, and
/// the body.
type Near<'a> = (usize, f64, &'a ModelBody);

/// How much further from a point than the nearest body `b` may be and still count as equally near
/// (parts that touch there).
fn tie(b: &ModelBody) -> f64 {
    (b.body.size() * 1e-4).max(1e-6)
}

/// Of the bodies `keep` accepts, those nearest `p`, equally near ones among them, with their exact
/// distances from it, in the design's order. The window asks this while an edge is picked, so only
/// the bodies whose exact box comes as near `p` as the nearest surface are measured, and of those
/// only the faces that do: measuring every face of a design of a thousand parts held it for seconds
/// (#39304).
fn bodies_near<'a>(st: &'a ModelState, p: Vec3, keep: impl Fn(&ModelBody) -> bool) -> Result<Vec<Near<'a>>> {
    // Each body with how far its exact box is from `p`, nearest first. One whose box the kernel
    // can't give is never ruled out by it.
    let mut boxed: Vec<Near> = st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.body.is_mesh() && keep(b))
        .map(|(i, b)| (i, Some(crate::eval::box_dist(b, p)).filter(|d| d.is_finite()).unwrap_or(0.0), b))
        .collect();
    boxed.sort_by(|a, b| a.1.total_cmp(&b.1));
    // `p` lies on a body, as nearly every hole's point does: that body says how near is near.
    let mut nearest = f64::INFINITY;
    for (_, apart, b) in &boxed {
        if *apart <= tie(b)
            && let Some((d, _)) = nearest_exact_face(b, p, tie(b))?
        {
            nearest = d;
            break;
        }
    }
    let mut near = Vec::new();
    for (i, apart, b) in boxed {
        // Twice the tie, so that a box's own rounding never rules out a body that ties.
        let reach = nearest + 2.0 * tie(b);
        if apart <= reach
            && let Some((d, _)) = nearest_exact_face(b, p, reach)?
        {
            nearest = nearest.min(d);
            near.push((i, d, b));
        }
    }
    near.sort_by_key(|(i, _, _)| *i);
    Ok(near)
}

/// The body whose surface is nearest, and how it has the edges `picks`; of the bodies equally near
/// (parts that touch there), the first the edges run along, so a reference edge picked on one part
/// is not looked for on the part beside it.
fn nearest_with_edges<'a>(near: &[Near<'a>], picks: &[Pick]) -> Option<(&'a ModelBody, HasEdges)> {
    let nearest = near.iter().map(|(_, d, _)| *d).min_by(f64::total_cmp)?;
    let tied = near.iter().filter(|(_, d, b)| *d <= nearest + tie(b));
    let mut best: Option<(&ModelBody, HasEdges)> = None;
    for (_, _, b) in tied {
        let has = has_edges(b, picks);
        if best.is_none_or(|(_, was)| has > was) {
            best = Some((b, has));
        }
        if has == HasEdges::AtPoints {
            break;
        }
    }
    best
}

/// The nearest body of all, of equally near ones the first the `edges` run along.
#[cfg(test)]
fn body_for<'a>(st: &'a ModelState, p: Vec3, edges: &[Vec3]) -> Result<Option<&'a ModelBody>> {
    let picks: Vec<Pick> = edges.iter().map(|&q| (q, None)).collect();
    Ok(nearest_with_edges(&bodies_near(st, p, |_| true)?, &picks).map(|(b, _)| b))
}

/// The body the picked edges `picks` of a feature at `at` are read on, for its place and for the
/// names it keeps ([`reference_names`]) alike. Of the bodies `scope` names, the ones it cuts, the
/// nearest at `at`: where two bodies meet there and both have such an edge, the one that is cut
/// has it (#34880 review), unless another body has one closer to a pick without a name: a thin
/// sheet on the cut body, whose own edges lie within reach of a pick on the sheet's (bherbruck).
/// An edge that body has not is looked for on every body, as designs saved
/// by 0.70.0 have it: a cylinder that stands on one body and cuts another is placed from the edges
/// of the one it stands on. An edge the cut body has by its name alone, moved off its point, stays
/// that body's unless another body has it at the point (two placements of one part name their
/// edges alike).
///
/// Pinned by `a_reference_edge_on_a_body_the_feature_leaves_alone_places_it`,
/// `a_reference_edge_on_a_thin_sheet_is_not_taken_from_the_body_under_it` and
/// `references_saved_by_0_70_on_a_body_left_alone_open_as_they_were`.
fn body_of_edges<'a>(st: &'a ModelState, at: Vec3, picks: &[Pick], scope: &[String]) -> Result<Option<&'a ModelBody>> {
    let mut near = bodies_near(st, at, |b| in_scope(scope, &b.name))?;
    let cut = nearest_with_edges(&near, picks);
    // How far a body's edges pass from the picks without a name, at most.
    let gap = |b: &ModelBody| {
        let unnamed = picks.iter().filter(|(_, name)| name.is_none_or(str::is_empty));
        let far = |&(p, _): &Pick| b.body.nearest_edge(p, (b.body.size() * 1e-4).max(1e-6)).ok().flatten().map_or(f64::INFINITY, |(_, d)| d);
        unnamed.map(far).fold(0.0, f64::max)
    };
    let mut closer_than = None;
    if let Some((b, HasEdges::AtPoints)) = cut {
        // A pick without a name is found within a reach that can span a thin body: the edge is
        // the cut body's only where no other body has one closer to the pick.
        let most = gap(b) - (b.body.size() * 1e-4).max(1e-6);
        if most <= 0.0 || !st.bodies.iter().any(|o| !o.body.is_mesh() && gap(o) < most) {
            return Ok(Some(b));
        }
        closer_than = Some(most);
    }
    let by_name = matches!(cut, Some((_, HasEdges::ByName)));
    near.extend(bodies_near(st, at, |b| !in_scope(scope, &b.name) && (!by_name || has_edges(b, picks) == HasEdges::AtPoints))?);
    // in the design's order, which decides between bodies that are alike in all else
    near.sort_by_key(|(i, _, _)| *i);
    // Of the bodies nearest at `at`, those with an edge closer to the picks come first: the cut
    // body has one within reach too, and would be taken again as the first that has any (#34880
    // review). Pinned by `a_reference_edge_beside_an_axis_is_the_closer_bodys`.
    if let Some(gap_of_cut) = closer_than {
        let nearest = near.iter().map(|(_, d, _)| *d).fold(f64::INFINITY, f64::min);
        let closer: Vec<Near> = near.iter().copied().filter(|(_, d, b)| *d <= nearest + tie(b) && gap(b) < gap_of_cut).collect();
        if let Some((b, HasEdges::AtPoints)) = nearest_with_edges(&closer, picks) {
            return Ok(Some(b));
        }
    }
    let found = match nearest_with_edges(&near, picks) {
        Some((_, has)) if by_name && has != HasEdges::AtPoints => cut,
        any => any,
    };
    Ok(found.map(|(b, _)| b))
}

/// Reference edge `k` (its ends, and its canonical index), found by `name` (a name that finds
/// no edge fails, asking for the edge to be picked again), else by the edge nearest `p`: one
/// that runs through `p` for a fresh pick, within a quarter of the body for a stored one. It
/// must be straight.
fn find_edge(b: &ModelBody, k: usize, p: Vec3, name: Option<&str>, exact: bool) -> Result<(Vec3, Vec3, usize)> {
    let size = b.body.size().max(1e-9);
    let by_name = match name.filter(|n| !n.is_empty()) {
        Some(n) => Some(crate::name_lookup::locate_line_edge(b, n, p).map_err(|_| DocError::reselect(n))?.edge),
        None => None,
    };
    let i = match by_name {
        Some(i) => i,
        None => {
            let reach = if exact { (size * 1e-2).max(1e-3) } else { size * 0.25 };
            b.body.nearest_edge(p, (size * 1e-4).max(1e-6))?.filter(|(_, d)| *d <= reach).map(|(i, _)| i).ok_or_else(|| {
                DocError::Invalid(if exact {
                    format!("reference edge {}: no edge at [{}, {}, {}]", k + 1, p.x, p.y, p.z)
                } else {
                    format!("reference edge {} no longer exists", k + 1)
                })
            })?
        }
    };
    let ends = if let Some(line) = b.body.edge_line(i) {
        Some((line.start, line.end))
    } else {
        // Sample the exact curve, never the cached display tessellation. Keep main's
        // chord test for straight splines and intersection curves.
        let curves = b.body.edge_polylines((size * 1e-7).max(1e-8))?;
        curves.get(i).and_then(|e| {
            let (a, z) = (*e.first()?, *e.last()?);
            let len = a.dist(z);
            (len > size * 1e-9 && e.iter().all(|q| q.dist_to_segment(a, z) <= 1e-5 * (1.0 + len))).then_some((a, z))
        })
    };
    let (a, z) = ends.ok_or_else(|| DocError::Invalid(format!("reference edge {} is not straight: pick a straight edge", k + 1)))?;
    Ok((a, z, i))
}

/// The flat face a referenced hole goes into (its index, a point on it and its outward normal):
/// the one under `at` when it faces the drill, preferring a face the reference edges border when
/// `at` lies in its plane (so a replayed hole whose opening sits over a shallow blind bore bottom
/// still picks the outer wall, #23221), else, for a centre in a drilled opening, the flat face in
/// its plane most square to the drill, then nearest (#23504), else the one the edges border that
/// faces it most.
fn flat_face(b: &ModelBody, at: Vec3, dir: Vec3, edges: &[(Vec3, Vec3, usize)]) -> Result<Option<(usize, Vec3, Vec3)>> {
    let size = b.body.size().max(1e-9);
    let tol = (size * 1e-4).max(1e-6);
    let plane = |f: usize| match crate::kernel::face_surface(&b.body, f) {
        // Outward, so against the drill.
        Some(crate::kernel::FaceSurface::Plane { normal, point }) => {
            let normal: Vec3 = normal.into();
            let n = if normal.dot(dir) > 0.0 { -normal } else { normal };
            (n.dot(dir) < -1e-3).then_some((f, point, n))
        }
        _ => None,
    };
    // The faces every edge borders.
    let topology = b.body.topology();
    let mut faces = edges.first().map(|(_, _, i)| topology.edge_faces(*i)).unwrap_or_default();
    for (_, _, i) in edges.iter().skip(1) {
        let theirs = topology.edge_faces(*i);
        faces.retain(|f| theirs.contains(f));
    }
    let at_face = nearest_exact_face(b, at, tol)?.and_then(|(_, f)| plane(f));
    if let Some(hit) = at_face
        && faces.contains(&hit.0)
    {
        return Ok(Some(hit));
    }
    let shared: Vec<(usize, Vec3, Vec3)> = faces.into_iter().filter_map(plane).collect();
    let by_drill = |x: &(usize, Vec3, Vec3), y: &(usize, Vec3, Vec3)| x.2.dot(dir).total_cmp(&y.2.dot(dir));
    let coplanar = shared.iter().copied().filter(|hit| b.body.planar_face(hit.0).is_some_and(|pl| pl.height(at).abs() <= tol)).min_by(by_drill);
    if let Some(hit) = coplanar {
        return Ok(Some(hit));
    }
    // A hole already drilled (a mirror or pattern replaying it) has its centre in the opening,
    // with no face under it: the face it was drilled into is a flat face in the centre's plane
    // that faces the drill, whether or not the reference edges border it (#23504). The drill
    // removed everything within its radius of the centre, so the faces left all lie that far or
    // farther; of those, the one square to the drill wins over one at an angle that meets it
    // along a line through the centre (a chamfer's hinge), then the nearest, by exact distance.
    let drilled_into = || {
        let near = b.body.faces_within(at, size).ok()?;
        let square = |x: &(f64, (usize, Vec3, Vec3))| x.1.2.dot(dir);
        near.into_iter()
            .filter(|(f, _)| b.body.planar_face(*f).is_some_and(|pl| pl.height(at).abs() <= tol))
            .filter_map(|(f, d)| plane(f).map(|hit| (d, hit)))
            .min_by(|x, y| {
                let (sx, sy) = (square(x), square(y));
                if (sx - sy).abs() > 1e-9 { sx.total_cmp(&sy) } else { x.0.total_cmp(&y.0) }
            })
            .map(|(_, hit)| hit)
    };
    Ok(at_face.or_else(drilled_into).or_else(|| shared.into_iter().min_by(by_drill)))
}

/// Which side of an edge (through `mid`, square to it in the plane along `across`) face `face`
/// lies on: +1 or −1, or `None` when both sides or neither are that face.
fn face_side(b: &ModelBody, face: usize, mid: Vec3, across: Vec3, normal: Vec3, size: f64) -> Option<f64> {
    let step = (size * 1e-3).max(1e-6);
    let lands = |s: f64| {
        let point = solidcraft_kernel::affine::parallelogram_point(mid.into(), across.into(), normal.into(), s * step, 0.0);
        matches!(b.body.point_lies_on_face(face, point.into(), step * 1e-3), Ok(Some(_)))
    };
    match (lands(1.0), lands(-1.0)) {
        (true, false) => Some(1.0),
        (false, true) => Some(-1.0),
        _ => None,
    }
}

/// The nearest face within `reach` of `p` by exact trimmed-surface distance, independent of the
/// display plan ([`exact_face_distances`]).
pub(crate) fn nearest_exact_face(b: &ModelBody, p: Vec3, reach: f64) -> Result<Option<(f64, usize)>> {
    let measured = exact_face_distances(b, p, reach)?;
    Ok(measured.into_iter().map(|(f, d)| (d, f)).reduce(|near, next| if next.0 < near.0 { next } else { near }))
}

/// Every face of `b` within `reach` of `p` that can be measured, in face order, with its exact
/// distance, one kernel call a face. Only the faces whose box is within a finite reach are
/// measured, as each measurement reads the whole body again: a face is never nearer than its box
/// by this same measurement ([`solidcraft_kernel::Body::face_boxes`]). Every face when the reach
/// has no limit or the kernel can't box them.
pub(crate) fn exact_face_distances(b: &ModelBody, p: Vec3, reach: f64) -> Result<Vec<(usize, f64)>> {
    let boxes = if reach.is_finite() { b.body.face_boxes() } else { None };
    not_stopped()?;
    let mut measured = Vec::new();
    for f in 0..b.body.face_count() {
        if boxes.as_ref().and_then(|boxes| boxes.get(f)).is_some_and(|x| x.distance_to(p) > reach) {
            continue;
        }
        // A face solved in closed form has no check of its own.
        not_stopped()?;
        #[cfg(test)]
        crate::eval::cost_tests::count(|c| c.faces_alone += 1);
        let hit = match b.body.closest_to_point(&[f], &[], p.into()) {
            Ok(hit) => hit,
            Err(e @ KernelError::Stopped(_)) => return Err(e.into()),
            // A face that cannot be measured does not take the others' place.
            Err(_) => None,
        };
        measured.extend(hit.filter(|hit| hit.distance <= reach).map(|hit| (f, hit.distance)));
    }
    Ok(measured)
}

/// An error once the work over this thread was stopped.
pub(crate) fn not_stopped() -> Result<()> {
    if solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled()) {
        return Err(KernelError::Stopped("the nearest face to a point: cancelled".into()).into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "hole_reference_tests.rs"]
mod tests;
