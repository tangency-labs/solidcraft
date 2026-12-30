//! (Not upstream) Which faces of a loose body belong together where two solids share a whole
//! wall (#39035, #40899).
//!
//! The stitch pairs the free edges that lie on each other one edge at a time
//! ([`super::p2`]). Round a wall that two solids share, each edge has four faces: the wall of
//! the one, the wall of the other, and the next face of each. The two walls leave the edge in
//! the same direction, so nothing at that edge says which of them goes with which side, and
//! two edges of one wall can be paired differently. The result is then one closed shell through
//! both solids, one wall is lost, and the volume is the difference of the two.
//!
//! What the pairing misses is where the material is. Every closed shell bounds material, and at a
//! wall that two solids share there is material on both sides of it. Going round such an edge
//! from the wall, each single face is where the material ends or begins again, so the faces that
//! bound one piece of material there are of one solid ([`across_material`]). [`shells_apart`]
//! joins the faces by that and by the edges that leave no choice, so each solid can be sewn
//! alone. Solids that touch along part of a wall only (a longer tube round a tube, a box flush in
//! another's corner) share edges, or lie with a corner on the other's edge, and are told apart
//! the same way. A body of one shell, or of shells that don't touch, costs one pass over its free
//! edges and is left to the stitch as it is.
//!
//! [`filled_twice`] is the same rule read backwards, of a sewn body: where two of its walls lie on
//! each other, no two pieces of its material may take the same space.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_section::station::as_b_spline;
use crate::boolean::api_brep::coincidence_bound;
use crate::boolean::merge::coincident_edges::analytic_surfaces_coincide;
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::{Result, SM_FALSE};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tree::{NodeGeomType, Tree};
use crate::heal::stitch::p2::edge_box;
use crate::kernel::Kernel;
use crate::math::{det, Vec3, PI};
use crate::nurbs::crv_deviation::{certified_rational_distance_by_span, norm_up};
use crate::query::edge as query_edge;
use crate::query::face::p1::{point_inside_face, surface_comparison_extent};
use crate::surface::bspline_coincide::certify_nurbs_within_tolerance;
use crate::surface::offset_wall::kept_bound_proved;
use crate::topology::brep::p1 as bp1;
use crate::topology::edgeuse::p1::{self as edgeuse, edge_is_lamina};
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p2::{interior_line_samples, upward_faceuse};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId};
use crate::Point3;

/// Pairs of edges compared between two polls of the kernel's cancel token.
const POLL_PAIRS: usize = 1024;

/// What a cancelled call names.
const OP: &str = "stitch::shells_apart";

/// Directions round an edge no further apart than this (radians) are one direction. Two walls that
/// are one surface leave their edge in one direction but for the rounding of the two evaluations
/// and a gap of the stitch's tolerance.
const ONE_DIRECTION: f64 = 1e-3;

/// Directions round an edge further apart than this (radians) are two. Between the two bounds, as
/// where a face leaves an edge tangent to another, nothing is said of the edge.
const TWO_DIRECTIONS: f64 = 1e-2;

/// An edge, with what is read of it once.
struct Rim {
    edge: EdgeId,
    /// Of a free edge, its one face, as an index into the body's faces.
    face: usize,
    closed: bool,
    ends: [Point3; 2],
    /// The middle of its ends; of a closed edge, the middle of four points a quarter apart, so
    /// that two circles agree wherever each starts.
    centre: Point3,
    /// The mean distance of those four points from it, which tells concentric circles apart; 0
    /// of an open edge.
    radius: f64,
}

/// A union-find over `0..n`. Looking for a root shortens the way to it, so faces joined in falling
/// order leave no chain to walk again each time.
struct Sets(Vec<Cell<usize>>);

impl Sets {
    fn new(n: usize) -> Self {
        Self((0..n).map(Cell::new).collect())
    }

    fn root(&self, mut i: usize) -> usize {
        while let Some(up) = self.0.get(i) {
            if up.get() == i {
                break;
            }
            if let Some(above) = self.0.get(up.get()) {
                up.set(above.get());
            }
            i = up.get();
        }
        i
    }

    /// Joins the sets of `a` and `b`; the smaller root stays, so the outcome does not depend on
    /// the order of the joins.
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(up) = self.0.get(a.max(b)) {
            up.set(a.min(b));
        }
    }
}

/// What the loose faces of a body say of its shells ([`shells_apart`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shells {
    /// No two shells touch: the stitch has no choice to make.
    Alone,
    /// The faces of each of the closed shells, two or more, that touch.
    Apart(Vec<Vec<FaceId>>),
    /// More than two free edges lie on each other somewhere, and the faces there don't say which
    /// shell each is of. A sewn body is then to be asked whether it is right ([`filled_twice`]).
    Unclear,
}

/// The faces of each of the closed shells among `b`'s loose faces, where there are two or more
/// and their free edges touch within `tolerance`. `b` keeps its shape; the face queries may give
/// its edge uses trim curves.
///
/// # Errors
///
/// Those of the topology, curve and face queries.
pub fn shells_apart(k: &Kernel, b: &mut Brep, tolerance: f64) -> Result<Shells> {
    let faces = bp1::faces(b, None)?;
    let index: BTreeMap<FaceId, usize> = faces.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let rims = free_rims(k, b, &index)?;
    if rims.is_empty() {
        return Ok(Shells::Alone);
    }
    // First by the ends and centres of the edges alone, which costs no solve: most bodies are
    // one shell and end here. Only then along the curves.
    for along in [false, true] {
        let clusters = clusters(k, b, &rims, tolerance, along)?;
        let crowded = clusters.iter().any(|c| c.len() > 2);
        if crowded && !along {
            continue;
        }
        let unsaid = if crowded {
            Shells::Unclear
        } else {
            Shells::Alone
        };
        let Some(sets) = shells(k, b, &faces, &index, &rims, &clusters, tolerance)? else {
            return Ok(unsaid);
        };
        let several = rims.iter().any(|r| sets.root(r.face) != sets.root(0));
        if !(several && touch(k, b, &rims, &clusters, &sets, tolerance)?) {
            return Ok(unsaid);
        }
        if along {
            let mut lists: BTreeMap<usize, Vec<FaceId>> = BTreeMap::new();
            for (i, &f) in faces.iter().enumerate() {
                lists.entry(sets.root(i)).or_default().push(f);
            }
            return Ok(Shells::Apart(lists.into_values().collect()));
        }
    }
    Ok(Shells::Alone)
}

