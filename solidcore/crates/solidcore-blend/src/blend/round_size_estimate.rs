//! Not upstream: about where the largest constant round of some edges lies, worked out from the
//! faces beside them alone ([`round_size_estimate`]), for a search to start at
//! ([`crate::blend::fit_search::largest_that_fits_near`]) in place of halving the size asked, a
//! whole blend a step.
//!
//! The ball that touches both faces is grown from the edge outwards at stations along it, and
//! stops at the first radius at which
//! - a face bends as tightly as the ball where it touches it: the line its centre runs on has a
//!   cusp there, and the round folds; or
//! - a contact leaves its face, over an edge the round does not roll smoothly on from; or
//! - a contact comes nearer another of the edges asked than its own: the two rounds meet; or
//! - at no station is a contact on its face any more: a face that narrows to nothing at both ends
//!   of the edge, where other edges asked meet it, is used up ([`RoundLimit::used_up`]). Each of the
//!   others is the least along the edge, this one the most.
//!
//! The limit of several edges is the least of theirs ([`RoundLimit::edge`]).
//!
//! [`held_chamfer_estimate`] grows a chamfer that holds its setback at every station the same way,
//! its ball the one whose tangents from its contacts to where the faces' tangent planes meet are
//! the setback long. It folds where one contact runs back while the other runs on
//! (`touch_circle::rails_fold`, on the traced rails).
//!
//! A station is the plane square to the edge that holds the ball's *contact* on one face, taken
//! in turn for both, not the ball's centre (as the solvers' sections have it). Where a face bends
//! as tightly as the ball the centre's line turns back on itself, so a plane cuts it in several
//! places: a section through the centre beside the tightest point of an ellipse finds a ball
//! further along, and says a larger radius fits than does. The contact's line has no such cusp on
//! the face that is the tight one, so its limit varies smoothly along the edge.
//!
//! Where an edge closed on itself, with no other asked beside its faces, folds its round at one
//! place, [`RoundLimit::folds`] says more: no round of the size asked is built there, nor any from
//! [`Fold::past`] on, and none need be tried.
//!
//! Else it is a place to start, never a promise: it does not see what a corner takes of the faces
//! ([`RoundLimit::corners`]), the faces past a smooth edge, the faces at an open edge's ends, a round held
//! by the far edge its contact left (a size above the one it gives may build so), or any other
//! part of the body the round would run into. Its work is a fixed count of evaluations; it reads
//! no clock and refuses nothing.

use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::error::{EntityRef, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, EFF_ZERO, PI};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::query::api_queries::{edge_bounding_box, edge_closest_point};
use crate::query::face::p2::{point_classify, PointClassifyOptions};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p4::edges as face_edges;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::round_size_estimate";

/// The steps between the stations along an edge.
const STATIONS: u32 = 32;

/// How often the step to a station beside the least is halved, to find the least between them:
/// the limit is flat there, so a thousandth of the stations' spacing is far below a size's
/// third digit.
const NARROWINGS: u32 = 10;

/// How far past the size asked the ball is grown: the least may lie between two stations that hold
/// a little more than the size asked.
const PAST: f64 = 1.05;

/// The steps the ball is first grown in.
const GROWTHS: f64 = 8.0;

/// The step, relative to the radius reached, at which a ball's growth is settled.
const SETTLED: f64 = 1e-7;

/// How far under the size the ball had at the place before it is first tried smaller, in parts of
/// it, and by how much each step down grows ([`Roll::limit`]).
const DOWN: [f64; 2] = [100.0 * SETTLED, 8.0];

/// The Newton steps of one ball.
const NEWTON: usize = 16;

/// How near the ball's radius may come to a face's radius of curvature, relative to it. At the
/// radius itself the round's surface folds, and a size next under it often does not build, so a
/// search starts a little lower; it still tries the sizes between ([`Fold::past`]).
const FOCAL: f64 = 1e-4;

/// How much more tightly than the ball a face must bend for the round to fold for certain
/// ([`RoundLimit::folds`]): ten thousand times what the ball's place is found to.
const CLEAR: f64 = 1e-3;

/// How far over the least the limit elsewhere along the edge is looked for ([`Roll::least`]).
const ELSEWHERE: f64 = 0.01;

/// The steps in which the ball is grown again from the edge to the limit, and from there to the
/// size asked ([`Roll::folds`]).
const FOLD_STEPS: [u32; 2] = [16, 8];

/// How far a contact may move in one of those steps, in steps of the radius: further, the ball
/// may have been found at another place it touches both faces, which tells nothing of the round.
const FOLLOWED: f64 = 4.0;

/// The turn between two faces under which a round rolls on over their edge, the executives' own.
const TANGENCY: f64 = 10.0 * (PI / 180.0);

/// The turn (degrees) between two edges at a vertex under which one runs on into the other.
const RUNS_ON_DEG: f64 = 1.0;

/// The most edges an estimate is made for: each costs some hundred sections of the ball.
const MOST_EDGES: usize = 16;

/// Where the largest round of some edges lies, about ([`round_size_estimate`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundLimit {
    /// The radius.
    pub size: f64,
    /// Whether a face bends as tightly as the ball there, so that no larger one rolls whatever the
    /// overflow asked for. Else a contact reaches an edge of its face, or the round another one:
    /// past an edge a larger round may still build, held by it or over it.
    pub bends: bool,
    /// Where the round folds at the size asked, if that is certain.
    pub folds: Option<Fold>,
    /// The edge that limits the size, as an index into those asked.
    pub edge: usize,
    /// Whether a face between two corners of the edges asked is used up there: from this size on
    /// the contact is on it nowhere. A larger round would roll on the face's far edge alone,
    /// between two corners whose rounds then meet.
    pub used_up: bool,
    /// Whether edges asked meet at a corner. What the corner takes is not seen: it can limit the
    /// size first.
    pub corners: bool,
}

/// A place where a round of the size asked folds: the ball of that size touches both faces there,
/// inside them, and one bends more tightly than it. Given only for an edge closed on itself that no
/// other edge asked shares a face with, whose limit is higher elsewhere along it. Such a round has
/// no end to run out at, no other round to meet or to take its edge away, no corner, and no axis it
/// is turned about, so nothing but the ball rolling all along the edge makes it, and the ball does
/// not pass this place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    /// The point of the edge.
    pub edge: [f64; 3],
    /// Where the ball touches the face that bends more tightly.
    pub face: [f64; 3],
    /// The radius the face bends with there, from which on no round fits: over it by what it is
    /// found to, never under. [`RoundLimit::size`] keeps a margin off it, and sizes between can
    /// build.
    pub past: f64,
}

