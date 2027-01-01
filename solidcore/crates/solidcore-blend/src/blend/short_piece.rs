//! (not upstream, tangency-labs/solidcraft#41706) A blend whose contact line passes a corner of
//! the face it rolls on by little more than the body's tolerance.
//!
//! Past the corner of a chamfer the round crosses, the contact line runs on over the face by a
//! short piece, and the round's end turns there onto the next wall over an edge as short as that.
//! A blend is approximated to four times how accurately its edge is known, and its trim takes what
//! lies within ten times that of a face to lie on it ([`ON_FACE`]). A piece shorter than the two
//! together is there for one step and not for the next, and the blend was refused, by one step or
//! another as the slope beside the corner and the radius went, or built without the piece. Longer
//! and shorter pieces built.
//!
//! How far each corner lies from the contact line is read off the body before the blend
//! ([`told_apart`]). Where a piece is that short and the blend is refused or leaves the piece out,
//! it is worked once more at the tolerance that sets the piece apart. No tolerance is made finer than
//! the body is: an edge keeps at least a proved bound on how far it lies from its faces and trims, or
//! its own tolerance where there is no such bound, and a vertex at least how far it lies from the
//! edges it ends ([`WorkedFiner::on`]). The body's own tolerances are put back on it after the blend
//! ([`WorkedFiner::put_back`]).

use std::collections::{btree_map::Entry, BTreeMap};

use crate::blend::chamfer_side::wedge_at_middle;
use crate::blend::fillet_overflow::distance_to_surface;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::prism::measure::outward_is_natural;
use crate::query::edge::{calculate_tight_bounding_box, closest_point};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as brep1;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{edge_face_gap_bound, trim_deviation_bound};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// How far off a face, in how accurately the blend's edge is known, a line can lie that the blend's
/// trim takes to lie on it: `TOL_FACTOR` of `FilletExecutive::set_fillet_parameters` times the ten
/// of `on_tol` in `trim_at_creases`.
const ON_FACE: f64 = 4.0 * 10.0;

/// How long, likewise, the piece past a corner has to be for the corner of the blend's sheet it cuts
/// off to hold a point that far from each of its sides: 2 sqrt 3 times as long, the side of an
/// equilateral triangle over the radius of the circle in it.
const PIECE: f64 = ON_FACE * 2.0 * 1.732_050_807_568_877_2;

/// How near a proved bound on an edge's distance from its faces is worked out, in the finer
/// tolerance: one up to twice it is as good as a smaller one. The exact bound on a round's end arc
/// that lies 1.15 times the tolerance off its trim takes seconds, a blend a twentieth of one.
const ENOUGH: f64 = 2.0;

/// The fit tolerance, likewise, that a bound past [`ENOUGH`] is worked out for: it is cut to a
/// thousandth of it, so a tenth of the finer tolerance.
const FIT: f64 = 100.0;

/// The tolerances a body came with, while a blend is worked on it at a finer one.
pub struct WorkedFiner {
    body: f64,
    /// The most the blended body's tolerance may be: a quarter of the shortest piece past a corner,
    /// which is an edge of that body, so that the tolerances of its two ends stay apart, but no less
    /// than a body made here has.
    most: f64,
    faces: BTreeMap<FaceId, f64>,
    edges: BTreeMap<EdgeId, f64>,
    vertices: BTreeMap<VertexId, f64>,
}

/// A blended edge between two faces, as far as its contact lines need.
struct Blended {
    edge: EdgeId,
    faces: [FaceId; 2],
    /// The angle between the faces' outward normals, at the edge's middle.
    wedge: f64,
    size: Size,
}

/// A blend's size along one of its edges, as asked for.
#[derive(Clone, Copy, Debug)]
pub enum BlendSize {
    /// A rolling ball of this radius, whatever the section between its contacts.
    Ball(f64),
    /// A round of this chord.
    Chord(f64),
    /// The setbacks of a chamfer or conic.
    Setbacks {
        /// The setbacks.
        size: ChamferSize,
        /// The face the first runs along (`None`: the blend edge use's).
        along: Option<FaceId>,
    },
}