/// The faces joined into closed shells by the free edges that lie on each other (`clusters`),
/// `None` where that leaves a face open or a wall undecided.
fn shells(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    index: &BTreeMap<FaceId, usize>,
    rims: &[Rim],
    clusters: &[Vec<usize>],
    tolerance: f64,
) -> Result<Option<Sets>> {
    // An edge with an odd number of faces is no closed shell's.
    if clusters.iter().any(|c| c.len() % 2 == 1) {
        return Ok(None);
    }
    let Some(twins) = twins(k, b, faces, rims, clusters, tolerance)? else {
        return Ok(None);
    };
    let mut sets = Sets::new(faces.len());
    for e in bp1::edges(b, None)? {
        let mut round = edge::faces(b, e, None)?
            .into_iter()
            .filter_map(|f| index.get(&f).copied());
        if let Some(first) = round.next() {
            round.for_each(|other| sets.join(first, other));
        }
    }
    let mut walls = Walls {
        faces,
        twins: twins.iter().copied().collect(),
        known: BTreeMap::new(),
        tolerance,
    };
    for cluster in clusters.iter().filter(|c| c.len() > 2) {
        k.check_cancelled(OP)?;
        let round: Vec<&Rim> = cluster.iter().filter_map(|&r| rims.get(r)).collect();
        for [x, y] in walls.links(k, b, &round)? {
            sets.join(x, y);
        }
    }
    let round_edges: Vec<Vec<usize>> = clusters
        .iter()
        .map(|c| {
            c.iter()
                .filter_map(|&r| rims.get(r))
                .map(|r| r.face)
                .collect()
        })
        .collect();
    join_the_rest(k, &mut sets, &round_edges, &twins)?;
    let whole = twins.iter().all(|&[x, y]| sets.root(x) != sets.root(y))
        && round_edges
            .iter()
            .all(|round| lacking(&sets, round).is_empty());
    Ok(whole.then_some(sets))
}

/// A face where it leaves an edge.
#[derive(Debug, Clone, Copy)]
struct Leaf {
    face: usize,
    /// The direction it leaves in, as an angle round the edge.
    angle: f64,
    /// Whether its normal points the way the angle grows.
    ahead: bool,
}

/// The walls of a body that lie on each other.
struct Walls<'a> {
    faces: &'a [FaceId],
    /// The pairs of faces that are one wall ([`twins`]).
    twins: BTreeSet<[usize; 2]>,
    /// Whether two other faces that leave an edge in one direction are of one surface, as asked.
    known: BTreeMap<[usize; 2], bool>,
    tolerance: f64,
}

impl Walls<'_> {
    /// The pairs of faces that bound one piece of material at the edges `round`, which lie on each
    /// other; none where a face's direction can't be told.
    fn links(&mut self, k: &Kernel, b: &mut Brep, round: &[&Rim]) -> Result<Vec<[usize; 2]>> {
        let Some(leaves) = self.leaves(k, b, round)? else {
            return Ok(Vec::new());
        };
        let Some(ways) = by_direction(leaves) else {
            return Ok(Vec::new());
        };
        for way in &ways {
            let [x, y] = way.as_slice() else { continue };
            let pair = [x.face.min(y.face), x.face.max(y.face)];
            if self.twins.contains(&pair) {
                continue;
            }
            // tangent there, or one surface
            let one = if let Some(&one) = self.known.get(&pair) {
                one
            } else {
                let of = |i: usize| self.faces.get(i).copied();
                let one = match (of(x.face), of(y.face)) {
                    (Some(fx), Some(fy)) => one_surface(k, b, fx, fy, self.tolerance)?,
                    _ => false,
                };
                self.known.insert(pair, one);
                one
            };
            if !one {
                return Ok(Vec::new());
            }
        }
        Ok(across_material(&ways, &self.twins))
    }

    /// How the face of each edge of `round` leaves it, at the middle of the first; `None` where
    /// one's direction can't be told.
    fn leaves(&self, k: &Kernel, b: &mut Brep, round: &[&Rim]) -> Result<Option<Vec<Leaf>>> {
        let Some(at) = round.first().map(|r| middle_of_edge(k, b, r.edge)) else {
            return Ok(None);
        };
        let Some(at) = at? else { return Ok(None) };
        let mut leaves = Vec::new();
        let mut frame = None;
        for rim in round {
            let Some(&face) = self.faces.get(rim.face) else {
                return Ok(None);
            };
            let upward = upward_faceuse(b, face)?;
            let mut own = None;
            for eu in edge::edgeuses(b, rim.edge, None, None)? {
                if edgeuse::faceuse(b, eu)? == upward {
                    own = Some(eu);
                }
            }
            let Some(way) = own.map(|eu| way_into(k, b, rim.edge, eu, at)) else {
                return Ok(None);
            };
            let Some(way) = way? else { return Ok(None) };
            let frame = *frame.get_or_insert(way);
            leaves.push(Leaf {
                face: rim.face,
                angle: frame.angle(way.into),
                ahead: frame.turns_with(&way),
            });
        }
        Ok(Some(leaves))
    }
}

/// How a face use leaves an edge.
#[derive(Debug, Clone, Copy)]
struct Way {
    /// Along the edge.
    axis: Vec3,
    /// Across it, into the face.
    into: Vec3,
    /// The face use's normal: its region is on that side.
    normal: Vec3,
}

impl Way {
    /// The angle of `v` round the edge from this way, from 0 up to a full turn.
    fn angle(&self, v: Vec3) -> f64 {
        let a = det::atan2(v.dot(self.axis.cross(self.into)), v.dot(self.into));
        if a < 0.0 {
            a + 2.0 * PI
        } else {
            a
        }
    }

    /// Whether `other`'s normal points the way the angle round this one's edge grows.
    fn turns_with(&self, other: &Self) -> bool {
        self.axis.cross(other.into).dot(other.normal) > 0.0
    }
}

/// The point in the middle of edge `e`.
fn middle_of_edge(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<Point3>> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let t = edge::interval(b, e)?.evaluate(0.5);
    curve.evaluate_point(k, t).map(Some)
}