/// A face the ball touches.
struct Support {
    face: FaceId,
    surface: Surface,
    domain: Extent2d,
    /// Whether the surface closes on itself in u and in v.
    closed: [bool; 2],
    /// The other edges asked that bound the face and do not meet this one.
    beside: Vec<EdgeId>,
    /// Whether another edge asked bounds the face at all.
    shared: bool,
    /// Whether every other edge of the face meets this one, and there is one: the face narrows to
    /// nothing at an end of it.
    narrows: bool,
    /// The edges of the face, each with a box that holds it ([`Self::may_be_within`]).
    boxes: Vec<(EdgeId, Extent3d)>,
}

/// A support at a contact, its normal towards the ball.
struct Jet {
    s: Point3,
    su: Vec3,
    sv: Vec3,
    n: Vec3,
    nu: Vec3,
    nv: Vec3,
    /// The largest curvature towards the ball.
    k: f64,
}

/// A place along the edge.
struct Station {
    at: Point3,
    along: Vec3,
    /// The place on each support, and the side of its normal the ball is on.
    on: [(Point2, f64); 2],
}

/// A section of a chamfer that holds its setback: its contacts, the supports there, and whether one
/// contact runs back there while the other runs on.
struct Held {
    uv: [Point2; 2],
    jets: [Jet; 2],
    back: bool,
}

/// The most along the edge that a ball grows to ([`Roll::used_up_at`]).
#[derive(Clone, Copy, Default)]
struct Most {
    size: f64,
    /// Where along the edge, 0 to 1.
    x: f64,
    /// Its contacts, and the edge's point on each support there; `None` before the first.
    on: Option<[[Point2; 2]; 2]>,
}

/// The ball rolled along one edge, its stations through its contact on the first support.
struct Roll {
    /// Whether the sizes are the setbacks of a chamfer that holds them, not the ball's radii.
    held: bool,
    edge: EdgeId,
    ends: Vec<VertexId>,
    uses: [EdgeuseId; 2],
    supports: [Support; 2],
    tol: f64,
    /// How far a point of the edge may be off its curve.
    slack: f64,
}

/// About the largest radius below `size` at which a constant round of `edges` can roll along all of
/// them (the module's note): the search's grid size at or next under it is the one to build
/// first. `None` where nothing limits `size` that this sees, or where the ball cannot be followed (an
/// edge without two faces, a smooth one, more than 16 edges).
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations; a cancellation.
pub fn round_size_estimate(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
) -> Result<Option<RoundLimit>> {
    estimate(k, b, edges, size, false)
}

/// [`round_size_estimate`] for a chamfer of the setback `size` along both faces, held at every
/// station: [`RoundLimit::size`] is a setback, and [`RoundLimit::bends`] says that the chamfer folds
/// over itself from there on. It names no fold for certain ([`RoundLimit::folds`]): where the setback
/// cannot be held, a chamfer of one offset may still be built.
///
/// # Errors
/// As [`round_size_estimate`].
pub fn held_chamfer_estimate(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
) -> Result<Option<RoundLimit>> {
    estimate(k, b, edges, size, true)
}

/// [`round_size_estimate`], or where `held` [`held_chamfer_estimate`].
fn estimate(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
    held: bool,
) -> Result<Option<RoundLimit>> {
    if !(size.is_finite() && size > 0.0) || edges.len() > MOST_EDGES {
        return Ok(None);
    }
    let corners = meet_at_a_corner(k, b, edges)?;
    let mut least = RoundLimit {
        size: PAST * size,
        bends: false,
        folds: None,
        edge: 0,
        used_up: false,
        corners,
    };
    // a fold is one whatever limits another edge
    let mut folds: Option<Fold> = None;
    for (i, &e) in edges.iter().enumerate() {
        let Some(first) = edge::blend_edgeuse(k, b, e)? else {
            return Ok(None);
        };
        let Some(second) = eu::radial(b, first)? else {
            return Ok(None);
        };
        for uses in [[first, second], [second, first]] {
            let Some(roll) = Roll::new(k, b, e, uses, edges, held)? else {
                return Ok(None);
            };
            // a plane bends nowhere: the stations on the other face see all that these would
            if !roll.only_the_other_bends() {
                let asked = (!held && roll.apart()).then_some(size);
                if let Some(found) = roll.least(k, b, least.size, asked)? {
                    folds = match (folds, found.folds) {
                        (Some(x), Some(y)) => Some(if y.past < x.past { y } else { x }),
                        (x, y) => x.or(y),
                    };
                    least = RoundLimit {
                        edge: i,
                        corners,
                        ..found
                    };
                }
            }
            if corners && !held && roll.between_corners(k, b, edges)? {
                if let Some(used_up) = roll.used_up_at(k, b, least.size)? {
                    least = RoundLimit {
                        size: used_up,
                        bends: false,
                        folds: None,
                        edge: i,
                        used_up: true,
                        corners,
                    };
                }
            }
        }
    }
    least.folds = folds;
    // up by more than the growth settles to, so a limit that is a size of the grid is that size
    Ok(
        (least.size > 0.0 && least.size < size).then_some(RoundLimit {
            size: least.size * (1.0 + 10.0 * SETTLED),
            ..least
        }),
    )
}