/// How the contact lines of a blend lie off its edge.
#[derive(Clone, Copy)]
enum Size {
    /// Where the ball of this radius touches the faces.
    Ball(f64),
    /// This far from the edge along each face.
    Setbacks([f64; 2]),
}

impl Blended {
    /// Edge `e` blended by `size`; `None` for an edge that is not between two faces, or
    /// that no blend is made on (two faces that meet smoothly).
    fn of(k: &Kernel, b: &mut Brep, e: EdgeId, size: BlendSize) -> Result<Option<Self>> {
        let faces = edge::faces(b, e, None)?;
        let &[f, g] = faces.as_slice() else {
            return Ok(None);
        };
        if edge::blend_edgeuse(k, b, e)?.is_none() {
            return Ok(None);
        }
        let wedge = wedge_at_middle(k, b, e)?;
        let size = match size {
            BlendSize::Ball(r) => Size::Ball(r),
            BlendSize::Chord(c)
            | BlendSize::Setbacks {
                size: ChamferSize::Chord(c),
                ..
            } => on_chord(c, wedge),
            BlendSize::Setbacks {
                size: ChamferSize::Distances(d),
                along,
            } => Self::along(k, b, e, g, along, d)?,
            BlendSize::Setbacks {
                size: ChamferSize::DistanceAngle { distance, angle },
                along,
            } => {
                let across = distance * det::sin(angle) / det::sin(wedge - angle);
                Self::along(k, b, e, g, along, [distance, across])?
            }
        };
        Ok(Some(Self {
            edge: e,
            faces: [f, g],
            wedge,
            size,
        }))
    }

    /// The setbacks `[a, z]` of edge `e` in the order of its faces, of which `g` is the second:
    /// `a` runs along the face `along`, or along the blend edge use's where that is `None`.
    fn along(
        k: &Kernel,
        b: &mut Brep,
        e: EdgeId,
        g: FaceId,
        along: Option<FaceId>,
        [a, z]: [f64; 2],
    ) -> Result<Size> {
        let first = match along {
            Some(x) => Some(x),
            None => match edge::blend_edgeuse(k, b, e)? {
                Some(eu) => eu1::face(b, eu)?,
                None => None,
            },
        };
        Ok(Size::Setbacks(if first == Some(g) {
            [z, a]
        } else {
            [a, z]
        }))
    }

    /// How far off the edge the contact lines lie on its two faces, where those are flat.
    fn setbacks(&self) -> [f64; 2] {
        match self.size {
            Size::Ball(r) => [r * det::tan(0.5 * self.wedge); 2],
            Size::Setbacks(s) => s,
        }
    }
}

/// The two equal setbacks of a chord `c` across the wedge.
fn on_chord(c: f64, wedge: f64) -> Size {
    Size::Setbacks([0.5 * c / det::cos(0.5 * wedge); 2])
}

/// The outward unit normal of face `f` at its surface's point nearest `p`.
fn outward_at(k: &Kernel, b: &Brep, f: FaceId, p: Point3) -> Result<Option<Vec3>> {
    let (Some(surface), Some(natural)) = (face2::surface(b, f)?, outward_is_natural(b, f)) else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let foot = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(None);
    }
    let n = surface.evaluate_normal(k, foot.result_uv, Side::Left, Side::Left)?;
    Ok(Some(if natural { n } else { -n }))
}

/// How far the contact line of `blend` on face `f` of it runs past the corner `p` of `f`, measured
/// in `f` (below 0: how far short of it), where one of its two faces is curved. The ball that
/// touches `f` at `p` has its centre the radius off `f` there, on the side the round fills; how
/// much nearer than the radius that centre is to `other` is how far the contact is past `p`,
/// foreshortened by the angle between the two faces.
fn past_on_curved(
    k: &Kernel,
    b: &mut Brep,
    blend: &Blended,
    [f, other]: [FaceId; 2],
    setback: f64,
    p: Point3,
) -> Result<Option<f64>> {
    let Size::Ball(radius) = blend.size else {
        let near = closest_point(k, b, blend.edge, p)?;
        return Ok(near.map(|near| setback - near.distance));
    };
    let Some(n) = outward_at(k, b, f, p)? else {
        return Ok(None);
    };
    let concave = is_concave_edge(k, b, blend.edge)?;
    let centre = p + n * if concave { radius } else { -radius };
    let Some(m) = outward_at(k, b, other, centre)? else {
        return Ok(None);
    };
    let lean = n.cross(m).length();
    let past = radius - distance_to_surface(k, b, other, centre)?;
    Ok((lean > 0.0).then(|| past / lean))
}