/// How edge use `eu` of `e` leaves the edge nearest `at`; `None` where the kernel finds no
/// direction there. An evaluation that was stopped is an error.
fn way_into(k: &Kernel, b: &mut Brep, e: EdgeId, eu: EdgeuseId, at: Point3) -> Result<Option<Way>> {
    let Some(near) = query_edge::closest_point(k, b, e, at)? else {
        return Ok(None);
    };
    let read = evaluate_binormal(k, b, eu, near.parameter, true, &BinormalOptions::default());
    let way = match read {
        Ok(read) => read,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let Ok(axis) = way.tangent.unitize() else {
        return Ok(None);
    };
    let Ok(into) = way.binormal.project_to_plane(axis).unitize() else {
        return Ok(None);
    };
    Ok(Some(Way {
        axis,
        into,
        normal: way.face_normal,
    }))
}

/// `leaves` in the order of their angles, those of one direction together; `None` where two are
/// neither one direction nor clearly two, and where more than two are one.
fn by_direction(mut leaves: Vec<Leaf>) -> Option<Vec<Vec<Leaf>>> {
    for leaf in &mut leaves {
        // a hair short of a full turn is the first direction again
        if leaf.angle > 2.0 * PI - ONE_DIRECTION {
            leaf.angle -= 2.0 * PI;
        }
    }
    leaves.sort_by(|x, y| x.angle.total_cmp(&y.angle));
    let mut ways: Vec<Vec<Leaf>> = Vec::new();
    for leaf in leaves {
        let before = ways.last_mut().and_then(|w| Some((w.first()?.angle, w)));
        match before {
            Some((angle, way)) if leaf.angle - angle <= ONE_DIRECTION => way.push(leaf),
            Some((angle, _)) if leaf.angle - angle <= TWO_DIRECTIONS => return None,
            _ => ways.push(vec![leaf]),
        }
    }
    let angle = |way: Option<&Vec<Leaf>>| way?.first().map(|l| l.angle);
    let left = 2.0 * PI + angle(ways.first())? - angle(ways.last())?;
    let clear = left > TWO_DIRECTIONS && ways.iter().all(|w| w.len() <= 2);
    clear.then_some(ways)
}

/// The pairs of faces on the two sides of each piece of material round an edge, given the faces
/// that leave it in each direction (`ways`, in order round it). A direction two faces leave in is
/// a wall with material on both sides; at a direction of one face the material ends or begins.
/// Empty where no wall says where the material is, or where two walls contradict each other.
///
/// Of a pair of `twins` either may go to either side, but at all their edges alike: a face takes
/// the side its own normal points away from, as the wall of the solid it was taken from does. Of
/// two other faces on each other, as a long wall against two short ones, the edge doesn't say which
/// goes where.
fn across_material(ways: &[Vec<Leaf>], twins: &BTreeSet<[usize; 2]>) -> Vec<[usize; 2]> {
    let Some(wall) = ways.iter().position(|w| w.len() == 2) else {
        return Vec::new();
    };
    if ways.len() < 2 {
        return Vec::new();
    }
    let face = |way: &[Leaf], ahead: bool| match way {
        [one] => Some(one.face),
        [x, y] if twins.contains(&[x.face.min(y.face), x.face.max(y.face)]) => {
            let first = if x.face < y.face { x } else { y };
            let second = x.face.max(y.face);
            Some(if first.ahead != ahead {
                first.face
            } else {
                second
            })
        }
        _ => None,
    };
    let mut links = Vec::new();
    let mut material = true;
    let after = ways.iter().cycle().skip(wall + 1);
    for (way, next) in ways.iter().cycle().skip(wall).zip(after).take(ways.len()) {
        if material {
            if let (Some(x), Some(y)) = (face(way, true), face(next, false)) {
                links.push([x, y]);
            }
        }
        if next.len() == 1 {
            material = !material;
        } else if !material {
            return Vec::new();
        }
    }
    if material {
        links
    } else {
        Vec::new()
    }
}

/// A point of an edge of the sewn body `b` where two pieces of its material would take the same
/// space, among the edges of two faces that lie on each other within `tolerance`; `None` where
/// there is none. A shell through two solids that share a wall takes the one of them inside out:
/// its material there is the space round it, which the other solid is in.
///
/// # Errors
///
/// Those of the topology, curve and face queries.
pub fn filled_twice(k: &Kernel, b: &mut Brep, tolerance: f64) -> Result<Option<Point3>> {
    let mut rims = Vec::new();
    for e in bp1::edges(b, None)? {
        rims.extend(rim(k, b, e, 0)?);
    }
    for cluster in clusters(k, b, &rims, tolerance, true)? {
        if cluster.len() < 2 {
            continue;
        }
        k.check_cancelled(OP)?;
        let round: Vec<EdgeId> = cluster
            .iter()
            .filter_map(|&r| rims.get(r))
            .map(|r| r.edge)
            .collect();
        let Some(&first) = round.first() else {
            continue;
        };
        let Some(at) = middle_of_edge(k, b, first)? else {
            continue;
        };
        let pieces = pieces_of_material(k, b, &round, at, tolerance)?;
        for (i, x) in pieces.iter().enumerate() {
            if pieces.iter().skip(i + 1).any(|y| x.overlaps(y, tolerance)) {
                return Ok(Some(at));
            }
        }
    }
    Ok(None)
}

/// A piece of material round an edge, from an angle on, that many radians wide.
#[derive(Debug, Clone, Copy)]
struct Piece {
    from: f64,
    width: f64,
    /// How far the shorter of its two faces goes away from the edge.
    reach: f64,
}

impl Piece {
    /// Whether the two share more of the way round than a gap makes at the end of the shorter one
    /// ([`told_apart`]).
    fn overlaps(&self, other: &Self, tolerance: f64) -> bool {
        let least = told_apart(tolerance, self.reach.min(other.reach));
        let part = |x: &Self, y: &Self| {
            let mut to_y = y.from - x.from;
            if to_y < 0.0 {
                to_y += 2.0 * PI;
            }
            x.width - to_y > least
        };
        part(self, other) || part(other, self)
    }
}

/// How far apart two directions round an edge are two, for walls that go `reach` away from it: more
/// than a gap of `tolerance` makes there, at least [`ONE_DIRECTION`], which two walls that are one
/// can differ by, and at most [`TWO_DIRECTIONS`].
fn told_apart(tolerance: f64, reach: f64) -> f64 {
    let gap = tolerance / reach;
    if gap <= ONE_DIRECTION {
        ONE_DIRECTION
    } else if gap < TWO_DIRECTIONS {
        gap
    } else {
        TWO_DIRECTIONS
    }
}

/// The pieces of material round the edges `round`, which lie on each other, at `at`. A piece whose
/// two faces leave in directions that can't be told apart ([`told_apart`]) is left out: it may be
/// nothing or the whole turn.
fn pieces_of_material(
    k: &Kernel,
    b: &mut Brep,
    round: &[EdgeId],
    at: Point3,
    tolerance: f64,
) -> Result<Vec<Piece>> {
    let mut pieces = Vec::new();
    let mut frame: Option<Way> = None;
    for &e in round {
        let mut seen = BTreeSet::new();
        for eu in edge::edgeuses(b, e, None, None)? {
            let region = match edgeuse::faceuse(b, eu)? {
                Some(fu) => edgeuse::faceuse_region(b, fu)?,
                None => None,
            };
            let solid = match region {
                Some(r) => b.region(r)?.is_void() == SM_FALSE,
                None => false,
            };
            let Some(across) = edgeuse::radial(b, eu)?.filter(|_| solid) else {
                continue;
            };
            // each piece has an edge use on either side
            seen.insert(eu);
            if seen.contains(&across) {
                continue;
            }
            let (Some(x), Some(y)) = (way_into(k, b, e, eu, at)?, way_into(k, b, e, across, at)?)
            else {
                continue;
            };
            let frame = *frame.get_or_insert(x);
            let ahead = x.turns_with(&x);
            let mut width = x.angle(y.into);
            if !ahead {
                width = 2.0 * PI - width;
            }
            let reach = reach_from(b, e, at, frame.axis)?;
            let least = told_apart(tolerance, reach);
            if width < least || width > 2.0 * PI - least {
                continue;
            }
            let from = if frame.turns_with(&x) { x } else { y };
            pieces.push(Piece {
                from: frame.angle(from.into),
                width,
                reach,
            });
        }
    }
    Ok(pieces)
}

/// How far the shorter of the faces at edge `e` goes away from it: the farthest vertex of each from
/// the line through `at` along `axis`. 0 for a face with no vertex off that line.
fn reach_from(b: &Brep, e: EdgeId, at: Point3, axis: Vec3) -> Result<f64> {
    let mut shorter = f64::INFINITY;
    for f in edge::faces(b, e, None)? {
        let mut far = 0.0_f64;
        for side in face_edges(b, f)? {
            for v in [edge::start_vertex(b, side)?, edge::end_vertex(b, side)?]
                .into_iter()
                .flatten()
            {
                far = far.max((vertex::point(b, v)? - at).project_to_plane(axis).length());
            }
        }
        shorter = shorter.min(far);
    }
    Ok(shorter)
}

/// Whether two of the shells in `sets` touch at their free edges: an edge of each lies on the
/// other's, or an end of one's on the other's.
fn touch(
    k: &Kernel,
    b: &Brep,
    rims: &[Rim],
    clusters: &[Vec<usize>],
    sets: &Sets,
    tolerance: f64,
) -> Result<bool> {
    let shell = |r: usize| rims.get(r).map(|r| sets.root(r.face));
    if clusters.iter().any(|c| {
        c.iter()
            .any(|&r| shell(r) != c.first().and_then(|&r| shell(r)))
    }) {
        return Ok(true);
    }
    let mut all = Extent3d::new();
    let mut boxes = Vec::new();
    for rim in rims {
        let mut near = edge_box(k, b, rim.edge)?;
        near.expand_absolute(tolerance);
        all = all.union(&near);
        boxes.push(near);
    }
    let mut tree: Tree<usize> = Tree::new_spatial(&all);
    for (at, near) in boxes.iter().enumerate() {
        tree.add_to_spatial_tree(near, Some(at), NodeGeomType::default())?;
    }
    for rim in rims {
        for end in rim.ends {
            let near = Extent3d::from_points(end, end);
            for other in tree.objects_in_box(&near)?.into_iter().flatten() {
                let Some(other) = rims.get(other) else {
                    continue;
                };
                if sets.root(other.face) != sets.root(rim.face)
                    && query_edge::closest_point(k, b, other.edge, end)?
                        .is_some_and(|c| c.distance <= tolerance)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether the boxes `x` and `y` are further than `tolerance` apart.
#[must_use]
pub fn boxes_apart(x: &Extent3d, y: &Extent3d, tolerance: f64) -> bool {
    x.are_disjoint(y, tolerance)
}

/// Whether box `inner` lies in box `outer`, `tolerance` over: a shell can lie in another only
/// where its box does.
#[must_use]
pub fn box_within(inner: &Extent3d, outer: &Extent3d, tolerance: f64) -> bool {
    outer.contains_point(inner.min(), tolerance) && outer.contains_point(inner.max(), tolerance)
}

/// The free edges of `b` with a curve.
fn free_rims(k: &Kernel, b: &Brep, index: &BTreeMap<FaceId, usize>) -> Result<Vec<Rim>> {
    let mut rims = Vec::new();
    for e in bp1::edges(b, None)? {
        if !edge_is_lamina(b, e)? {
            continue;
        }
        let faces = edge::faces(b, e, None)?;
        if let Some(&face) = faces.first().and_then(|f| index.get(f)) {
            rims.extend(rim(k, b, e, face)?);
        }
    }
    Ok(rims)
}

/// Edge `e`, of face `face`; `None` without a curve or an end.
fn rim(k: &Kernel, b: &Brep, e: EdgeId, face: usize) -> Result<Option<Rim>> {
    let (Some(start), Some(end), Some(curve)) = (
        edge::start_vertex(b, e)?,
        edge::end_vertex(b, e)?,
        edge::curve(b, e)?,
    ) else {
        return Ok(None);
    };
    let ends = [vertex::point(b, start)?, vertex::point(b, end)?];
    let closed = start == end;
    let (centre, radius) = if closed {
        let span = edge::interval(b, e)?;
        let mut quarters = Vec::new();
        for t in [0.0, 0.25, 0.5, 0.75] {
            quarters.push(curve.evaluate_point(k, span.evaluate(t))?);
        }
        let centre = middle(&quarters);
        let radius = quarters.iter().map(|p| centre.distance(*p)).sum::<f64>() / 4.0;
        (centre, radius)
    } else {
        (middle(&ends), 0.0)
    };
    Ok(Some(Rim {
        edge: e,
        face,
        closed,
        ends,
        centre,
        radius,
    }))
}

/// The mean of `points`.
fn middle(points: &[Point3]) -> Point3 {
    let (mut x, mut y, mut z, mut n) = (0.0, 0.0, 0.0, 0.0);
    for p in points {
        x += p.x;
        y += p.y;
        z += p.z;
        n += 1.0;
    }
    Point3::new(x / n, y / n, z / n)
}

/// The rims that lie on each other within `tolerance`, as lists of indices into `rims`, each rim
/// in one list. `along`: compared along their curves too, not by their ends and centres alone.
/// Sorted along one line, so only rims whose centres are near on it are compared.
fn clusters(
    k: &Kernel,
    b: &Brep,
    rims: &[Rim],
    tolerance: f64,
    along: bool,
) -> Result<Vec<Vec<usize>>> {
    let place = |r: &Rim| (r.centre.x + r.centre.y + r.centre.z) / 3.0_f64.sqrt();
    let mut order: Vec<(f64, usize)> = rims
        .iter()
        .enumerate()
        .map(|(i, r)| (place(r), i))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut sets = Sets::new(rims.len());
    let mut since_poll = 0_usize;
    for (at, &(from, i)) in order.iter().enumerate() {
        for &(to, j) in order.iter().skip(at + 1) {
            if to - from > tolerance {
                break;
            }
            since_poll += 1;
            if since_poll >= POLL_PAIRS {
                since_poll = 0;
                k.check_cancelled(OP)?;
            }
            let (Some(x), Some(y)) = (rims.get(i), rims.get(j)) else {
                continue;
            };
            if same_ends(x, y, tolerance) && (!along || same_course(k, b, x, y, tolerance)?) {
                sets.join(i, j);
            }
        }
    }
    let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..rims.len() {
        lists.entry(sets.root(i)).or_default().push(i);
    }
    Ok(lists.into_values().collect())
}

/// Whether two rims have the same centre and, both closed, the same size, else the same ends.
fn same_ends(x: &Rim, y: &Rim, tolerance: f64) -> bool {
    let near = |p: Point3, q: Point3| p.distance(q) <= tolerance;
    let ([a, b], [c, d]) = (x.ends, y.ends);
    near(x.centre, y.centre)
        && x.closed == y.closed
        && (x.radius - y.radius).abs() <= tolerance
        && (x.closed || (near(a, c) && near(b, d)) || (near(a, d) && near(b, c)))
}

/// Whether two rims with [`same_ends`] are proved within `tolerance` of each other over their whole
/// length. A pair without a proof is not: points along the one that lie on the other say nothing of
/// what is between them.
fn same_course(k: &Kernel, b: &Brep, x: &Rim, y: &Rim, tolerance: f64) -> Result<bool> {
    let (of_x, of_y) = (b.edge(x.edge)?, b.edge(y.edge)?);
    let (Some(cx), Some(cy)) = (of_x.curve.as_ref(), of_y.curve.as_ref()) else {
        return Ok(false);
    };
    let (ix, iy) = (&of_x.interval, &of_y.interval);
    // written so that a NaN bound refuses
    let within = |bound: Option<f64>| bound.is_some_and(|d| d <= tolerance);
    if within(coincidence_bound(cx, ix, cy, iy)) || within(rational_bound(cx, ix, cy, iy)) {
        return Ok(true);
    }
    if !within(ellipse_bound(cx, cy)) {
        return Ok(false);
    }
    // Two arcs of one circle that end at the same points are the same arc or the two that make it
    // whole, and the middle of each tells which.
    Ok(x.closed
        || (middle_lies_on(k, b, x, y, tolerance)? && middle_lies_on(k, b, y, x, tolerance)?))
}

/// Whether the middle of edge `x` lies on `y`.
fn middle_lies_on(k: &Kernel, b: &Brep, x: &Rim, y: &Rim, tolerance: f64) -> Result<bool> {
    let Some(curve) = edge::curve(b, x.edge)? else {
        return Ok(false);
    };
    let p = curve.evaluate_point(k, edge::interval(b, x.edge)?.evaluate(0.5))?;
    let on = query_edge::closest_point(k, b, y.edge, p)?;
    Ok(on.is_some_and(|c| c.distance <= tolerance))
}

/// A bound of the distance at each parameter between two rational B-splines over one interval, as
/// two solids of a file have the wall they share; `None` for any other pair, which
/// [`coincidence_bound`] answers where it can.
fn rational_bound(a: &Curve, ia: &Extent1d, b: &Curve, ib: &Extent1d) -> Option<f64> {
    let (CurveKind::BSpline(a), CurveKind::BSpline(b)) = (a.kind(), b.kind()) else {
        return None;
    };
    if ia.min().to_bits() != ib.min().to_bits() || ia.max().to_bits() != ib.max().to_bits() {
        return None;
    }
    let spans = certified_rational_distance_by_span(a.nurb_ref().ok()?, b.nurb_ref().ok()?).ok()?;
    spans
        .iter()
        .map(|s| s.bound)
        .reduce(|worst, d| if d <= worst { worst } else { d })
}

/// A bound of how far the whole of each of two ellipses is from the other; `None` for other curves.
///
/// With one angle for both, `c + u cos t + v sin t` of the two are at most
/// `|c - c'| + |u - u'| + |v - v'|` apart, whichever way `u'` and `v'` point along their axes. Two
/// circles may start anywhere: a direction in the plane of the one is off the plane of the other by
/// at most the distance `n` of their normals, so a direction of that plane is within `2 n` of it, and
/// the circles are within `|c - c'| + |r - r'| + 2 r n`.
fn ellipse_bound(a: &Curve, b: &Curve) -> Option<f64> {
    let (CurveKind::Ellipse(a), CurveKind::Ellipse(b)) = (a.kind(), b.kind()) else {
        return None;
    };
    let (p, q) = (a.position(), b.position());
    let size = |v: Vec3| norm_up(v.x, v.y, v.z);
    // the same line, either way along it
    let apart = |v: Vec3, w: Vec3| Some(size(v - w)?.min(size(v + w)?));
    let centres = size(p.origin() - q.origin())?;
    let axes = apart(p.x_axis() * a.radius_x, q.x_axis() * b.radius_x)?
        + apart(p.y_axis() * a.radius_y, q.y_axis() * b.radius_y)?;
    let round = |e: &crate::curve::ellipse::Ellipse| e.radius_x.to_bits() == e.radius_y.to_bits();
    let bound = if round(a) && round(b) {
        let tilt = 2.0 * a.radius_x.abs() * apart(p.z_axis(), q.z_axis())?;
        axes.min((a.radius_x - b.radius_x).abs() + tilt)
    } else {
        axes
    };
    let bound = centres + bound;
    bound.is_finite().then_some(bound)
}

/// The pairs of faces that lie on each other: the same edges all round, none of them sewn yet,
/// and the inside of the one on the other (a disc and a dome on one circle, or the two halves of
/// a ball, have the same edges only). `None` where three or more faces lie on each other, and
/// where two seem to but are not proved one surface ([`one_surface`]): which of a pair goes to
/// which solid is free only while the two are the same wall.
fn twins(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    rims: &[Rim],
    clusters: &[Vec<usize>],
    tolerance: f64,
) -> Result<Option<Vec<[usize; 2]>>> {
    let mut round: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (c, list) in clusters.iter().enumerate() {
        for rim in list.iter().filter_map(|&r| rims.get(r)) {
            round.entry(rim.face).or_default().push(c);
        }
    }
    let mut alike: BTreeMap<Vec<usize>, Vec<usize>> = BTreeMap::new();
    for (face, edges) in round {
        alike.entry(edges).or_default().push(face);
    }
    let mut pairs = Vec::new();
    let mut paired = BTreeSet::new();
    for (edges, list) in alike.into_iter().filter(|(_, list)| list.len() > 1) {
        for (at, &x) in list.iter().enumerate() {
            for &y in list.iter().skip(at + 1) {
                let (Some(&fx), Some(&fy)) = (faces.get(x), faces.get(y)) else {
                    continue;
                };
                if !(all_free(b, fx, edges.len())?
                    && all_free(b, fy, edges.len())?
                    && lies_on(k, b, fx, fy, tolerance)?)
                {
                    continue;
                }
                if !one_surface(k, b, fx, fy, tolerance)? {
                    return Ok(None);
                }
                if !paired.insert(x) || !paired.insert(y) {
                    return Ok(None);
                }
                pairs.push([x, y]);
            }
        }
    }
    Ok(Some(pairs))
}

/// Whether face `f` has `free` free edges and no other but its own seams.
fn all_free(b: &Brep, f: FaceId, free: usize) -> Result<bool> {
    let mut found = 0_usize;
    for e in face_edges(b, f)? {
        if edge_is_lamina(b, e)? {
            found += 1;
        } else if edge::faces(b, e, None)?.iter().any(|&other| other != f) {
            return Ok(false);
        }
    }
    Ok(found == free)
}

/// Whether points inside face `x` lie inside face `y` within `tolerance`: the first, the middle
/// and the last of the points the kernel takes inside a face.
fn lies_on(k: &Kernel, b: &mut Brep, x: FaceId, y: FaceId, tolerance: f64) -> Result<bool> {
    let inside = interior_line_samples(k, b, x, 0.45)?;
    let picked = [inside.first(), inside.get(inside.len() >> 1), inside.last()];
    if inside.is_empty() {
        return Ok(false);
    }
    for &p in picked.into_iter().flatten() {
        if !point_inside_face(k, b, y, p, tolerance)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the surfaces of faces `x` and `y` are proved to lie within `tolerance` of each other,
/// by their definitions or, of free-form ones, by a bound on their control nets that holds between
/// any sample points: a bulge that is flat at a few points is not taken for a flat wall.
fn one_surface(k: &Kernel, b: &Brep, x: FaceId, y: FaceId, tolerance: f64) -> Result<bool> {
    let (Some(sx), Some(sy)) = (b.face(x)?.surface.as_ref(), b.face(y)?.surface.as_ref()) else {
        return Ok(false);
    };
    let (_, region) = surface_comparison_extent(k, b, x, b, y)?;
    if analytic_surfaces_coincide(sx, sy, tolerance, &region)? {
        return Ok(true);
    }
    // a net stands for its surface within the bound the surface keeps, where that is proved
    let left = tolerance - sx.certified_bound() - sy.certified_bound();
    if !(kept_bound_proved(sx) && kept_bound_proved(sy) && left > 0.0) {
        return Ok(false);
    }
    let (Some(nx), Some(ny)) = (as_b_spline(k, sx)?, as_b_spline(k, sy)?) else {
        return Ok(false);
    };
    let (Some(nx), Some(ny)) = (nx.gw_nurb(), ny.gw_nurb()) else {
        return Ok(false);
    };
    Ok(certify_nurbs_within_tolerance(nx, ny, left, false).is_some())
}

/// The sets with an odd number of faces in `round`, the faces round one place where free edges
/// lie on each other: a closed shell has an even number of faces at every edge, so these still
/// lack one there.
fn lacking(sets: &Sets, round: &[usize]) -> BTreeSet<usize> {
    let mut odd = BTreeSet::new();
    for &face in round {
        let root = sets.root(face);
        if !odd.remove(&root) {
            odd.insert(root);
        }
    }
    odd
}

/// Joins what the material round the edges left open, given the faces round each place where free
/// edges lie on each other: where two sets lack a face at one place, they are one shell; where
/// more do, as where walls of different sizes lie on each other, [`join_what_is_lacking`], and
/// where that finds nothing, [`share_a_pair`] of `twins`.
fn join_the_rest(
    k: &Kernel,
    sets: &mut Sets,
    round_edges: &[Vec<usize>],
    twins: &[[usize; 2]],
) -> Result<()> {
    loop {
        let mut moved = true;
        while moved {
            k.check_cancelled(OP)?; // one pass over the edges
            moved = false;
            for round in round_edges {
                let lack: Vec<usize> = lacking(sets, round).into_iter().collect();
                if let [x, y] = lack.as_slice() {
                    sets.join(*x, *y);
                    moved = true;
                }
            }
        }
        if !join_what_is_lacking(sets, round_edges) && !share_a_pair(sets, twins, round_edges) {
            return Ok(());
        }
    }
}

/// Joins a set that lacks a face somewhere to the one other set that lacks one at each of the same
/// places, and says whether it found one. So a wall that lies against several smaller ones, or one
/// of those, goes to its own solid: the wall it lies against has an edge of its own somewhere, or
/// none at one of these.
fn join_what_is_lacking(sets: &mut Sets, round_edges: &[Vec<usize>]) -> bool {
    let mut open: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for round in round_edges {
        let here = lacking(sets, round);
        for solid in &here {
            open.entry(*solid)
                .or_insert_with(|| here.iter().filter(|o| *o != solid).copied().collect())
                .retain(|o| here.contains(o));
        }
    }
    let found = open.iter().find_map(|(&solid, others)| {
        let mut others = others.iter();
        others
            .next()
            .filter(|_| others.next().is_none())
            .map(|&other| (solid, other))
    });
    if let Some((solid, other)) = found {
        sets.join(solid, other);
    }
    found.is_some()
}

/// Gives one face of a pair of `twins` to one of the two sets that lack a face where the two lie, and
/// says whether it found such a pair. The other face is then the other set's.
///
/// So it is round a box on the floor of a cavity: the floor and the box's underside are one wall, but
/// the walls beside them are of different heights, and nothing at the edge says which goes where.
/// Which face of a pair a set gets changes nothing while neither is joined to another face yet: the
/// two are the same wall. Of a pair with one face joined already, the faces decide alone.
fn share_a_pair(sets: &mut Sets, twins: &[[usize; 2]], round_edges: &[Vec<usize>]) -> bool {
    let mut size: BTreeMap<usize, usize> = BTreeMap::new();
    for face in 0..sets.0.len() {
        *size.entry(sets.root(face)).or_default() += 1;
    }
    let alone = |sets: &Sets, face: usize| size.get(&sets.root(face)) == Some(&1);
    let mut free: BTreeMap<usize, usize> = BTreeMap::new();
    for &[x, y] in twins {
        if alone(sets, x) && alone(sets, y) {
            free.insert(x, y);
        }
    }
    for round in round_edges {
        let lack = lacking(sets, round);
        for x in lack.iter().filter(|_| lack.len() == 4) {
            let Some(y) = free.get(x).filter(|y| lack.contains(y)) else {
                continue;
            };
            if let Some(&other) = lack.iter().find(|o| *o != x && *o != y) {
                sets.join(*x, other);
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::{Ellipse, EllipseOptions};
    use crate::kernel::CancelToken;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::CPoint;

    /// The faces that leave an edge, each with its angle in degrees and whether its normal points
    /// the way the angle grows, and the links the material round it makes, sorted.
    fn links(leaves: &[(usize, f64, bool)], twins: &[[usize; 2]]) -> Vec<[usize; 2]> {
        let leaves = leaves.iter().map(|&(face, angle, ahead)| Leaf {
            face,
            angle: angle.to_radians(),
            ahead,
        });
        let twins = twins.iter().copied().collect();
        let mut links = by_direction(leaves.collect())
            .map(|ways| across_material(&ways, &twins))
            .unwrap_or_default();
        for l in &mut links {
            l.sort_unstable();
        }
        links.sort_unstable();
        links
    }

    /// Two boxes on each other, at an edge of the wall between them (2 and 3): the side of the one
    /// (0) and of the other (1) go with the copy whose normal points away from them, whichever of
    /// the copies that is, and never both with one.
    #[test]
    fn each_side_of_a_shared_wall_takes_its_own_copy() {
        let at = |two: bool, three: bool| {
            let leaves = [
                (2, 0.0, two),
                (3, 0.0, three),
                (0, 90.0, true),
                (1, 270.0, true),
            ];
            links(&leaves, &[[2, 3]])
        };
        assert_eq!(at(true, false), [[0, 3], [1, 2]]);
        assert_eq!(at(false, true), [[0, 2], [1, 3]]);
        // normals the same way: still one copy to each side
        assert_eq!(at(true, true), [[0, 3], [1, 2]]);
        assert_eq!(at(false, false), [[0, 2], [1, 3]]);
    }

    /// Four boxes round one edge: every direction is a shared wall, and each quarter is bounded by
    /// one copy of each of its two walls. Three of them leave a quarter empty, which two single
    /// faces bound and nothing joins.
    #[test]
    fn boxes_round_one_edge_are_each_bounded_by_two_walls() {
        let quarter = |a: usize, angle: f64| [(a, angle, true), (a + 1, angle, false)];
        let mut four: Vec<_> = quarter(0, 0.0).into();
        four.extend(quarter(2, 90.0));
        four.extend(quarter(4, 180.0));
        four.extend(quarter(6, 270.0));
        let twins = [[0, 1], [2, 3], [4, 5], [6, 7]];
        assert_eq!(links(&four, &twins), [[0, 7], [1, 2], [3, 4], [5, 6]]);
        let three = [
            (0, 0.0, true),
            (2, 90.0, true),
            (3, 90.0, false),
            (4, 180.0, true),
            (5, 180.0, false),
            (7, 270.0, false),
        ];
        assert_eq!(links(&three, &twins), [[0, 2], [3, 4], [5, 7]]);
    }

    /// Nothing is said where no wall shows the material (two solids that meet along an edge),
    /// where the walls contradict each other, where two faces are nearly tangent, and which of two
    /// walls of different sizes goes where.
    #[test]
    fn an_edge_that_does_not_say_joins_nothing() {
        let single = |f: usize, a: f64| (f, a, true);
        let meet = [
            single(0, 0.0),
            single(1, 90.0),
            single(2, 180.0),
            single(3, 270.0),
        ];
        assert!(links(&meet, &[]).is_empty());
        let odd = [
            single(0, 0.0),
            single(1, 0.0),
            single(2, 90.0),
            single(3, 180.0),
            single(4, 180.0),
            single(5, 270.0),
        ];
        assert!(links(&odd, &[[0, 1], [3, 4]]).is_empty());
        let grazing = [
            single(0, 0.0),
            single(1, 0.0),
            single(2, 90.0),
            single(3, 90.3),
        ];
        assert!(links(&grazing, &[[0, 1]]).is_empty());
        let sizes = [
            single(0, 0.0),
            single(1, 359.99),
            single(2, 90.0),
            single(3, 270.0),
        ];
        assert!(links(&sizes, &[]).is_empty());
        assert_eq!(links(&sizes, &[[0, 1]]), [[0, 3], [1, 2]]);
    }

    /// Two pieces of material overlap wherever they start, and those that only meet do not.
    #[test]
    fn pieces_of_material_overlap_across_the_start_of_the_turn() {
        let piece = |from: f64, width: f64| Piece {
            from: from.to_radians(),
            width: width.to_radians(),
            reach: 10.0,
        };
        assert!(!piece(0.0, 90.0).overlaps(&piece(90.0, 270.0), 1e-4));
        assert!(piece(0.0, 90.0).overlaps(&piece(80.0, 100.0), 1e-4));
        assert!(piece(300.0, 90.0).overlaps(&piece(10.0, 20.0), 1e-4));
        assert!(piece(10.0, 20.0).overlaps(&piece(300.0, 90.0), 1e-4));
        assert!(!piece(300.0, 60.0).overlaps(&piece(0.0, 90.0), 1e-4));
        // 0.3 degrees are 0.05 mm at the end of 10 mm: more than one tolerance, less than another
        assert!(piece(0.0, 90.0).overlaps(&piece(89.7, 90.0), 1e-4));
        assert!(!piece(0.0, 90.0).overlaps(&piece(89.7, 90.0), 0.1));
    }

    /// The parts `join_the_rest` gives `n` faces with the pairs `linked` joined before and the
    /// pairs `twins` on each other, by the faces of each.
    fn parts(
        n: usize,
        round: &[&[usize]],
        linked: &[[usize; 2]],
        twins: &[[usize; 2]],
    ) -> Vec<Vec<usize>> {
        let mut sets = Sets::new(n);
        for &[x, y] in linked {
            sets.join(x, y);
        }
        let round: Vec<Vec<usize>> = round.iter().map(|r| r.to_vec()).collect();
        join_the_rest(&Kernel::default(), &mut sets, &round, twins).unwrap();
        let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..n {
            lists.entry(sets.root(i)).or_default().push(i);
        }
        lists.into_values().collect()
    }

    /// A box (0 to 4, its side 5) beside two stacked ones: the lower (6 to 9, its top 10, its side
    /// 11) and the upper (12 to 15, its bottom 16, its side 17). The side 5 lies against both 11
    /// and 17, and only the walls between the two boxes are a pair. Each side goes to its own box.
    #[test]
    fn a_wall_against_two_smaller_ones_goes_to_its_own_solid() {
        let round: [&[usize]; 28] = [
            &[0, 1],
            &[1, 2],
            &[0, 3],
            &[1, 3],
            &[2, 3],
            &[0, 4],
            &[1, 4],
            &[2, 4],
            &[0, 5, 6, 11],
            &[2, 5, 8, 11],
            &[3, 5, 9, 11],
            &[0, 5, 12, 17],
            &[2, 5, 14, 17],
            &[4, 5, 15, 17],
            &[6, 7],
            &[7, 8],
            &[6, 9],
            &[7, 9],
            &[8, 9],
            &[12, 13],
            &[13, 14],
            &[12, 15],
            &[13, 15],
            &[14, 15],
            &[11, 10, 16, 17],
            &[6, 10, 16, 12],
            &[7, 10, 16, 13],
            &[8, 10, 16, 14],
        ];
        let parts = parts(18, &round, &[[7, 10], [13, 16]], &[]);
        let boxes = [
            (0..6).collect(),
            (6..12).collect(),
            (12..18).collect::<Vec<usize>>(),
        ];
        assert_eq!(parts, boxes);
    }

    /// Four faces round one circle, as a disc and a dome on two open ends: any two fit each other,
    /// so nothing is guessed.
    #[test]
    fn faces_that_fit_more_than_one_other_are_not_guessed() {
        let parts = parts(4, &[&[0, 1, 2, 3]], &[], &[]);
        assert_eq!(parts.len(), 4, "{parts:?}");
    }

    /// A box on the floor of a cavity and lower than it: the cavity's walls 0 to 3, its floor 4 and
    /// its ceiling 5, the box's sides 6 to 9, its underside 10 and its top 11. The floor and the
    /// underside are one wall. Each of the two solids gets one of them, and the same one at every
    /// edge (#40899). Fails without the choice: the floor and the underside stay alone.
    #[test]
    fn a_box_on_the_floor_of_a_cavity_shares_the_pair_with_it() {
        let mut round: Vec<Vec<usize>> = Vec::new();
        for i in 0..4 {
            let next = (i + 1) % 4;
            round.extend([
                vec![i, 4, 6 + i, 10],
                vec![i, next],
                vec![i, 5],
                vec![6 + i, 6 + next],
                vec![6 + i, 11],
            ]);
        }
        let round: Vec<&[usize]> = round.iter().map(Vec::as_slice).collect();
        assert_eq!(parts(12, &round, &[], &[]).len(), 4);
        let shared = parts(12, &round, &[], &[[4, 10]]);
        let sizes: Vec<usize> = shared.iter().map(Vec::len).collect();
        assert_eq!(sizes, [6, 6], "{shared:?}");
        for part in &shared {
            assert_ne!(part.contains(&4), part.contains(&10), "{shared:?}");
        }
    }

    /// A curve that swings 0.3 mm off a line and crosses it at the quarters, the middle and the ends
    /// has no bound that calls it the line's course, though every one of those points lies on it
    /// (#42975 review); the same spline twice has.
    #[test]
    fn a_course_is_proved_between_the_points_too() {
        let k = Kernel::default();
        let spline = |lift: f64| {
            let points = [0.0, -1.875, 4.0625, -4.0625, 1.875, 0.0]
                .iter()
                .zip(0_u8..);
            let points = points
                .map(|(y, i)| CPoint::from_point(Vec3::new(f64::from(i) / 5.0, y * lift, 0.0)))
                .collect();
            let mut knots = vec![0.0; 6];
            knots.extend([1.0; 6]);
            let nurb = NurbCurve::new(points, 5, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        let span = Extent1d::from_raw(0.0, 1.0);
        let (straight, swung) = (spline(0.0), spline(1.0));
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let gap = |c: &Curve| c.evaluate_point(&k, t).unwrap();
            assert!(gap(&straight).distance(gap(&swung)) < 1e-12, "apart at {t}");
        }
        let bound = |a: &Curve, b: &Curve| coincidence_bound(a, &span, b, &span);
        assert!(bound(&straight, &swung).is_none_or(|d| d > 0.3));
        assert!(bound(&swung, &spline(1.0)).is_some_and(|d| d <= 1e-9));
    }

    /// The bound of two whole circles: nought but for rounding wherever each starts and whichever way
    /// it runs, and never less than how far a moved, a wider and a tilted one are apart.
    #[test]
    fn whole_circles_are_bounded_wherever_they_start() {
        let k = Kernel::default();
        let circle = |centre: Point3, x: Vec3, y: Vec3, radius: f64| {
            let whole = Extent1d::from_raw(0.0, 360.0);
            let options = EllipseOptions::default();
            Curve::from(Ellipse::new_circle(&k, centre, x, y, whole, radius, &options).unwrap())
        };
        let base = circle(Point3::ZERO, Vec3::X, Vec3::Y, 2.0);
        let bound = |other: &Curve| ellipse_bound(&base, other).unwrap();
        let turned = Vec3::new(0.6, 0.8, 0.0);
        let across = Vec3::new(0.8, -0.6, 0.0);
        assert!(bound(&circle(Point3::ZERO, turned, across, 2.0)) < 1e-12);
        let up = Point3::new(0.0, 0.0, 0.1);
        assert!(bound(&circle(up, Vec3::X, Vec3::Y, 2.0)) >= 0.1);
        assert!(bound(&circle(Point3::ZERO, turned, across, 2.1)) >= 0.099);
        // tilted by 0.06 about X: its top is 0.12 off the plane
        let tilted = Vec3::new(0.0, 0.9982, 0.06);
        assert!(bound(&circle(Point3::ZERO, Vec3::X, tilted, 2.0)) >= 0.119);
    }

    /// Edges far apart whose centres are all at one place along the line they are sorted on, as
    /// of parts laid out across it: every pair is compared, none by its curve, and a cancelled
    /// call still ends within [`POLL_PAIRS`] pairs.
    #[test]
    fn comparing_edges_at_one_place_along_the_line_can_be_cancelled() {
        let rims: Vec<Rim> = (0..200)
            .map(|i| {
                let centre = Point3::new(f64::from(i), -f64::from(i), 0.0);
                Rim {
                    edge: EdgeId::from_index(0),
                    face: 0,
                    closed: false,
                    ends: [centre, centre],
                    centre,
                    radius: 0.0,
                }
            })
            .collect();
        let token = CancelToken::after_polls(3);
        let k = Kernel {
            cancel: Some(token.clone()),
            ..Kernel::default()
        };
        let ended = clusters(&k, &Brep::default(), &rims, 1e-5, false);
        assert!(ended.is_err_and(|e| e.is_cancelled()));
        assert_eq!(token.polls(), Some(3));
    }
}