/// Whether two of `edges` meet at a vertex and do not run on into each other there.
fn meet_at_a_corner(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    for (i, &e) in edges.iter().enumerate() {
        for &g in edges.iter().skip(i + 1) {
            for v in ends_of(b, e)? {
                if ends_of(b, g)?.contains(&v)
                    && !leaves(k, b, e, v)?.is_parallel_to(leaves(k, b, g, v)?, RUNS_ON_DEG)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The `[x, y, z, w]` with `a x + b y + c z + d w = to` and `p x + q y = off`; `None` where there
/// is not one.
fn solved([a, b, c, d]: [Vec3; 4], [p, q]: [f64; 2], to: Vec3, off: f64) -> Option<[f64; 4]> {
    // square to c and d the first two are left alone
    let square = c.cross(d);
    let (e, f, g) = (a.dot(square), b.dot(square), to.dot(square));
    let both = e * q - f * p;
    let (x, y) = ((g * q - f * off) / both, (e * off - g * p) / both);
    let (rest, area2) = (to - a * x - b * y, square.dot(square));
    let z = rest.cross(d).dot(square) / area2;
    let w = c.cross(rest).dot(square) / area2;
    let all = [x, y, z, w];
    all.iter().all(|x| x.is_finite()).then_some(all)
}

/// The tangent of edge `e` at its end `v`.
fn leaves(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Vec3> {
    let (start, _) = edge::start_end_vertices(b, e)?;
    edge::end_tangent(k, b, e, start == Some(v))
}

/// The vertices at the ends of edge `e`.
fn ends_of(b: &Brep, e: EdgeId) -> Result<Vec<VertexId>> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    Ok(start.into_iter().chain(end).collect())
}

impl Support {
    /// The face of edge use `u` of edge `e`, whose ends are `ends`; `None` where it has none.
    fn new(
        k: &Kernel,
        b: &Brep,
        e: EdgeId,
        ends: &[VertexId],
        u: EdgeuseId,
        edges: &[EdgeId],
    ) -> Result<Option<Self>> {
        let Some(face) = eu::face(b, u)? else {
            return Ok(None);
        };
        let Some(surface) = crate::topology::face::p2::surface(b, face)?.cloned() else {
            return Ok(None);
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let closes =
            |along| -> Result<bool> { Ok(surface.is_closed(k, &domain, along, None, false)?.0) };
        let closed = [closes(SurfParamType::U)?, closes(SurfParamType::V)?];
        let bounds = face_edges(b, face, None, false, None)?;
        let meets =
            |g: EdgeId| -> Result<bool> { Ok(ends_of(b, g)?.iter().any(|v| ends.contains(v))) };
        let (mut beside, mut shared) = (Vec::new(), false);
        for &g in edges {
            if g != e && bounds.contains(&g) {
                shared = true;
                if !meets(g)? {
                    beside.push(g);
                }
            }
        }
        let mut narrows = bounds.iter().any(|&g| g != e);
        for &g in &bounds {
            narrows = narrows && (g == e || meets(g)?);
        }
        // (an edge with no box is always asked how near it is)
        let boxes = bounds
            .iter()
            .filter_map(|&g| Some((g, edge_bounding_box(k, b, g, false).ok()?)))
            .collect();
        Ok(Some(Self {
            face,
            surface,
            domain,
            closed,
            beside,
            shared,
            narrows,
            boxes,
        }))
    }

    /// Whether edge `g` of the face may come within `reach` of `at`: not where its box is further
    /// off.
    fn may_be_within(&self, g: EdgeId, at: Point3, reach: f64) -> bool {
        self.boxes
            .iter()
            .find(|(e, _)| *e == g)
            .is_none_or(|(_, b)| b.min_distance(&Extent3d::from_point(at)) <= reach)
    }

    /// `uv`, across the surface's seam where it closes on itself.
    fn wrapped(&self, uv: Point2) -> Point2 {
        let turn = |closed: bool, x: f64, from: f64, length: f64| {
            if closed && length > 0.0 && !(from..=from + length).contains(&x) {
                from + (x - from).rem_euclid(length)
            } else {
                x
            }
        };
        let (min, [u, v]) = (self.domain.min(), self.closed);
        Point2::new(
            turn(u, uv.x, min.x, self.domain.x_length()),
            turn(v, uv.y, min.y, self.domain.y_length()),
        )
    }

    /// The surface at `uv`, its normal on `side`; `None` at a pole. Past the surface's domain it
    /// runs on straight: a plane is itself there, and a contact so far out is off its face.
    fn jet(&self, k: &Kernel, uv: Point2, side: f64) -> Result<Option<Jet>> {
        let on = self.domain.clamp_point(uv);
        let d = self
            .surface
            .evaluate(k, on, 2, 2, EvaluateFlags::default())?;
        let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(s), Some(su), Some(sv)) = (at(0, 0), at(1, 0), at(0, 1)) else {
            return Ok(None);
        };
        let (Some(suu), Some(suv), Some(svv)) = (at(2, 0), at(1, 1), at(0, 2)) else {
            return Ok(None);
        };
        let m = su.cross(sv);
        let area = m.length();
        if area.is_nan() || area <= EFF_ZERO * su.length() * sv.length() {
            return Ok(None);
        }
        let n = m * (side / area);
        let turning = |by: Vec3| {
            let by = by * (side / area);
            by - n * n.dot(by)
        };
        // the fundamental forms, and the larger root of their curvatures
        let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let (l, mm, nn) = (suu.dot(n), suv.dot(n), svv.dot(n));
        let area2 = area * area;
        let mean = (e * nn - 2.0 * f * mm + g * l) / (2.0 * area2);
        let gauss = (l * nn - mm * mm) / area2;
        Ok(Some(Jet {
            s: s + su * (uv.x - on.x) + sv * (uv.y - on.y),
            su,
            sv,
            n,
            nu: turning(suu.cross(sv) + su.cross(suv)),
            nv: turning(suv.cross(sv) + su.cross(svv)),
            k: mean + det::sqrt((mean * mean - gauss).max(0.0)),
        }))
    }
}

impl Roll {
    fn new(
        k: &Kernel,
        b: &mut Brep,
        e: EdgeId,
        uses: [EdgeuseId; 2],
        edges: &[EdgeId],
        held: bool,
    ) -> Result<Option<Self>> {
        let ends = ends_of(b, e)?;
        let [u0, u1] = uses;
        let (Some(s0), Some(s1)) = (
            Support::new(k, b, e, &ends, u0, edges)?,
            Support::new(k, b, e, &ends, u1, edges)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            held,
            edge: e,
            ends,
            uses,
            supports: [s0, s1],
            tol: brep_zone_tol_3d(k, b, SmallTopoType::default()),
            slack: edge::tolerance(b, e)?,
        }))
    }

    /// Whether the first support is a plane and the second is not.
    fn only_the_other_bends(&self) -> bool {
        let [first, second] = &self.supports;
        let flat = |s: &Support| matches!(s.surface.kind(), SurfaceKind::Plane(_));
        flat(first) && !flat(second)
    }

    /// Whether no other edge asked bounds either face: no other round can take this one's place.
    fn apart(&self) -> bool {
        self.supports.iter().all(|s| !s.shared)
    }

    /// Whether the first support narrows to nothing at the edge's two ends, and another of `edges`
    /// meets it at each.
    fn between_corners(&self, k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<bool> {
        let [first, _] = &self.supports;
        let &[start, end] = self.ends.as_slice() else {
            return Ok(false);
        };
        if !first.narrows || start == end {
            return Ok(false);
        }
        for v in [start, end] {
            let mut turns = false;
            for &g in edges {
                turns = turns
                    || (g != self.edge
                        && ends_of(b, g)?.contains(&v)
                        && !leaves(k, b, self.edge, v)?
                            .is_parallel_to(leaves(k, b, g, v)?, RUNS_ON_DEG));
            }
            if !turns {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The station at the parameter `t` of the edge; `None` where a face has no normal there or
    /// the two are smooth with each other.
    fn station(&self, k: &Kernel, b: &mut Brep, t: f64) -> Result<Option<Station>> {
        let ([u0, u1], [s0, s1]) = (self.uses, &self.supports);
        let options = BinormalOptions::default();
        let e0 = evaluate_binormal(k, b, u0, t, false, &options)?;
        let e1 = evaluate_binormal(k, b, u1, t, false, &options)?;
        let Ok(along) = e0.tangent.unitize() else {
            return Ok(None);
        };
        // the ball lies off each face on the side the other face runs to
        let side = |s: &Support, uv: Point2, to: Vec3| -> Result<Option<f64>> {
            let lean = s.jet(k, uv, 1.0)?.map_or(0.0, |j| j.n.dot(to));
            Ok((lean.abs() > EFF_ZERO).then_some(lean.signum()))
        };
        let (Some(side0), Some(side1)) =
            (side(s0, e0.uv, e1.binormal)?, side(s1, e1.uv, e0.binormal)?)
        else {
            return Ok(None);
        };
        Ok(Some(Station {
            at: e0.point,
            along,
            on: [(e0.uv, side0), (e1.uv, side1)],
        }))
    }

    /// The contacts of the ball of radius `r` (or of the chamfer of the setback `r`) that touches both
    /// supports, the first in the station's plane, by Newton's steps from the contacts `from`; `None`
    /// where they find none, or it does not roll there ([`Self::rolls`]).
    fn ball(
        &self,
        k: &Kernel,
        b: &mut Brep,
        station: &Station,
        r: f64,
        from: [Point2; 2],
    ) -> Result<Option<[Point2; 2]>> {
        let (uv, [j0, j1]) = if self.held {
            match self.section(k, station, r, from)? {
                Some(found) if !found.back => (found.uv, found.jets),
                _ => return Ok(None),
            }
        } else {
            match self.touching(k, station, r, from)? {
                Some(found) => found,
                None => return Ok(None),
            }
        };
        let [uv0, uv1] = uv;
        let rolls = self.rolls(k, b, r, station.at, [(&j0, uv0), (&j1, uv1)])?;
        Ok(rolls.then_some(uv))
    }

    /// The section of the chamfer of the setback `d` whose first contact is in the station's plane,
    /// by Newton's steps from `from`: the ball that touches both supports with the radius
    /// `d tan(wedge / 2)`, the wedge that between the tangent planes at its contacts
    /// ([`crate::surface::procedural_blend::chamfer::ChamferDefinition::station_offsets`]).
    fn section(
        &self,
        k: &Kernel,
        station: &Station,
        d: f64,
        from: [Point2; 2],
    ) -> Result<Option<Held>> {
        let ([s0, s1], [(_, side0), (_, side1)]) = (&self.supports, station.on);
        let [mut uv0, mut uv1] = from;
        for _ in 0..NEWTON {
            let (Some(j0), Some(j1)) = (s0.jet(k, uv0, side0)?, s1.jet(k, uv1, side1)?) else {
                return Ok(None);
            };
            // the dot of the normals is the wedge's cosine, its sign turned
            let p = j0.n.dot(j1.n);
            let square = 1.0 - p * p;
            if square.is_nan() || square <= EFF_ZERO {
                return Ok(None);
            }
            let r = d * det::sqrt((1.0 + p) / (1.0 - p));
            let grows = (j0.n - j1.n) * (r / square);
            let columns = [
                j0.su + j0.nu * r + grows * j0.nu.dot(j1.n),
                j0.sv + j0.nv * r + grows * j0.nv.dot(j1.n),
                grows * j0.n.dot(j1.nu) - (j1.su + j1.nu * r),
                grows * j0.n.dot(j1.nv) - (j1.sv + j1.nv * r),
            ];
            let row = [station.along.dot(j0.su), station.along.dot(j0.sv)];
            let gap = (j0.s + j0.n * r) - (j1.s + j1.n * r);
            let off = station.along.dot(j0.s - station.at);
            if gap.length() <= 1e-9 * d && off.abs() <= 1e-9 * d {
                // how the contacts move as the station's plane does, along the section's normal
                let Some([du, dv, dp, dq]) = solved(columns, row, Vec3::ZERO, 1.0) else {
                    return Ok(None);
                };
                let normal = j0.n.cross(j1.n);
                let first = (j0.su * du + j0.sv * dv).dot(normal);
                let second = (j1.su * dp + j1.sv * dq).dot(normal);
                return Ok(Some(Held {
                    uv: [uv0, uv1],
                    jets: [j0, j1],
                    back: first * second < 0.0,
                }));
            }
            let Some([du, dv, dp, dq]) = solved(columns, row, gap * -1.0, -off) else {
                return Ok(None);
            };
            uv0 = s0.wrapped(Point2::new(uv0.x + du, uv0.y + dv));
            uv1 = s1.wrapped(Point2::new(uv1.x + dp, uv1.y + dq));
        }
        Ok(None)
    }

    /// The contacts of the ball of radius `r` that touches both supports' surfaces, the first in
    /// the station's plane, whether it rolls there or not, by Newton's steps from `from`.
    fn touching(
        &self,
        k: &Kernel,
        station: &Station,
        r: f64,
        from: [Point2; 2],
    ) -> Result<Option<([Point2; 2], [Jet; 2])>> {
        let ([s0, s1], [(_, side0), (_, side1)]) = (&self.supports, station.on);
        let [mut uv0, mut uv1] = from;
        for _ in 0..NEWTON {
            let (Some(j0), Some(j1)) = (s0.jet(k, uv0, side0)?, s1.jet(k, uv1, side1)?) else {
                return Ok(None);
            };
            // the two offsets by the radius meet in the ball's centre
            let gap = (j0.s + j0.n * r) - (j1.s + j1.n * r);
            let off = station.along.dot(j0.s - station.at);
            if gap.length() <= 1e-9 * r && off.abs() <= 1e-9 * r {
                return Ok(Some(([uv0, uv1], [j0, j1])));
            }
            let columns = [
                j0.su + j0.nu * r,
                j0.sv + j0.nv * r,
                (j1.su + j1.nu * r) * -1.0,
                (j1.sv + j1.nv * r) * -1.0,
            ];
            let row = [station.along.dot(j0.su), station.along.dot(j0.sv)];
            let Some([du, dv, dp, dq]) = solved(columns, row, gap * -1.0, -off) else {
                return Ok(None);
            };
            uv0 = s0.wrapped(Point2::new(uv0.x + du, uv0.y + dv));
            uv1 = s1.wrapped(Point2::new(uv1.x + dp, uv1.y + dq));
        }
        Ok(None)
    }

    /// Whether the ball of radius `r` rolls on at its contacts `on`, `edge` the edge's point there:
    /// neither face bends as tightly as it, and both contacts are on their faces. A held chamfer's
    /// ball changes along the edge: where it folds is read from its contacts ([`Self::section`]), not
    /// from the faces' bends.
    fn rolls(
        &self,
        k: &Kernel,
        b: &mut Brep,
        r: f64,
        edge: Point3,
        on: [(&Jet, Point2); 2],
    ) -> Result<bool> {
        if !self.held && !on.iter().all(|(jet, _)| 1.0 - r * jet.k > FOCAL) {
            return Ok(false);
        }
        for (support, (jet, uv)) in self.supports.iter().zip(on) {
            if !self.stays(k, b, support, edge, (uv, jet.s))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the contact `at` (`uv`) is one the round may have on `support`: nearer its own
    /// edge than any other asked, and on the face or past an edge that does not stop it, a smooth
    /// one or one at an end of its own. `edge`: a point of its own edge. An edge whose box is
    /// further off than that is not the nearest, and is not asked.
    fn stays(
        &self,
        k: &Kernel,
        b: &mut Brep,
        support: &Support,
        edge: Point3,
        (uv, at): (Point2, Point3),
    ) -> Result<bool> {
        let reach = at.distance(edge) + self.slack + self.tol;
        let far = |b: &Brep, e: EdgeId| -> Result<f64> {
            Ok(edge_closest_point(k, b, e, at)?.closest.distance)
        };
        let mut own = None;
        for &g in &support.beside {
            if !support.may_be_within(g, at, reach) {
                continue;
            }
            let own = match own {
                Some(own) => own,
                None => *own.insert(far(b, self.edge)?),
            };
            if far(b, g)? < own {
                return Ok(false);
            }
        }
        if self.on_face(k, b, support, uv)? {
            return Ok(true);
        }
        let mut over: Option<(f64, EdgeId)> = None;
        for e in face_edges(b, support.face, None, false, None)? {
            if !support.may_be_within(e, at, reach) {
                continue;
            }
            let d = far(b, e)?;
            if over.is_none_or(|(least, _)| d < least) {
                over = Some((d, e));
            }
        }
        let Some((_, over)) = over.filter(|&(_, e)| e != self.edge) else {
            return Ok(false);
        };
        Ok(ends_of(b, over)?.iter().any(|v| self.ends.contains(v))
            || test_manifold_tangent_rollover(k, b, over, TANGENCY)?.0)
    }

    /// Whether `uv` lies on the face of `support`, its edges included.
    fn on_face(&self, k: &Kernel, b: &mut Brep, support: &Support, uv: Point2) -> Result<bool> {
        let mut class = PointClassification::<EntityRef>::new(self.tol);
        let options = PointClassifyOptions {
            src_zone_tol_3d: self.tol,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..PointClassifyOptions::default()
        };
        point_classify(k, b, support.face, uv, &mut class, options)?;
        Ok(!matches!(
            class.point_class(),
            PointClassType::Unknown | PointClassType::Nothing
        ))
    }

    /// The largest radius up to `cap` that the ball grows to from the edge at the parameter `t`,
    /// `cap` where it has no station there. `near`: the contacts of the last one found, tried first
    /// for `cap` itself and for sizes ever further under it, then this one's. Along an edge the limit
    /// seldom changes much from one place to the next, so the ball is grown from the edge only where
    /// none of those is found.
    fn limit(
        &self,
        k: &Kernel,
        b: &mut Brep,
        t: f64,
        cap: f64,
        near: &mut Option<[Point2; 2]>,
    ) -> Result<f64> {
        k.check_cancelled(OP)?;
        let Some(station) = self.station(k, b, t)? else {
            return Ok(cap);
        };
        let mut under_it = None;
        if let Some(from) = *near {
            // a little under it: a limit that is the same all along the edge is found once
            let under = cap * (1.0 - 10.0 * SETTLED);
            if let Some(uv) = self.ball(k, b, &station, under, from)? {
                *near = Some(uv);
                return Ok(cap);
            }
            let [mut down, by] = DOWN;
            let mut refused = under;
            while down < 0.5 {
                let r = cap * (1.0 - down);
                if let Some(uv) = self.ball(k, b, &station, r, from)? {
                    under_it = Some((r, 0.5 * (refused - r), uv));
                    break;
                }
                refused = r;
                down *= by;
            }
        }
        // once a size is refused the limit lies within the step to it, halved from then on
        let mut halved = under_it.is_some();
        let from_edge = || (0.0, cap / GROWTHS, station.on.map(|(uv, _)| uv));
        let (mut r, mut step, mut uv) = under_it.unwrap_or_else(from_edge);
        while r < cap && step > SETTLED * r.max(1e-3 * cap) {
            let next = (r + step).min(cap);
            if let Some(found) = self.ball(k, b, &station, next, uv)? {
                (r, uv) = (next, found);
            } else {
                halved = true;
            }
            if halved {
                step *= 0.5;
            }
        }
        *near = Some(uv);
        Ok(r)
    }

    /// The size from which on the ball's contact lies on the first support at no station: the most
    /// along the edge of the size at which it leaves it. `None` where that is not under `cap`.
    fn used_up_at(&self, k: &Kernel, b: &mut Brep, cap: f64) -> Result<Option<f64>> {
        let interval = edge::interval(b, self.edge)?;
        let mut most = Most::default();
        let mut stations: Vec<f64> = (0..=STATIONS)
            .map(|j| f64::from(j) / f64::from(STATIONS))
            .collect();
        let mut half = 0.5 / f64::from(STATIONS);
        for _ in 0..=NARROWINGS {
            for x in stations {
                self.stays_to(k, b, (interval.evaluate(x), x), cap, &mut most)?;
                if most.size >= cap {
                    return Ok(None);
                }
            }
            stations = [most.x - half, most.x + half]
                .into_iter()
                .filter(|x| (0.0..=1.0).contains(x))
                .collect();
            half *= 0.5;
        }
        Ok((most.size > 0.0).then_some(most.size))
    }

    /// Raises `most` to the size, up to `cap`, to which the ball grows from the edge at the parameter
    /// `t`, the place `x` along it, with its first contact on the first support, where that is more.
    fn stays_to(
        &self,
        k: &Kernel,
        b: &mut Brep,
        (t, x): (f64, f64),
        cap: f64,
        most: &mut Most,
    ) -> Result<()> {
        k.check_cancelled(OP)?;
        let [first, second] = &self.supports;
        let Some(station) = self.station(k, b, t)? else {
            return Ok(());
        };
        let edge = station.on.map(|(uv, _)| uv);
        let (mut size, mut uv) = (0.0, edge);
        if let Some([contacts, there]) = most.on {
            // the contacts there, moved with the edge; where no ball is found from them, this
            // station's is grown from the edge
            let moved = |here: Point2, contact: Point2, there: Point2| {
                Point2::new(here.x + contact.x - there.x, here.y + contact.y - there.y)
            };
            let ([h0, h1], [c0, c1], [t0, t1]) = (edge, contacts, there);
            let near = [
                first.wrapped(moved(h0, c0, t0)),
                second.wrapped(moved(h1, c1, t1)),
            ];
            let over = most.size * (1.0 + 10.0 * SETTLED);
            if let Some((found, _)) = self.touching(k, &station, over, near)? {
                let [uv0, _] = found;
                if !self.on_face(k, b, first, uv0)? {
                    return Ok(());
                }
                (size, uv) = (over, found);
            }
        }
        let mut step = cap / GROWTHS;
        while size < cap && step > SETTLED * size.max(1e-3 * cap) {
            let next = (size + step).min(cap);
            let found = match self.touching(k, &station, next, uv)? {
                Some((found, _)) => {
                    let [uv0, _] = found;
                    self.on_face(k, b, first, uv0)?.then_some(found)
                }
                None => None,
            };
            if let Some(found) = found {
                (size, uv) = (next, found);
            } else {
                step *= 0.5;
            }
        }
        if size > most.size {
            *most = Most {
                size,
                x,
                on: Some([uv, edge]),
            };
        }
        Ok(())
    }

    /// The least of [`Self::limit`] along the edge; `None` where nothing on it is less than `cap`.
    /// `asked`: the size asked, for an edge alone ([`Self::folds`]).
    fn least(
        &self,
        k: &Kernel,
        b: &mut Brep,
        cap: f64,
        asked: Option<f64>,
    ) -> Result<Option<RoundLimit>> {
        let interval = edge::interval(b, self.edge)?;
        let closed = edge::is_closed(b, self.edge)?;
        let mut near = None;
        // the least, where, and its contacts
        let mut least = (cap, 0.0, None);
        for j in 0..=STATIONS {
            let x = f64::from(j) / f64::from(STATIONS);
            let r = self.limit(k, b, interval.evaluate(x), least.0, &mut near)?;
            if r < least.0 {
                least = (r, x, near);
            }
        }
        if least.0 >= cap {
            return Ok(None);
        }
        let mut step = 1.0 / f64::from(STATIONS);
        for _ in 0..NARROWINGS {
            step *= 0.5;
            for by in [-step, step] {
                let x = least.1 + by;
                let x = if closed {
                    x.rem_euclid(1.0)
                } else {
                    x.clamp(0.0, 1.0)
                };
                let mut near = least.2;
                let r = self.limit(k, b, interval.evaluate(x), least.0, &mut near)?;
                if r < least.0 {
                    least = (r, x, near);
                    break;
                }
            }
        }
        let (size, x, on) = least;
        let (mut bends, mut folds) = (false, None);
        if let (Some(station), Some(on)) = (self.station(k, b, interval.evaluate(x))?, on) {
            for ((support, (_, side)), uv) in self.supports.iter().zip(station.on).zip(on) {
                let jet = support.jet(k, uv, side)?;
                bends |= !self.held && jet.is_some_and(|jet| 1.0 - size * jet.k < 10.0 * FOCAL);
            }
            if self.held {
                let past = self.section(k, &station, size * (1.0 + 10.0 * FOCAL), on)?;
                bends = past.is_some_and(|past| past.back);
            }
            if let Some(asked) = asked.filter(|_| bends && closed) {
                // where the limit is the same all along the edge the faces may be turned about one
                // axis, and a round as wide as they are is built otherwise
                let mut varies = false;
                for by in [0.25, 0.125] {
                    let t = interval.evaluate((x + by).rem_euclid(1.0));
                    varies = varies
                        || self.limit(k, b, t, (1.0 + ELSEWHERE) * size, &mut None)?
                            > (1.0 + 10.0 * FOCAL) * size;
                }
                if varies {
                    folds = self.folds(k, b, &station, size, asked, on)?;
                }
            }
        }
        Ok(Some(RoundLimit {
            size,
            bends,
            folds,
            edge: 0,
            used_up: false,
            corners: false,
        }))
    }

    /// Whether the ball, whose contacts at the radius `size` are `on`, does not fit a face at
    /// `station` when grown to the radius `asked`, both contacts still on their faces. `None` too
    /// where it is not found there, or cannot be followed there from the edge in small steps
    /// through `on` ([`FOLLOWED`]): sizes over `size` are refused on this answer, so it must not
    /// come from another ball that touches both faces.
    fn folds(
        &self,
        k: &Kernel,
        b: &mut Brep,
        station: &Station,
        size: f64,
        asked: f64,
        on: [Point2; 2],
    ) -> Result<Option<Fold>> {
        let apart = |a: &[Point3; 2], b: &[Point3; 2]| {
            a.iter()
                .zip(b)
                .map(|(p, q)| p.distance(*q))
                .fold(0.0, f64::max)
        };
        let Some((_, [l0, l1])) = self.touching(k, station, size, on)? else {
            return Ok(None);
        };
        // the radius the face bends with there, by one secant step from what is left to it
        let left = 1.0 - size * l0.k.max(l1.k);
        let further = size * (1.0 + left);
        let Some((_, [o0, o1])) = self.touching(k, station, further, on)? else {
            return Ok(None);
        };
        let over = 1.0 - further * o0.k.max(o1.k);
        let bent = size + (further - size) * left / (left - over);
        if !(size..=size * (1.0 + 20.0 * FOCAL)).contains(&bent) {
            return Ok(None);
        }
        let limit = [l0.s, l1.s];
        let mut uv = station.on.map(|(uv, _)| uv);
        let (mut at, mut jets) = ([station.at; 2], None);
        let mut from = 0.0;
        for (to, steps) in [size, asked].into_iter().zip(FOLD_STEPS) {
            let step = (to - from) / f64::from(steps);
            for i in 1..=steps {
                let r = from + step * f64::from(i);
                let Some((next, [j0, j1])) = self.touching(k, station, r, uv)? else {
                    return Ok(None);
                };
                let now = [j0.s, j1.s];
                if apart(&now, &at) > FOLLOWED * step {
                    return Ok(None);
                }
                (uv, at, jets) = (next, now, Some([j0, j1]));
            }
            // grown to the limit it is the ball found there
            if from == 0.0 && apart(&at, &limit) > 1e-3 * size {
                return Ok(None);
            }
            from = to;
        }
        for (support, uv) in self.supports.iter().zip(uv) {
            if !self.on_face(k, b, support, uv)? {
                return Ok(None);
            }
        }
        let tight = jets
            .into_iter()
            .flatten()
            .max_by(|a, b| a.k.total_cmp(&b.k));
        let at = |p: Point3| [p.x, p.y, p.z];
        Ok(tight
            .filter(|jet| asked * jet.k > 1.0 + CLEAR)
            .map(|jet| Fold {
                edge: at(station.at),
                face: at(jet.s),
                past: bent * (1.0 + SETTLED),
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fit_search::candidate_under;
    use crate::boolean::api_brep::boolean_union;
    use crate::curve::curve::Curve;
    use crate::primitive::api_curves::create_ellipse;
    use crate::primitive::api_primitives::{create_box, create_cone, create_cylinder};
    use crate::sweep::api_brep::create_linear_sweep;

    /// The edges of `b` whose middle passes `at`.
    fn edges_where(k: &Kernel, b: &Brep, at: impl Fn(Point3) -> bool) -> Vec<EdgeId> {
        let mut found = Vec::new();
        for e in b.edges().ids() {
            let curve = edge::evaluation_curve(b, e).unwrap().unwrap();
            let t = edge::interval(b, e).unwrap().evaluate(0.5);
            if at(curve.evaluate_point(k, t).unwrap()) {
                found.push(e);
            }
        }
        found
    }

    fn origin() -> Point3 {
        Point3::new(0.0, 0.0, 0.0)
    }

    /// Whether `estimate` is `limit`, less what the margin kept off a face's curvature takes, for a
    /// face that bends so tightly or (`bends` false) a contact at the end of its face.
    fn is_limit(estimate: Option<RoundLimit>, limit: f64, bends: bool) -> bool {
        estimate.is_some_and(|r| {
            r.bends == bends
                && r.size <= limit * (1.0 + 1e-5)
                && r.size >= limit * (1.0 - 3.0 * FOCAL)
        })
    }

    /// A boss of radius 15 on a disc of radius 50: the foot's round reaches the disc's rim at 35,
    /// and the size of the search's grid to build first is 35 itself. Below that nothing limits it.
    #[test]
    fn the_round_at_a_boss_foot_reaches_the_disc_s_rim() {
        let mut k = Kernel::default();
        let disc = create_cylinder(&mut k, origin(), 50.0, 5.0).unwrap();
        let boss = create_cylinder(&mut k, Point3::new(0.0, 0.0, 2.0), 15.0, 58.0).unwrap();
        let mut b = boolean_union(&mut k, disc, boss).unwrap();
        let foot = edges_where(&k, &b, |p| {
            (p.z - 5.0).abs() < 1e-6 && (det::hypot(p.x, p.y) - 15.0).abs() < 1e-6
        });
        assert!(!foot.is_empty());
        for asked in [35.1, 40.0, 70.0] {
            let r = round_size_estimate(&k, &mut b, &foot, asked).unwrap();
            assert!(is_limit(r, 35.0, false), "asked {asked}: {r:?}");
            let first = r.and_then(|r| candidate_under(r.size, asked, 0.0)).unwrap();
            assert!((first - 35.0).abs() < 1e-9, "asked {asked}: {first}");
        }
        assert_eq!(round_size_estimate(&k, &mut b, &foot, 34.0).unwrap(), None);
    }

    /// The rim of a post of radius 10: the ball is as wide as the post at 10; of one only 6 tall,
    /// its contact reaches the other rim at 6, and with both rims rounded the two meet at 3.
    #[test]
    fn a_post_s_rim_is_limited_by_its_radius_and_its_height() {
        let mut k = Kernel::default();
        for (height, limit, both) in [(30.0, 10.0, 10.0), (6.0, 6.0, 3.0)] {
            let mut b = create_cylinder(&mut k, origin(), 10.0, height).unwrap();
            let top = edges_where(&k, &b, |p| (p.z - height).abs() < 1e-6);
            let rims = edges_where(&k, &b, |p| p.z.abs() < 1e-6 || (p.z - height).abs() < 1e-6);
            assert_eq!((top.len(), rims.len()), (1, 2));
            let r = round_size_estimate(&k, &mut b, &top, 12.0).unwrap();
            assert!(is_limit(r, limit, height > 10.0), "height {height}: {r:?}");
            let r = round_size_estimate(&k, &mut b, &rims, 12.0).unwrap();
            assert!(
                is_limit(r, both, height > 10.0),
                "both rims, height {height}: {r:?}"
            );
        }
    }

    /// The feet of two bosses 60 apart on a plate 40 wide: each round reaches the plate's side at 15,
    /// asked alone or with the other's, whose edge on the plate is never the nearer.
    #[test]
    fn a_far_edge_asked_too_changes_nothing() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(-50.0, -20.0, 0.0), 100.0, 40.0, 5.0).unwrap();
        for x in [-30.0, 30.0] {
            let boss = create_cylinder(&mut k, Point3::new(x, 0.0, 2.0), 5.0, 58.0).unwrap();
            b = boolean_union(&mut k, b, boss).unwrap();
        }
        let foot = |b: &Brep, k: &Kernel, x: f64| {
            edges_where(k, b, |p| {
                (p.z - 5.0).abs() < 1e-6 && (det::hypot(p.x - x, p.y) - 5.0).abs() < 1e-6
            })
        };
        let one = foot(&b, &k, -30.0);
        let both = [one.clone(), foot(&b, &k, 30.0)].concat();
        assert_eq!(both.len(), 2 * one.len());
        for edges in [&one, &both] {
            let r = round_size_estimate(&k, &mut b, edges, 18.0).unwrap();
            assert!(is_limit(r, 15.0, false), "{} edges: {r:?}", edges.len());
        }
    }

    /// The rim of an elliptic post of half axes 32 and 24, whose wall bends tightest at the ends of
    /// the long axis, with the radius 24 * 24 / 32 = 18. Sections through the ball's centre beside
    /// those ends find a ball further along, and gave more.
    #[test]
    fn an_elliptic_rim_is_limited_by_its_tightest_curvature() {
        let mut k = Kernel::default();
        let ellipse = Curve::from(create_ellipse(&k, origin(), 32.0, 24.0).unwrap());
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut b = create_linear_sweep(&mut k, &[Some(&ellipse)], up, 50.0, true).unwrap();
        let top = edges_where(&k, &b, |p| (p.z - 50.0).abs() < 1e-6);
        assert!(!top.is_empty());
        for asked in [18.1, 18.5, 26.0, 60.0] {
            let r = round_size_estimate(&k, &mut b, &top, asked).unwrap();
            assert!(is_limit(r, 18.0, true), "asked {asked}: {r:?}");
        }
        assert_eq!(round_size_estimate(&k, &mut b, &top, 17.0).unwrap(), None);
    }

    /// A round folds for certain only where the edge is alone, the size asked is clear of the limit,
    /// the ball of that size still touches both faces, and the limit is no turned face's: on the
    /// ellipse's rim at 26 it does, at an end of the long axis; not at 18.01 (0.06% over), at 60 (the
    /// contact 60 down a wall of 50), with both rims asked, on a round post, or at a boss's foot, where
    /// a larger round rolls on past the disc's edge.
    #[test]
    fn a_round_folds_for_certain_only_at_a_tight_place_of_one_closed_edge() {
        let mut k = Kernel::default();
        let ellipse = Curve::from(create_ellipse(&k, origin(), 32.0, 24.0).unwrap());
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut b = create_linear_sweep(&mut k, &[Some(&ellipse)], up, 50.0, true).unwrap();
        let top = edges_where(&k, &b, |p| (p.z - 50.0).abs() < 1e-6);
        let rims = edges_where(&k, &b, |p| p.z.abs() < 1e-6 || (p.z - 50.0).abs() < 1e-6);
        assert_eq!((top.len(), rims.len()), (1, 2));
        let mut folds = |edges: &[EdgeId], asked: f64| {
            let r = round_size_estimate(&k, &mut b, edges, asked).unwrap();
            r.and_then(|r| r.folds)
        };
        for asked in [18.1, 19.0, 26.0, 27.0] {
            let fold = folds(&top, asked).unwrap_or_else(|| panic!("asked {asked}"));
            let [x, y, z] = fold.edge;
            assert!((x.abs() - 32.0).abs() < 1e-3 && y.abs() < 0.2, "{fold:?}");
            assert!((z - 50.0).abs() < 1e-9, "{fold:?}");
            assert!((fold.face[2] - (50.0 - asked)).abs() < 1e-6, "{fold:?}");
            // the wall bends with the radius 18 there, all the way down
            assert!((18.0..18.0 * (1.0 + 1e-6)).contains(&fold.past), "{fold:?}");
        }
        for asked in [18.01, 60.0] {
            assert_eq!(folds(&top, asked), None, "asked {asked}");
        }
        assert_eq!(folds(&rims, 20.0), None);
        let mut post = create_cylinder(&mut k, origin(), 10.0, 30.0).unwrap();
        let rim = edges_where(&k, &post, |p| (p.z - 30.0).abs() < 1e-6);
        let r = round_size_estimate(&k, &mut post, &rim, 12.0).unwrap();
        assert!(r.is_some_and(|r| r.bends && r.folds.is_none()), "{r:?}");
        let disc = create_cylinder(&mut k, origin(), 50.0, 5.0).unwrap();
        let boss = create_cylinder(&mut k, Point3::new(0.0, 0.0, 2.0), 15.0, 58.0).unwrap();
        let mut b = boolean_union(&mut k, disc, boss).unwrap();
        let foot = edges_where(&k, &b, |p| {
            (p.z - 5.0).abs() < 1e-6 && (det::hypot(p.x, p.y) - 15.0).abs() < 1e-6
        });
        let r = round_size_estimate(&k, &mut b, &foot, 45.0).unwrap();
        assert!(r.is_some_and(|r| !r.bends && r.folds.is_none()), "{r:?}");
    }

    /// The small rim (radius 10) of a cone whose wall leans out by the angle of sine 0.6: the ball
    /// that touches the top and the wall all round has the radius 10 * 0.8 / (1 - 0.6) = 20.
    #[test]
    fn a_leaning_wall_moves_the_limit() {
        let mut k = Kernel::default();
        let mut b = create_cone(&mut k, origin(), 40.0, 10.0, 40.0).unwrap();
        let top = edges_where(&k, &b, |p| (p.z - 40.0).abs() < 1e-6);
        assert_eq!(top.len(), 1);
        let r = round_size_estimate(&k, &mut b, &top, 30.0).unwrap();
        assert!(is_limit(r, 20.0, true), "{r:?}");
    }

    /// One edge of a box is limited by the narrower face beside it, and so are two that meet at a
    /// corner, which is said; a size that is none gives no estimate.
    #[test]
    fn a_box_edge_is_limited_by_its_faces_and_a_corner_is_said() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, origin(), 30.0, 20.0, 10.0).unwrap();
        let near = |p: Point3, q: Point3| (p - q).length() < 1e-6;
        let along = edges_where(&k, &b, |p| near(p, Point3::new(15.0, 0.0, 10.0)));
        let across = edges_where(&k, &b, |p| near(p, Point3::new(0.0, 10.0, 10.0)));
        assert_eq!((along.len(), across.len()), (1, 1));
        let r = round_size_estimate(&k, &mut b, &along, 14.0).unwrap();
        assert!(is_limit(r, 10.0, false), "{r:?}");
        assert!(r.is_some_and(|r| !r.corners && !r.used_up), "{r:?}");
        let two = [along, across].concat();
        let r = round_size_estimate(&k, &mut b, &two, 14.0).unwrap();
        assert!(is_limit(r, 10.0, false), "{r:?}");
        assert!(r.is_some_and(|r| r.corners && !r.used_up), "{r:?}");
        for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                round_size_estimate(&k, &mut b, &two[..1], size).unwrap(),
                None
            );
        }
    }

    /// A boss of radius 5 from z = 4 up that stands 2 out of a slab's side: its bottom is left out as
    /// a piece between the slab's side and the boss's rim, 2 wide at its middle and nothing at its
    /// ends, where the boss's foot runs up the side. Rounded with those, the bottom's edge at the
    /// side has a contact on it until 2, there and nowhere else.
    #[test]
    fn a_face_between_two_corners_is_used_up_where_it_is_widest() {
        let mut k = Kernel::default();
        let slab = create_box(&mut k, Point3::new(-20.0, -30.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let boss = create_cylinder(&mut k, Point3::new(0.0, -3.0, 4.0), 5.0, 16.0).unwrap();
        let mut b = boolean_union(&mut k, slab, boss).unwrap();
        let near = |p: Point3, q: Point3| (p - q).length() < 1e-6;
        let bottom = edges_where(&k, &b, |p| near(p, Point3::new(0.0, 0.0, 4.0)));
        let sides = edges_where(&k, &b, |p| {
            near(p, Point3::new(4.0, 0.0, 7.0)) || near(p, Point3::new(-4.0, 0.0, 7.0))
        });
        assert_eq!((bottom.len(), sides.len()), (1, 2));
        let all = [sides, bottom.clone()].concat();
        let r = round_size_estimate(&k, &mut b, &all, 3.0).unwrap();
        let used_up = |r: RoundLimit| r.used_up && r.corners && !r.bends && r.edge == 2;
        assert!(r.is_some_and(used_up), "{r:?}");
        assert!(r.is_some_and(|r| (r.size - 2.0).abs() < 1e-3), "{r:?}");
        assert_eq!(round_size_estimate(&k, &mut b, &all, 1.8).unwrap(), None);
        // alone it has no corner: a larger round may roll on over the rim
        let r = round_size_estimate(&k, &mut b, &bottom, 3.0).unwrap();
        assert!(r.is_none_or(|r| !r.used_up), "{r:?}");
    }

    /// A chamfer of the elliptic post's rim that holds its setback folds where the setback is the
    /// rim's least radius of curvature, 18: there its contact on the top runs back. On a round post
    /// it folds at the post's radius all round. No fold is certain: one of one offset may be built.
    #[test]
    fn a_held_chamfer_folds_where_its_contact_runs_back() {
        let mut k = Kernel::default();
        let ellipse = Curve::from(create_ellipse(&k, origin(), 32.0, 24.0).unwrap());
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut b = create_linear_sweep(&mut k, &[Some(&ellipse)], up, 50.0, true).unwrap();
        let mut post = create_cylinder(&mut k, origin(), 10.0, 30.0).unwrap();
        let top = edges_where(&k, &b, |p| (p.z - 50.0).abs() < 1e-6);
        let rim = edges_where(&k, &post, |p| (p.z - 30.0).abs() < 1e-6);
        for (body, edges, asked, limit) in
            [(&mut b, &top, 26.0, 18.0), (&mut post, &rim, 12.0, 10.0)]
        {
            let r = held_chamfer_estimate(&k, body, edges, asked).unwrap();
            assert!(is_limit(r, limit, true), "{limit}: {r:?}");
            assert!(r.is_some_and(|r| r.folds.is_none()), "{limit}: {r:?}");
            let under = 0.99 * limit;
            assert_eq!(held_chamfer_estimate(&k, body, edges, under).unwrap(), None);
        }
    }
}