/// What a face's corners are held against.
struct Corners {
    /// A point of the face and its unit normal, where it is flat.
    plane: Option<(Point3, Vec3)>,
    at: Vec<(VertexId, Point3)>,
}

impl Corners {
    fn of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Self> {
        let mut at = Vec::new();
        for v in face4::vertices(b, f, None, false, None)? {
            at.push((v, vertex::point(b, v)?));
        }
        let plane = match face2::surface(b, f)? {
            Some(s) if matches!(s.kind(), SurfaceKind::Plane(_)) => {
                let uv = s.natural_uv_domain_with_nurb(k)?.mid();
                let normal = s.evaluate_normal(k, uv, Side::Left, Side::Left)?;
                Some((s.evaluate_point(k, uv)?, normal))
            }
            _ => None,
        };
        Ok(Self { plane, at })
    }
}

/// What [`told_apart`] finds.
pub struct ToldApart {
    tol: f64,
    /// The shortest of the pieces.
    shortest: f64,
}

/// The longest piece past a corner of `b` that is none: the body's tolerance, or the kernel's own,
/// that a body made here has, where that is finer (a STEP file can state one of a hundredth of a
/// millimetre for a body far closer than that).
pub fn no_piece(k: &Kernel, b: &Brep) -> f64 {
    b.tolerance().min(k.tolerances.zone_tol_3d)
}

/// The tolerance at which every piece by which a contact line of a blend of `edges` runs past a
/// corner of the face it lies on is told apart from none; `None` where the body's own does it.
/// `sizes` are the blend's, one for each edge; `None` is a round of varying radius, whose contact
/// lines run at a distance of their own at each corner and are not read.
///
/// Such a piece is as long as the line runs past the corner, `past`, and a round rises off the face
/// over it by `r - sqrt(r^2 - past^2)`. Each is either within the tolerance (the piece's length:
/// within the kernel's own, that a body made here has) or far enough past it for every step.
pub fn told_apart(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    sizes: &[Option<BlendSize>],
) -> Result<Option<ToldApart>> {
    let own = b.tolerance();
    let none = no_piece(k, b);
    let mut finest = ToldApart {
        tol: own,
        shortest: f64::INFINITY,
    };
    let mut corners: BTreeMap<FaceId, Corners> = BTreeMap::new();
    for (&e, &size) in edges.iter().zip(sizes) {
        let Some(size) = size else {
            continue;
        };
        let Some(blend) = Blended::of(k, b, e, size)? else {
            continue;
        };
        let [f, g] = blend.faces;
        for x in [f, g] {
            if let Entry::Vacant(unread) = corners.entry(x) {
                unread.insert(Corners::of(k, b, x)?);
            }
        }
        let (Some(on_f), Some(on_g)) = (corners.get(&f), corners.get(&g)) else {
            continue;
        };
        let [s, t] = blend.setbacks();
        let across = det::sin(blend.wedge);
        // a corner of a curved face further off the edge than twice the setback is not measured
        let mut near = None;
        if on_f.plane.is_none() || on_g.plane.is_none() {
            near = calculate_tight_bounding_box(k, b, e)?;
            if let Some(near) = near.as_mut() {
                near.expand_absolute(2.0 * s.max(t));
            }
        }
        for (faces, here, beyond, setback) in [([f, g], on_f, on_g, s), ([g, f], on_g, on_f, t)] {
            for &(v, p) in &here.at {
                let past = if let (Some(_), Some((at, normal))) = (here.plane, beyond.plane) {
                    // the corner's distance from the edge's line, in its own face
                    Some(setback - (p - at).dot(normal).abs() / across)
                } else if near.is_some_and(|near| near.contains_point(p, 0.0)) {
                    past_on_curved(k, b, &blend, faces, setback, p)?
                } else {
                    None
                };
                let Some(past) = past.filter(|&d| d > none) else {
                    continue;
                };
                let mut tol = own.min(past / PIECE);
                if let Size::Ball(r) = blend.size {
                    let rise = r - det::sqrt((r - past) * (r + past));
                    if rise > tol {
                        tol = tol.min(rise / ON_FACE);
                    }
                }
                // a corner of both faces lies on the edge itself
                if tol < own && !beyond.at.iter().any(|&(w, _)| w == v) {
                    finest.tol = finest.tol.min(tol);
                    finest.shortest = finest.shortest.min(past);
                }
            }
        }
    }
    Ok((finest.tol < own).then_some(finest))
}

/// How far edge `e` of `b` lies from the image of `trim` on its face `f` at most, where `f` is flat and
/// both run straight between two points at an even pace: the way from one to the other changes
/// evenly too, so it is longest at an end. `None` for every other.
fn straight_off_plane(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    f: FaceId,
    trim: &Curve,
) -> Result<Option<f64>> {
    let two_points = |c: &Curve| -> Result<bool> {
        Ok(match c.kind() {
            CurveKind::Line(_) => true,
            CurveKind::BSpline(s) if s.degree()? == 1 => {
                matches!(s.control_points()?, [p, q] if p.w == q.w)
            }
            _ => false,
        })
    };
    let (Some(surface), Some(curve)) = (face2::surface(b, f)?, edge::curve(b, e)?) else {
        return Ok(None);
    };
    if !(matches!(surface.kind(), SurfaceKind::Plane(_)) && two_points(curve)? && two_points(trim)?)
    {
        return Ok(None);
    }
    let ivl = edge::interval(b, e)?;
    let mut most: f64 = 0.0;
    for t in [ivl.min(), ivl.max()] {
        let uv = trim.evaluate_point(k, t)?;
        let on_face = surface.evaluate_point(k, Point2::new(uv.x, uv.y))?;
        most = most.max(on_face.distance(curve.evaluate_point(k, t)?));
    }
    Ok(Some(most))
}

/// The tolerance edge `e` of `b` needs at least, but no less than `finer`: a proved bound over the
/// whole edge on how far it lies from each of its faces and from its trims on them. Its own where
/// that is no more than `finer` already, or where a bound is not found or passes it. Any bound up to
/// [`ENOUGH`] times `finer` does.
fn off_faces(k: &Kernel, b: &Brep, e: EdgeId, finer: f64) -> Result<f64> {
    let own = edge::tolerance(b, e)?;
    let mut most = finer;
    if own <= finer {
        return Ok(own);
    }
    let (enough, fit) = ((ENOUGH * finer).min(own), FIT * finer);
    for &eu in &b.edge(e)?.edgeuses {
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
            let bound = edge_face_gap_bound(k, b, e, f, fit, [enough, own])?;
            most = most.max(bound.unwrap_or(own));
            continue;
        };
        // (a line is bounded by its B-spline form, which it is evaluated from but for rounding)
        let spline = match trim.kind() {
            CurveKind::Line(line) => Some(Curve::from(line.base_with_nurb()?.into_owned())),
            _ => None,
        };
        let trim = spline.as_ref().unwrap_or(trim);
        let bound = match straight_off_plane(k, b, e, f, trim)? {
            Some(gap) => Some(gap),
            // the trim's points lie on the face, so this bounds the way to the face too
            None => trim_deviation_bound(k, b, eu, trim, fit, [enough, own], None)?,
        };
        most = most.max(bound.unwrap_or(own));
    }
    Ok(most.min(own))
}

/// How far each vertex that edge `e` of `b` ends at lies from the end of its curve there.
fn off_ends(k: &Kernel, b: &Brep, e: EdgeId) -> Result<[Option<(VertexId, f64)>; 2]> {
    let mut off = [None; 2];
    if let Some(curve) = edge::curve(b, e)? {
        let ivl = edge::interval(b, e)?;
        let (start, end) = edge::start_end_vertices(b, e)?;
        for (off, (v, t)) in off.iter_mut().zip([(start, ivl.min()), (end, ivl.max())]) {
            if let Some(v) = v {
                *off = Some((
                    v,
                    vertex::point(b, v)?.distance(curve.evaluate_point(k, t)?),
                ));
            }
        }
    }
    Ok(off)
}

/// How far the vertex of `b` that lies farthest off the end of an edge it is on does so.
///
/// # Errors
/// Those of the curves.
pub fn loosest_vertex(k: &Kernel, b: &Brep) -> Result<f64> {
    let mut most: f64 = 0.0;
    for e in brep1::edges(b, None)? {
        for (_, off) in off_ends(k, b, e)?.into_iter().flatten() {
            most = most.max(off);
        }
    }
    Ok(most)
}

impl WorkedFiner {
    /// `b` set to the tolerance that a blend of `edges` is worked at where one of its contact lines
    /// runs past a corner by little more than the body's tolerance; `None`, nothing changed, for
    /// every other.
    ///
    /// # Errors
    /// Those of the measures.
    pub fn on(
        k: &Kernel,
        b: &mut Brep,
        edges: &[EdgeId],
        sizes: &[Option<BlendSize>],
    ) -> Result<Option<Self>> {
        let Some(ToldApart {
            tol: finer,
            shortest,
        }) = told_apart(k, b, edges, sizes)?
        else {
            return Ok(None);
        };
        let mut was = Self {
            body: b.tolerance(),
            most: no_piece(k, b).max(0.25 * shortest),
            faces: BTreeMap::new(),
            edges: BTreeMap::new(),
            vertices: BTreeMap::new(),
        };
        // how far each edge lies from its faces, and each vertex from its edges
        let mut off = BTreeMap::new();
        for e in brep1::edges(b, None)? {
            was.edges.insert(e, edge::tolerance(b, e)?);
            let most = off_faces(k, b, e, finer)?;
            for (v, gap) in off_ends(k, b, e)?.into_iter().flatten() {
                let known: &mut f64 = off.entry(v).or_insert(finer);
                *known = known.max(gap).max(most);
            }
            let own = &mut b.edge_mut(e)?.tolerance;
            *own = own.min(most);
        }
        for v in brep1::vertices(b, None)? {
            let own = &mut b.vertex_mut(v)?.tolerance;
            was.vertices.insert(v, *own);
            *own = own.min(off.get(&v).copied().unwrap_or(finer));
        }
        for f in brep1::faces(b, None)? {
            let own = &mut b.face_mut(f)?.tolerance;
            was.faces.insert(f, *own);
            *own = own.min(finer);
        }
        b.set_tolerance(finer);
        Ok(Some(was))
    }

    /// The body's tolerances put back on `b`: each face, edge and vertex it came with gets the one
    /// it had, a new one at least the body's. A `blended` body whose tolerance is as long as an edge
    /// the blend made (a STEP file can state one that long) is no closed solid by it, and keeps
    /// none above a quarter of that edge's length but where it lies that far off.
    ///
    /// # Errors
    /// Those of the body's lists.
    pub fn put_back(self, b: &mut Brep, blended: bool) -> Result<()> {
        let most = if blended { self.most } else { f64::INFINITY };
        let body = self.body.min(most);
        b.set_tolerance(body);
        for f in brep1::faces(b, None)? {
            let own = &mut b.face_mut(f)?.tolerance;
            *own = own.max(self.faces.get(&f).map_or(body, |t| t.min(most)));
        }
        for e in brep1::edges(b, None)? {
            let own = &mut b.edge_mut(e)?.tolerance;
            *own = own.max(self.edges.get(&e).map_or(body, |t| t.min(most)));
        }
        for v in brep1::vertices(b, None)? {
            let own = &mut b.vertex_mut(v)?.tolerance;
            *own = own.max(self.vertices.get(&v).map_or(body, |t| t.min(most)));
        }
        Ok(())
    }
}
