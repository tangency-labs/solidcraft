//! The room a round's band has along a straight edge between two planar faces: at a station
//! of the edge, the largest radius whose band (the strip a round of that radius takes off
//! each face, from the edge to its contact line) stays inside both trimmed faces, and the room
//! at the edge's ends. A taper (a variable radius following the room) is built on it, and a
//! variable round whose radius is larger than the room at a station is refused there.
//!
//! Not upstream: SolidCraft's `blend_variable.rs` (`EdgeSetup::{band_fits, room, end_room}`,
//! `extension_fits`, and the refusals of its `taper`), made the kernel's and certified.
//!
//! | Rust | SolidCraft |
//! |------|-----------|
//! | [`band_room`], [`BandRoom`] | `taper`'s `end_room` at both ends, `room` at its stations, and its refusals |
//! | [`law_fits_band`] | `taper`'s "the room runs out inside the edge", for any radius law |
//! | `EdgeBand::room_at` (private) | `EdgeSetup::room` (`band_fits`, `extension_fits`) |
//! | `EdgeBand::end` (private) | `EdgeSetup::end_room` |
//!
//! A round of radius `r` between faces whose in-face directions away from the edge make the
//! angle `phi` touches each face at `r / tan(phi / 2)` from the edge. At a station `p` of the
//! edge, face `i` has room `s_i` along its direction `t_i` (square to the edge, into the face)
//! up to the first point where its boundary, other than the edge, meets the line `p + s t_i`:
//! the section plane through `p` square to the edge meets each boundary edge there. The room
//! as a radius is `min_i s_i tan(phi / 2)`.
//!
//! Certified: every room is an interval [`Room`] that holds the exact room of the faces as
//! their data give them (straight edges between their vertices, curves by their control
//! points), the rounding of every step bounded (Higham's `gamma_k`). A straight boundary edge
//! meets the section exactly; a curved one is bounded by its control polygon's hull (a
//! rational B-spline with positive weights lies in it), which gives the room's lower end only.
//! A station where a boundary may meet the section behind or at the edge, within the bounds,
//! has lower end 0. An end of the edge is square, closes to a point, or leans as its side's
//! far end lies within, before or past the plane square to the edge at the end vertex, by the
//! edges' tolerance, proved ([`Bounded::at_most`]); where the bounds do not decide it the end
//! is [`EndRoom::Undecided`]. Deviations from SolidCraft: chamfer clearance subdivides a
//! setback span at most eight times before refusing an unresolved intersection. A curved side at an end is not
//! taken as closing to a point (its lean is not measured); the faces are the kernel's, not
//! chorded polylines. No recursion.

use crate::blend::fillet_executive::{FilletLaw, FitKind, FitSize};
use crate::blend::round_room::{refused, RoundRefusal};
use crate::curve::curve::{Curve, CurveKind};
use crate::geom::certified::{unit, unit_error, unit_error_of, Bounded, Verdict};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::math::{Point2, Point3, Vec2, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Surface as Net;
use crate::query::api_queries::{edge_bounding_box, face_bounding_box};
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::plane::Plane;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as brep;
use crate::topology::brep::planar_section::create_plane_from_bbox;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, face, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Result, SolidError};

const OP: &str = "blend::band_room";

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// A room as a radius, certified: every radius at most `lower` has its band inside both
/// faces, and no radius above `upper` has (`upper` is infinite where no boundary is proved to
/// meet the band's line).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    /// The radius every band up to which is proved to fit.
    pub lower: f64,
    /// The radius past which no band fits.
    pub upper: f64,
}

/// The room at an end of the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EndRoom {
    /// Both faces' sides at the end are straight and square to the edge: the room their
    /// reach along the faces gives.
    Square(Room),
    /// A face's side runs back along the edge: the face closes to a point, no room.
    ClosesToPoint,
    /// The bounds do not decide whether a side is square to the edge.
    Undecided,
}

/// The room along a straight edge between planes ([`band_room`]).
#[derive(Debug, Clone, PartialEq)]
pub struct BandRoom {
    /// The edge's start vertex, where the stations start.
    pub start: VertexId,
    /// Its end vertex.
    pub end: VertexId,
    /// The room at the start.
    pub at_start: EndRoom,
    /// The room at the end.
    pub at_end: EndRoom,
    /// The room at each station asked (in order).
    pub stations: Vec<Room>,
}

/// An end of the edge, as [`EdgeBand::end`] finds it.
enum End {
    Room(EndRoom),
    /// A side leans away from the edge (its far end's lean past the square plane), or is
    /// not straight (`None`).
    Leans(Option<f64>),
}

/// A bounded value: `value` within `bound` of exact.
#[derive(Clone, Copy)]
struct B {
    value: f64,
    bound: f64,
}

impl B {
    fn lo(self) -> f64 {
        self.value - self.bound
    }
    fn hi(self) -> f64 {
        self.value + self.bound
    }
}

/// `a . t` for a computed `a` whose components are each within `ea` of exact and a unit `t`
/// whose components are within `et`: the inputs move it by at most
/// `3 (ea (1 + et) + |a|_max et)`, its rounding by `gamma_3` of its terms; the bound itself
/// is rounded up by `gamma_8`.
fn dot_b(a: Vec3, ea: f64, t: Vec3, et: f64) -> B {
    let value = a.dot(t);
    let terms = (a.x * t.x).abs() + (a.y * t.y).abs() + (a.z * t.z).abs();
    let amax = a.x.abs().max(a.y.abs()).max(a.z.abs()) + ea;
    let bound = (3.0 * (ea * (1.0 + et) + amax * et) + gamma(3) * terms) * (1.0 + gamma(8));
    B { value, bound }
}

/// The largest absolute component of `p`.
fn max_abs(p: Point3) -> f64 {
    p.x.abs().max(p.y.abs()).max(p.z.abs())
}

/// The B-spline form of a curve kind built on one (a line, a conic, a B-spline), `None` for
/// the others.
fn b_spline_of(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(c) => Some(c),
        CurveKind::Line(c) => Some(c.base()),
        CurveKind::Ellipse(c) => Some(c.base()),
        CurveKind::Hyperbola(c) => Some(&c.base),
        CurveKind::Parabola(c) => Some(c.base()),
        _ => None,
    }
}

/// Whether the edge `x` of `b` is straight: a line, or a curve whose control points all lie
/// on the line through its vertices within the rounding of measuring it (as
/// [`crate::surface::implicit::lies_on`] judges a support), so that it is the segment between
/// them.
fn straight(b: &Brep, x: EdgeId) -> Result<bool> {
    let Some(curve) = b.edge(x)?.curve.as_ref() else {
        return Ok(false);
    };
    if matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(true);
    }
    let Some(base) = b_spline_of(curve) else {
        return Ok(false);
    };
    let (Some(va), Some(vb)) = edge::start_end_vertices(b, x)? else {
        return Ok(false);
    };
    let (pa, pb) = (b.vertex(va)?.point, b.vertex(vb)?.point);
    let Some(d) = unit(pb - pa) else {
        return Ok(false);
    };
    let ed = unit_error_of(gamma(1) * max_abs(pa).max(max_abs(pb)), (pb - pa).length());
    for cp in base.control_points()? {
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        if !(w > 0.0 && w.is_finite()) || cp.z == NOZ {
            return Ok(false);
        }
        let q = Point3::new(cp.x / w, cp.y / w, cp.z / w);
        let a = q - pa;
        // |a x d| with a's components within gamma_2 of exact and d's within ed: each
        // component moves by 2 (|a| ed + ea) and rounds by gamma_2 of its terms
        let ea = gamma(2) * (max_abs(q) + max_abs(pa));
        let off = a.cross(d).length();
        let bound =
            (4.0 * (ea + (max_abs(a) + ea) * ed) + 2.0 * gamma(2) * max_abs(a) + gamma(5) * off)
                * (1.0 + gamma(8));
        if off > bound {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The normal of the planar surface of face `f`: a plane's, or the normal of the plane a
/// B-spline surface is proved to lie on ([`lies_on`], its candidate from the surface's
/// `IsPlanar`); `None` for a face not proved planar.
pub(crate) fn plane_normal(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Vec3>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(Some(p.is_planar().1)),
        SurfaceKind::BSpline(form) => {
            let planar = surface.is_planar(k, f64::INFINITY)?;
            let Some(normal) = unit(planar.normal) else {
                return Ok(None);
            };
            let plane = Implicit::Plane {
                origin: planar.point,
                normal,
            };
            Ok(lies_on(form, &plane)?.then_some(normal))
        }
        _ => Ok(None),
    }
}

/// One face of the edge: its in-face unit direction square to the edge, into the face, and
/// the boundary edges other than the edge.
struct Side {
    t: Vec3,
    others: Vec<EdgeId>,
}

/// A straight edge between two planar faces, as the band's room reads it.
struct EdgeBand {
    edge: EdgeId,
    v: [VertexId; 2],
    p0: Point3,
    p1: Point3,
    /// The unit direction from the start to the end, and the error of its components.
    d: Vec3,
    /// The error of each component of `d` and of each face's `t`.
    ed: f64,
    et: f64,
    sides: [Side; 2],
    /// `tan(phi / 2)` bounded below and above.
    tan_half: [f64; 2],
    /// The edge's tolerance.
    tol: f64,
}

/// The in-face direction of face `f` of edge `e`: `n x d` (`n` its plane's normal) signed to
/// point into the face as the edge use's binormal does there.
fn into_face(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: FaceId,
    d: Vec3,
    ed: f64,
) -> Result<(Vec3, f64)> {
    let normal =
        plane_normal(k, b, f)?.ok_or_else(|| unsupported("a face of the edge is not planar"))?;
    let n = unit(normal).ok_or_else(|| unsupported("a face's plane has no normal"))?;
    let c = n.cross(d);
    let en = unit_error();
    // each component of the cross: two products of unit components within en and ed, and
    // their difference: 2 (en + ed + en ed) moved, gamma_2 rounded (terms at most 2)
    let ec = 2.0 * (en + ed + en * ed) + 2.0 * gamma(2);
    let len = c.length();
    let t = unit(c).ok_or_else(|| unsupported("a face's plane holds no square to the edge"))?;
    let et = unit_error_of(ec, len);
    let mut eu = None;
    for u in edge::edgeuses(b, e, None, None)? {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if face == Some(f) {
            eu = Some(u);
            break;
        }
    }
    let eu = eu.ok_or_else(|| unsupported("a face of the edge has no edge use of it"))?;
    let mid = b.edge(e)?.interval.evaluate(0.5);
    let into = evaluate_binormal(k, b, eu, mid, false, &BinormalOptions::default())?.binormal;
    // the binormal is a unit vector in the face's plane square to the edge: +-t, far from 0
    let along = into.dot(t);
    if along > 0.5 {
        Ok((t, et))
    } else if along < -0.5 {
        Ok((t * -1.0, et))
    } else {
        Err(SolidError::port_invariant(
            OP,
            "the edge use's binormal is not square to the edge in its face",
        ))
    }
}

impl EdgeBand {
    /// The edge `e`; `None` for an edge that is not straight, or not between two planar faces.
    fn of(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<Self>> {
        if !straight(b, e)? {
            return Ok(None);
        }
        let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
            return Err(unsupported("the edge has no two vertices"));
        };
        let (p0, p1) = (b.vertex(v0)?.point, b.vertex(v1)?.point);
        let d = unit(p1 - p0).ok_or_else(|| unsupported("the edge has no length"))?;
        // the difference rounds once per component before it is made unit
        let len = (p1 - p0).length();
        let ed = unit_error_of(gamma(1) * max_abs(p0).max(max_abs(p1)), len);
        let faces = edge::faces(b, e, None)?;
        let [f0, f1] = faces[..] else {
            return Ok(None);
        };
        for f in [f0, f1] {
            if plane_normal(k, b, f)?.is_none() {
                return Ok(None);
            }
        }
        let mut sides = Vec::new();
        for f in [f0, f1] {
            let edges = face::p4::edges(b, f, None, false, None)?;
            if edges.iter().filter(|&&x| x == e).count() != 1 {
                return Err(unsupported("the edge bounds a face twice"));
            }
            let (t, et) = into_face(k, b, e, f, d, ed)?;
            sides.push((
                Side {
                    t,
                    others: edges.into_iter().filter(|&x| x != e).collect(),
                },
                et,
            ));
        }
        let (Some((s1, et1)), Some((s0, et0))) = (sides.pop(), sides.pop()) else {
            return Err(SolidError::port_invariant(OP, "two sides were made"));
        };
        let et = et0.max(et1);
        // cos phi = t0 . t1, within 2 (2 et + et^2) + gamma_3 (unit vectors)
        let c = s0.t.dot(s1.t);
        let ec = 2.0 * (2.0 * et + et * et) + gamma(3);
        if !(c - ec > -1.0 && c + ec < 1.0) {
            return Err(unsupported("the faces at the edge are tangent"));
        }
        // tan(phi / 2) = sqrt((1 - c) / (1 + c)), falling with c; the quotient and root
        // round three times
        let tan = |c: f64| ((1.0 - c) / (1.0 + c)).sqrt();
        let tan_half = [
            tan((c + ec).min(1.0)) * (1.0 - gamma(4)),
            tan((c - ec).max(-1.0)) * (1.0 + gamma(4)),
        ];
        let tol = b.edge(e)?.tolerance;
        Ok(Some(Self {
            edge: e,
            v: [v0, v1],
            p0,
            p1,
            d,
            ed,
            et,
            sides: [s0, s1],
            tan_half,
            tol,
        }))
    }

    /// The station at `u` (0 at the start, 1 at the end) and the error of its components.
    fn station(&self, u: f64) -> (Point3, f64) {
        let p = self.p0 + (self.p1 - self.p0) * u;
        (p, gamma(6) * (max_abs(self.p0) + max_abs(self.p1)))
    }

    /// The room along `side`'s direction from the station `p` (components within `ep`),
    /// before any boundary edge but this one meets the section: `[lower, upper]` as distances
    /// along the face.
    fn reach(&self, b: &Brep, side: &Side, p: Point3, ep: f64) -> Result<[f64; 2]> {
        let (mut lower, mut upper) = (f64::INFINITY, f64::INFINITY);
        // a point's place: its height over the section plane, its reach along the face
        let place = |q: Point3| {
            let ea = ep + gamma(1) * (max_abs(q) + max_abs(p));
            (
                dot_b(q - p, ea, self.d, self.ed),
                dot_b(q - p, ea, side.t, self.et),
            )
        };
        for &x in &side.others {
            let edge = b.edge(x)?;
            if straight(b, x)? {
                let (Some(va), Some(vb)) = edge::start_end_vertices(b, x)? else {
                    return Err(unsupported("a boundary edge has no two vertices"));
                };
                let ((ha, sa), (hb, sb)) = (place(b.vertex(va)?.point), place(b.vertex(vb)?.point));
                if (ha.lo() > 0.0 && hb.lo() > 0.0) || (ha.hi() < 0.0 && hb.hi() < 0.0) {
                    continue; // wholly on one side of the section
                }
                let proper = (ha.lo() > 0.0 && hb.hi() < 0.0) || (ha.hi() < 0.0 && hb.lo() > 0.0);
                if !proper {
                    // an end on the section within the bounds: it may meet it anywhere
                    // between its ends
                    lower = lower.min(sa.lo().min(sb.lo()).max(0.0));
                    continue;
                }
                // the crossing's fraction from a, lam = ha / (ha - hb), over the corners of
                // the heights' bounds (it is monotone in each), padded by its rounding
                let mut lam = [f64::INFINITY, f64::NEG_INFINITY];
                for h0 in [ha.lo(), ha.hi()] {
                    for h1 in [hb.lo(), hb.hi()] {
                        let l = h0 / (h0 - h1);
                        lam = [lam[0].min(l), lam[1].max(l)];
                    }
                }
                let lam = [(lam[0] - gamma(3)).max(0.0), (lam[1] + gamma(3)).min(1.0)];
                // the crossing's reach (1 - lam) sa + lam sb, linear in lam
                let pad = gamma(4) * (sa.value.abs() + sb.value.abs() + sa.bound + sb.bound);
                let at = |l: f64, a: f64, c: f64| (1.0 - l) * a + l * c;
                let lo = at(lam[0], sa.lo(), sb.lo()).min(at(lam[1], sa.lo(), sb.lo())) - pad;
                let hi = at(lam[0], sa.hi(), sb.hi()).max(at(lam[1], sa.hi(), sb.hi())) + pad;
                if hi <= 0.0 {
                    continue; // behind the edge
                }
                lower = lower.min(lo.max(0.0));
                if lo > 0.0 {
                    upper = upper.min(hi);
                }
            } else {
                // An edge with no hull to bound it by proves no room here, but the edges after
                // it still bound the room from above (#35677).
                let Some(base) = edge.curve.as_ref().and_then(b_spline_of) else {
                    // no control points to bound it by
                    lower = 0.0;
                    continue;
                };
                let (mut above, mut below, mut least, mut behind) =
                    (true, true, f64::INFINITY, true);
                let mut hull = true;
                for cp in base.control_points()? {
                    let w = if cp.w == NOW { 1.0 } else { cp.w };
                    if !(w > 0.0 && w.is_finite()) || cp.z == NOZ {
                        // a weight that makes no hull
                        hull = false;
                        break;
                    }
                    // the point divided out: one rounding per component
                    let q = Point3::new(cp.x / w, cp.y / w, cp.z / w);
                    let ea = ep + gamma(2) * (max_abs(q) + max_abs(p));
                    let (h, s) = (
                        dot_b(q - p, ea, self.d, self.ed),
                        dot_b(q - p, ea, side.t, self.et),
                    );
                    above &= h.lo() > 0.0;
                    below &= h.hi() < 0.0;
                    behind &= s.hi() <= 0.0;
                    least = least.min(s.lo());
                }
                if !hull {
                    lower = 0.0;
                    continue;
                }
                if above || below || behind {
                    continue;
                }
                lower = lower.min(least.max(0.0));
            }
        }
        Ok([lower, upper])
    }

    /// The room at the station `u` strictly inside the edge.
    fn room_at(&self, b: &Brep, u: f64) -> Result<Room> {
        let (p, ep) = self.station(u);
        let mut room = Room {
            lower: f64::INFINITY,
            upper: f64::INFINITY,
        };
        for side in &self.sides {
            let [lo, hi] = self.reach(b, side, p, ep)?;
            room.lower = room.lower.min(lo * self.tan_half[0] * (1.0 - gamma(1)));
            room.upper = room.upper.min(hi * self.tan_half[1] * (1.0 + gamma(1)));
        }
        Ok(room)
    }

    /// The room at end `which` (0 the start, 1 the end).
    fn end(&self, b: &Brep, which: usize) -> Result<End> {
        let (v, out) = if which == 0 {
            (self.v[0], self.d * -1.0)
        } else {
            (self.v[1], self.d)
        };
        let pv = b.vertex(v)?.point;
        let mut room = Room {
            lower: f64::INFINITY,
            upper: f64::INFINITY,
        };
        let mut undecided = false;
        for side in &self.sides {
            let mut at_v = Vec::new();
            for &x in &side.others {
                let (s, t) = edge::start_end_vertices(b, x)?;
                if s == Some(v) {
                    at_v.push((x, t));
                } else if t == Some(v) {
                    at_v.push((x, s));
                }
            }
            let [(x, Some(far))] = at_v[..] else {
                return Ok(End::Leans(None));
            };
            if !straight(b, x)? {
                return Ok(End::Leans(None));
            }
            let q = b.vertex(far)?.point;
            let ea = gamma(1) * (max_abs(q) + max_abs(pv));
            let lean = dot_b(q - pv, ea, out, self.ed);
            let tol = self.tol.max(b.edge(x)?.tolerance);
            match (Bounded {
                value: lean.value.abs(),
                bound: lean.bound,
            })
            .at_most(tol)
            {
                Verdict::Yes => {
                    let reach = dot_b(q - pv, ea, side.t, self.et);
                    room.lower = room
                        .lower
                        .min(reach.lo().max(0.0) * self.tan_half[0] * (1.0 - gamma(1)));
                    room.upper = room
                        .upper
                        .min(reach.hi() * self.tan_half[1] * (1.0 + gamma(1)));
                }
                Verdict::No if lean.value < 0.0 => return Ok(End::Room(EndRoom::ClosesToPoint)),
                Verdict::No => return Ok(End::Leans(Some(lean.value))),
                Verdict::Undecided => undecided = true,
            }
        }
        Ok(End::Room(if undecided {
            EndRoom::Undecided
        } else {
            EndRoom::Square(room)
        }))
    }
}

/// Exact cutting plane of a one-span chamfer whose two setbacks vary in the same proportion.
/// The two straight rails are then coplanar: their start chord is parallel to their end chord.
/// The plane is directed towards the edge being removed and bounded to cover the body.
///
/// The subset is a straight, convex edge with square, three-face ends. Faces and edges whose
/// bounds overlap the chamfer cut region must be planar and straight, respectively. All vertices
/// except the chosen edge's endpoints must be strictly on the kept side.
///
/// # Errors
/// [`SolidError::Unsupported`] if the geometric preconditions do not hold; invalid input for
/// non-finite picks or nonpositive distances; the errors of the inquiries and plane construction.
pub fn planar_chamfer_cutter(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    start: Point3,
    facing: Vec3,
    flip: bool,
    setbacks: [[f64; 2]; 2],
) -> Result<Surface> {
    let [[a, b0], [c, d]] = setbacks;
    if !setbacks.iter().flatten().all(|v| v.is_finite() && *v > 0.0)
        || ![start.x, start.y, start.z].iter().all(|x| x.is_finite())
        || ![facing.x, facing.y, facing.z].iter().all(|x| x.is_finite())
    {
        return Err(SolidError::invalid_input(
            OP,
            "invalid chamfer point or setback",
        ));
    }
    if !proportional_setbacks([a, b0], [c, d]) {
        return Err(unsupported(
            "the two setbacks must vary in the same proportion",
        ));
    }
    let (band, p, q, t, u) = chamfer_frame(k, b, edge, start, facing, flip)?;
    let (bbox, p0, normal) = chamfer_plane_bounds(k, b, &band, p, q, t, u, setbacks)?;
    create_plane_from_bbox(k, &bbox, p0, normal, b.tolerance())?
        .ok_or_else(|| unsupported("the chamfer's plane does not cross the body"))
}

/// Whether two setback chords on the same pair of supporting planes are parallel.
pub fn proportional_setbacks([a, b]: [f64; 2], [c, d]: [f64; 2]) -> bool {
    let (ad, bc) = (a * d, b * c);
    ad.is_finite() && bc.is_finite() && (ad - bc).abs() <= gamma(3) * ad.max(bc)
}

/// End stations of a valid profile whose two setbacks are affine in the station.
pub fn linear_chamfer_profile(profile: &[(f64, f64, f64)]) -> Option<[(f64, f64, f64); 2]> {
    let &[first @ (0.0, a, b), .., last @ (1.0, c, d)] = profile else {
        return None;
    };
    let on_line = |t: f64, value: f64, from: f64, to: f64| {
        value > 0.0 && (value - (from + t * (to - from))).abs() <= 1e-12 * from.max(to)
    };
    (profile.len() <= 100
        && profile.windows(2).all(|p| matches!(p, [a, b] if a.0 < b.0))
        && profile
            .iter()
            .all(|&(t, left, right)| on_line(t, left, a, c) && on_line(t, right, b, d)))
    .then_some([first, last])
}

fn chamfer_frame(
    k: &Kernel,
    b: &mut Brep,
    edge: EdgeId,
    start: Point3,
    facing: Vec3,
    flip: bool,
) -> Result<(EdgeBand, Point3, Point3, Vec3, Vec3)> {
    let band = EdgeBand::of(k, b, edge)?
        .ok_or_else(|| unsupported("a variable chamfer needs a straight edge between planes"))?;
    let use0 = edge::blend_edgeuse(k, b, edge)?
        .ok_or_else(|| unsupported("a variable chamfer needs two supporting faces"))?;
    let use1 = eu1::radial(b, use0)?
        .ok_or_else(|| unsupported("a variable chamfer needs two supporting faces"))?;
    let mid = b.edge(edge)?.interval.evaluate(0.5);
    let (f, n) = super::chamfer_side::outward(k, b, use0, mid)?;
    let (_, m) = super::chamfer_side::outward(k, b, use1, mid)?;
    let [side0, side1] = &band.sides;
    let [face0, _] = edge::faces(b, edge, None)?[..] else {
        return Err(unsupported("a variable chamfer needs two supporting faces"));
    };
    let (t, u) = if f == face0 {
        (side0.t, side1.t)
    } else {
        (side1.t, side0.t)
    };
    if !(n.dot(u) < 0.0 && m.dot(t) < 0.0) {
        return Err(unsupported("a variable chamfer needs a convex edge"));
    }
    let (t, u) = if (n.dot(facing) >= m.dot(facing)) == flip {
        (u, t)
    } else {
        (t, u)
    };
    for (i, v) in band.v.into_iter().enumerate() {
        if crate::topology::vertex::edges(b, v, None)?.len() != 3
            || crate::topology::vertex::faces(b, v)?.len() != 3
            || !matches!(band.end(b, i)?, End::Room(EndRoom::Square(_)))
        {
            return Err(unsupported(
                "a variable chamfer needs square, three-face ends",
            ));
        }
    }
    let (p, q) = if start.distance(band.p1) < start.distance(band.p0) {
        (band.p1, band.p0)
    } else {
        (band.p0, band.p1)
    };
    Ok((band, p, q, t, u))
}

fn chamfer_plane_bounds(
    k: &Kernel,
    b: &Brep,
    band: &EdgeBand,
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    [[a, b0], [c, d]]: [[f64; 2]; 2],
) -> Result<(Extent3d, Point3, Vec3)> {
    let p0 = p + a * t;
    let mut normal = (q + c * t - p0).cross(p + b0 * u - p0).unitize()?;
    if normal.dot(p - p0) < 0.0 {
        normal = -normal;
    }
    // Include each dot's rounding bound and the body's positional tolerance in the sign test.
    let tol = b.tolerance();
    let signed = |x: Point3| {
        let ea = gamma(2) * (max_abs(x) + max_abs(p0) + a);
        dot_b(x - p0, ea, normal, unit_error())
    };
    if !(signed(p).lo() > tol && signed(q).lo() > tol && signed(q + d * u).value.abs() <= tol) {
        return Err(unsupported(
            "the setback rails do not define a resolved cut plane",
        ));
    }
    let controls = [Vec3::new(0.0, a, b0), Vec3::new(1.0, c, d)];
    let bbox = chamfer_polyhedral_bounds(k, b, p, q, t, u, &controls, false)?;
    for &f in b.face_list() {
        if matches!(
            b.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            continue;
        }
        let (loose, tight) = chamfer_curved_face_bounds(k, b, f)?;
        let crosses = |bounds: &Extent3d| {
            extent_corners(bounds)
                .iter()
                .any(|point| signed(*point).hi() >= -tol)
        };
        if crosses(&loose) && crosses(&tight) {
            return Err(unsupported(
                "curved face intersects the extended chamfer cut",
            ));
        }
    }
    for &e in b.edge_list() {
        if matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            continue;
        }
        let loose = edge_bounding_box(k, b, e, false)?;
        let tight = edge_bounding_box(k, b, e, true)?;
        let crosses = |bounds: &Extent3d| {
            extent_corners(bounds)
                .iter()
                .any(|point| signed(*point).hi() >= -tol)
        };
        if crosses(&loose) && crosses(&tight) {
            return Err(unsupported(
                "curved edge intersects the extended chamfer cut",
            ));
        }
    }
    let run = q - p;
    let mut limit = 1.0;
    let mut limiting = None;
    for v in brep::vertices(b, None)? {
        let vertex = b.vertex(v)?;
        if band.v.contains(&v) || signed(vertex.point).hi() < -tol.max(vertex.tolerance) {
            continue;
        }
        let station = (vertex.point - p).dot(run) / run.dot(run);
        let depth = signed(p + station * run).lo();
        let scale = if depth > tol {
            (1.0 - (signed(vertex.point).hi() + 2.0 * tol.max(vertex.tolerance)) / depth).max(0.0)
        } else {
            0.0
        };
        if scale < limit {
            limit = scale;
            limiting = Some(v);
        }
    }
    if let Some(v) = limiting {
        return Err(chamfer_clearance(band, crate::EntityRef::Vertex(v), limit));
    }
    Ok((bbox, p0, normal))
}

fn chamfer_clearance(band: &EdgeBand, entity: crate::EntityRef, scale: f64) -> SolidError {
    SolidError::FilletRefused {
        operation: OP,
        code: crate::error::SM_ERR,
        entity: Some(entity),
        reason: None,
        fit: FitSize {
            size: scale,
            edge: Some(band.edge),
            kind: FitKind::Scale,
        },
    }
}

fn chamfer_cut_bounds(p: Point3, q: Point3, t: Vec3, u: Vec3, controls: &[Vec3]) -> Extent3d {
    let run = q - p;
    let mut bounds = Extent3d::new();
    for control in controls {
        let edge = p + control.x * run;
        bounds.add_point(edge);
        bounds.add_point(edge + control.y * t);
        bounds.add_point(edge + control.z * u);
    }
    bounds
}

fn extent_corners(bounds: &Extent3d) -> [Point3; 8] {
    [
        Vec3::new(bounds.min.x, bounds.min.y, bounds.min.z),
        Vec3::new(bounds.min.x, bounds.min.y, bounds.max.z),
        Vec3::new(bounds.min.x, bounds.max.y, bounds.min.z),
        Vec3::new(bounds.min.x, bounds.max.y, bounds.max.z),
        Vec3::new(bounds.max.x, bounds.min.y, bounds.min.z),
        Vec3::new(bounds.max.x, bounds.min.y, bounds.max.z),
        Vec3::new(bounds.max.x, bounds.max.y, bounds.min.z),
        Vec3::new(bounds.max.x, bounds.max.y, bounds.max.z),
    ]
}

fn chamfer_curved_face_bounds(k: &Kernel, b: &Brep, f: FaceId) -> Result<(Extent3d, Extent3d)> {
    let mut loose = face_bounding_box(k, b, f, false)?;
    if let Some(surface_bounds) = crate::query::face::p1::linear_face_surface_box(k, b, f)? {
        loose = loose.union(&surface_bounds);
    }
    Ok((loose, face_bounding_box(k, b, f, true)?))
}

fn chamfer_span_overlaps_box(
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    span: &[Vec3],
    target: &Extent3d,
    tolerance: f64,
    depth: u8,
) -> bool {
    let region = chamfer_cut_bounds(p, q, t, u, span);
    if region.are_disjoint(target, tolerance) {
        return false;
    }
    if depth == 0 {
        return true;
    }
    match span {
        [a, b] => {
            let mid = 0.5 * (*a + *b);
            chamfer_span_overlaps_box(p, q, t, u, &[*a, mid], target, tolerance, depth - 1)
                || chamfer_span_overlaps_box(p, q, t, u, &[mid, *b], target, tolerance, depth - 1)
        }
        [a, b, c, d] => {
            let (ab, bc, cd) = (0.5 * (*a + *b), 0.5 * (*b + *c), 0.5 * (*c + *d));
            let (abc, bcd) = (0.5 * (ab + bc), 0.5 * (bc + cd));
            let mid = 0.5 * (abc + bcd);
            chamfer_span_overlaps_box(
                p,
                q,
                t,
                u,
                &[*a, ab, abc, mid],
                target,
                tolerance,
                depth - 1,
            ) || chamfer_span_overlaps_box(
                p,
                q,
                t,
                u,
                &[mid, bcd, cd, *d],
                target,
                tolerance,
                depth - 1,
            )
        }
        _ => true,
    }
}

fn chamfer_region_overlaps_box(
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    controls: &[Vec3],
    cubic: bool,
    target: &Extent3d,
    tolerance: f64,
    depth: u8,
) -> bool {
    if cubic {
        controls
            .windows(4)
            .step_by(3)
            .any(|span| chamfer_span_overlaps_box(p, q, t, u, span, target, tolerance, depth))
    } else {
        controls
            .windows(2)
            .any(|span| chamfer_span_overlaps_box(p, q, t, u, span, target, tolerance, depth))
    }
}

fn chamfer_polyhedral_bounds(
    k: &Kernel,
    b: &Brep,
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    controls: &[Vec3],
    cubic: bool,
) -> Result<Extent3d> {
    let tolerance = b.tolerance();
    for &f in b.face_list() {
        if !matches!(
            b.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            let (bounds, tight_bounds) = chamfer_curved_face_bounds(k, b, f)?;
            if chamfer_region_overlaps_box(p, q, t, u, controls, cubic, &bounds, tolerance, 8)
                && chamfer_region_overlaps_box(
                    p,
                    q,
                    t,
                    u,
                    controls,
                    cubic,
                    &tight_bounds,
                    tolerance,
                    8,
                )
            {
                return Err(unsupported(
                    "curved face bounds overlap the chamfer cut region",
                ));
            }
        }
    }
    for &e in b.edge_list() {
        if !matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            let bounds = edge_bounding_box(k, b, e, false)?;
            if chamfer_region_overlaps_box(p, q, t, u, controls, cubic, &bounds, tolerance, 8) {
                let tight_bounds = edge_bounding_box(k, b, e, true)?;
                if chamfer_region_overlaps_box(
                    p,
                    q,
                    t,
                    u,
                    controls,
                    cubic,
                    &tight_bounds,
                    tolerance,
                    8,
                ) {
                    return Err(unsupported(
                        "curved edge bounds overlap the chamfer cut region",
                    ));
                }
            }
        }
    }
    let mut bounds = Extent3d::new();
    for v in brep::vertices(b, None)? {
        bounds.add_point(b.vertex(v)?.point);
    }
    for &f in b.face_list() {
        if !matches!(
            b.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            bounds = bounds.union(&face_bounding_box(k, b, f, false)?);
            if let Some(surface_bounds) = crate::query::face::p1::linear_face_surface_box(k, b, f)?
            {
                bounds = bounds.union(&surface_bounds);
            }
        }
    }
    for &e in b.edge_list() {
        if !matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            bounds = bounds.union(&edge_bounding_box(k, b, e, false)?);
        }
    }
    Ok(bounds)
}

#[allow(clippy::too_many_arguments)]
fn chamfer_sheet_bounds(
    k: &Kernel,
    b: &Brep,
    band: &EdgeBand,
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    controls: &[Vec3],
    cubic: bool,
) -> Result<Extent3d> {
    let bounds = chamfer_polyhedral_bounds(k, b, p, q, t, u, controls, cubic)?;
    let run = q - p;
    let angle = t.dot(u);
    let gram = 1.0 - angle * angle;
    if gram <= 1e-12 {
        return Err(unsupported("the chamfer's cross section is unresolved"));
    }
    let coords = |point: Point3| {
        let d = point - p;
        let (x, y) = (d.dot(t), d.dot(u));
        Vec3::new(
            d.dot(run) / run.dot(run),
            (x - angle * y) / gram,
            (y - angle * x) / gram,
        )
    };
    let spans = if cubic {
        controls.windows(4).step_by(3)
    } else {
        controls.windows(2).step_by(1)
    };
    let spans: Vec<_> = spans.collect();
    for &f in b.face_list() {
        if matches!(
            b.face(f)?.surface.as_ref().map(Surface::kind),
            Some(SurfaceKind::Plane(_))
        ) {
            continue;
        }
        let (loose, tight) = chamfer_curved_face_bounds(k, b, f)?;
        if !chamfer_box_clear(p, q, t, u, &spans, &loose, b.tolerance())
            && !chamfer_box_clear(p, q, t, u, &spans, &tight, b.tolerance())
        {
            return Err(unsupported(
                "curved face intersects the extended chamfer cut",
            ));
        }
    }
    for &e in b.edge_list() {
        if matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            continue;
        }
        let loose = edge_bounding_box(k, b, e, false)?;
        let tight = edge_bounding_box(k, b, e, true)?;
        if !chamfer_box_clear(p, q, t, u, &spans, &loose, b.tolerance())
            && !chamfer_box_clear(p, q, t, u, &spans, &tight, b.tolerance())
        {
            return Err(unsupported(
                "curved edge intersects the extended chamfer cut",
            ));
        }
    }
    for &e in b.edge_list() {
        if !matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(CurveKind::Line(_))
        ) {
            continue;
        }
        let vertices = edge::vertices(b, e, None)?;
        let [Some(a), Some(z)] = vertices.as_slice() else {
            return Err(unsupported(
                "a polyhedral chamfer needs edges with two vertices",
            ));
        };
        // The selected edge and its four cap edges are the only edges the cut may trim.
        if band.v.contains(a) || band.v.contains(z) {
            continue;
        }
        let (va, vz) = (b.vertex(*a)?, b.vertex(*z)?);
        let (mut from, mut to) = (coords(va.point), coords(vz.point));
        if from.x > to.x {
            std::mem::swap(&mut from, &mut to);
        }
        let tol = (b.tolerance().max(va.tolerance).max(vz.tolerance)
            + gamma(24) * (max_abs(p) + max_abs(va.point) + max_abs(vz.point)))
            / gram;
        if spans
            .iter()
            .any(|span| !chamfer_span_clear(span, from, to, tol, 8))
        {
            return Err(chamfer_clearance(band, crate::EntityRef::Edge(e), 0.0));
        }
    }
    Ok(bounds)
}

fn chamfer_box_clear(
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    spans: &[&[Vec3]],
    bounds: &Extent3d,
    tolerance: f64,
) -> bool {
    const EDGES: &[[usize; 2]; 12] = &[
        [0, 1],
        [0, 2],
        [0, 4],
        [1, 3],
        [1, 5],
        [2, 3],
        [2, 6],
        [3, 7],
        [4, 5],
        [4, 6],
        [5, 7],
        [6, 7],
    ];
    let run = q - p;
    let angle = t.dot(u);
    let gram = 1.0 - angle * angle;
    if gram <= 1e-12 {
        return false;
    }
    let coords = |point: Point3| {
        let d = point - p;
        let (x, y) = (d.dot(t), d.dot(u));
        Vec3::new(
            d.dot(run) / run.dot(run),
            (x - angle * y) / gram,
            (y - angle * x) / gram,
        )
    };
    let corners = extent_corners(bounds);
    let tolerance = tolerance / gram;
    EDGES.iter().all(|[a, b]| {
        let (Some(&a), Some(&b)) = (corners.get(*a), corners.get(*b)) else {
            return false;
        };
        let (mut from, mut to) = (coords(a), coords(b));
        if from.x > to.x {
            std::mem::swap(&mut from, &mut to);
        }
        spans
            .iter()
            .all(|span| chamfer_span_clear(span, from, to, tolerance, 8))
    })
}

fn chamfer_span_clear(span: &[Vec3], from: Vec3, to: Vec3, tol: f64, depth: u8) -> bool {
    let [first, .., last] = span else {
        return false;
    };
    let lo = first.x.max(from.x);
    let hi = last.x.min(to.x);
    if lo > hi {
        return true;
    }
    let range = |value: fn(&Vec3) -> f64| {
        span.iter()
            .map(value)
            .fold((f64::INFINITY, 0.0_f64), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let (a, b) = (range(|c| c.y), range(|c| c.z));
    let lower = |value: f64, (lo, hi): (f64, f64)| {
        let value = value - tol;
        value / if value >= 0.0 { hi } else { lo }
    };
    let kept = |r: Vec3| lower(r.y, a) + lower(r.z, b) > 1.0 + gamma(8);
    let (left, right) = if to.x - from.x > 0.0 {
        let at = |s| from + ((s - from.x) / (to.x - from.x)) * (to - from);
        (at(lo), at(hi))
    } else {
        (from, to)
    };
    if kept(left) && kept(right) {
        return true;
    }
    if depth == 0 {
        return false;
    }
    // The control hull encloses the setback on the whole interval. Halve it before
    // refusing when a steep profile and the body edge leave room at different stations.
    let mid = |a: Vec3, b: Vec3| 0.5 * (a + b);
    let halves = match *span {
        [a, b] => {
            let m = mid(a, b);
            return chamfer_span_clear(&[a, m], from, to, tol, depth - 1)
                && chamfer_span_clear(&[m, b], from, to, tol, depth - 1);
        }
        [a, b, c, d] => {
            let (ab, bc, cd) = (mid(a, b), mid(b, c), mid(c, d));
            let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
            let m = mid(abc, bcd);
            ([a, ab, abc, m], [m, bcd, cd, d])
        }
        _ => return false,
    };
    chamfer_span_clear(&halves.0, from, to, tol, depth - 1)
        && chamfer_span_clear(&halves.1, from, to, tol, depth - 1)
}

/// Join exact ruled strips or build a cubic ruled sheet through the requested stations.
///
/// # Errors
/// Refuses unresolved spans, nonpositive setbacks, and bodies outside
/// the assumptions of [`planar_chamfer_cutter`].
pub fn variable_chamfer_sheet(
    k: &mut Kernel,
    b: &mut Brep,
    edge: EdgeId,
    start: Point3,
    facing: Vec3,
    flip: bool,
    profile: &[(f64, f64, f64)],
    smooth: bool,
) -> Result<Brep> {
    let [(head, a, b0), .., (tail, _, _)] = profile else {
        return Err(unsupported("a chamfer sheet needs two stations"));
    };
    if profile.len() > 100
        || *head != 0.0
        || *tail != 1.0
        || ![start.x, start.y, start.z, facing.x, facing.y, facing.z]
            .iter()
            .all(|v| v.is_finite())
        || profile
            .windows(2)
            .any(|s| matches!(s, [a, b] if a.0 >= b.0))
    {
        return Err(unsupported("invalid chamfer sheet stations"));
    }
    for &(station, left, right) in profile {
        if !(station.is_finite()
            && left.is_finite()
            && right.is_finite()
            && left > 0.0
            && right > 0.0)
        {
            return Err(unsupported("the two setbacks must be finite and positive"));
        }
    }
    let (band, p, q, t, u) = chamfer_frame(k, b, edge, start, facing, flip)?;
    let run = q - p;
    let tol = b.tolerance();
    let length = p.distance(q);
    let over = 64.0 * tol / length;
    if profile
        .windows(2)
        .any(|s| matches!(s, [a, b] if (b.0 - a.0) * length <= 2.0 * tol))
    {
        return Err(unsupported(
            "chamfer stations are closer than the model tolerance",
        ));
    }
    if !profile
        .iter()
        .all(|&(_, left, right)| proportional_setbacks([*a, *b0], [left, right]))
    {
        return independent_chamfer_sheet(k, b, &band, p, q, t, u, profile, over, smooth);
    }
    let axis = (*b0 * u - *a * t).unitize()?;
    let (controls, knots) = chamfer_controls(profile, over, smooth)?;
    let bounds = chamfer_sheet_bounds(k, b, &band, p, q, t, u, &controls, !knots.is_empty())?;
    let outward = run.cross(axis);
    let outward = if outward.dot(t) > 0.0 {
        -outward
    } else {
        outward
    };
    let width = 2.0 * bounds.max_distance_to_point(p);
    // Centre each rectangle on its setback chord's perpendicular to share the same trim
    // line, including both endpoints of that line, with the adjacent rectangle.
    let centre = |at: f64, depth: f64| {
        let shift = depth * t;
        p + at * run + (shift - shift.dot(axis) * axis)
    };
    let across = if run.cross(axis).dot(outward) > 0.0 {
        -axis
    } else {
        axis
    };
    if !knots.is_empty() {
        let rows = controls
            .into_iter()
            .map(|control| {
                let point = centre(control.x, control.y);
                vec![
                    CPoint::from_point(point - width * across),
                    CPoint::from_point(point + width * across),
                ]
            })
            .collect();
        let net = Net::new(rows, 3, 1, knots, vec![0.0, 0.0, 1.0, 1.0])?;
        let surface = Surface::new(SurfaceKind::BSpline(BSplineSurface::from_nurb(net, true)));
        return Ok(crate::topology::brep::sheet::sheet_on(k, surface, tol)?.0);
    }

    let mut sheet = crate::topology::brep::p3::new_brep(k, width, width / tol)?;
    let centres: Vec<_> = controls.iter().map(|c| centre(c.x, c.y)).collect();
    for pair in centres.windows(2) {
        k.check_cancelled(OP)?;
        let &[from, to] = pair else { continue };
        let along = (to - from).unitize()?;
        let domain = Extent2d::from_points(
            Point2::new(0.0, -width),
            Point2::new(from.distance(to), width),
        );
        let plane = Plane::new(from, along, across, Vec2::new(1.0, 1.0), &domain);
        let surface = Surface::new(SurfaceKind::Plane(plane));
        crate::topology::brep::sheet::face_on(k, &mut sheet, surface, &domain)?;
    }
    stitch_chamfer_sheet(k, sheet, tol, controls.len())
}

fn stitch_chamfer_sheet(
    k: &mut Kernel,
    mut sheet: Brep,
    tol: f64,
    stations: usize,
) -> Result<Brep> {
    let stitched = crate::topology::brep::p4::stitch_faces(k, &mut sheet, tol, None, false)?;
    if usize::try_from(stitched.lamina_edges).ok() != stations.checked_mul(2) {
        return Err(unsupported("the chamfer spans could not be joined"));
    }
    sheet.refresh_cached_topology();
    Ok(sheet)
}

fn chamfer_controls(
    profile: &[(f64, f64, f64)],
    over: f64,
    smooth: bool,
) -> Result<(Vec<Vec3>, Vec<f64>)> {
    if profile.iter().any(|&(s, a, b)| {
        !s.is_finite() || !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0
    }) {
        return Err(unsupported(
            "the chamfer's setback control polygon must stay positive and finite",
        ));
    }
    let (controls, knots) = if smooth && profile.len() > 2 {
        smooth_chamfer_controls(profile, over)
    } else {
        let mut points: Vec<_> = profile
            .iter()
            .map(|&(s, a, b)| Vec3::new(s, a, b))
            .collect();
        let ([head, ..], [.., tail]) = (points.as_slice(), points.as_slice()) else {
            return Err(unsupported("a chamfer sheet needs two stations"));
        };
        let (before, after) = (
            Vec3::new(-over, head.y, head.z),
            Vec3::new(1.0 + over, tail.y, tail.z),
        );
        points.insert(0, before);
        points.push(after);
        (points, Vec::new())
    };
    if controls
        .iter()
        .any(|c| !(c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.y > 0.0 && c.z > 0.0))
    {
        return Err(unsupported(
            "the chamfer's setback control polygon must stay positive",
        ));
    }
    Ok((controls, knots))
}

#[allow(clippy::too_many_arguments)]
fn independent_chamfer_sheet(
    k: &mut Kernel,
    b: &Brep,
    band: &EdgeBand,
    p: Point3,
    q: Point3,
    t: Vec3,
    u: Vec3,
    profile: &[(f64, f64, f64)],
    over: f64,
    smooth: bool,
) -> Result<Brep> {
    let (controls, knots) = chamfer_controls(profile, over, smooth)?;
    let across = (u - t).unitize()?;
    let mut min_chord = f64::INFINITY;
    for &c in &controls {
        min_chord = min_chord.min((c.z * u - c.y * t).dot(across));
    }
    let bounds = chamfer_sheet_bounds(k, b, band, p, q, t, u, &controls, !knots.is_empty())?;
    let tol = b.tolerance();
    let width = 2.0 * bounds.max_distance_to_point(p);
    let extension = width / min_chord;
    if !(min_chord > tol && extension.is_finite()) {
        return Err(unsupported("the chamfer's setback chord is unresolved"));
    }
    let run = q - p;
    let reverse = run.cross(across).dot(t) < 0.0;
    // Affine extension in the ruled direction preserves both rails and makes every
    // cross-section span the body, even when its chord rotates between stations.
    let row = |c: Vec3| {
        let left = p + c.x * run + c.y * t;
        let right = p + c.x * run + c.z * u;
        let offset = extension * (right - left);
        let mut ends = vec![
            CPoint::from_point(left - offset),
            CPoint::from_point(right + offset),
        ];
        if reverse {
            ends.reverse();
        }
        ends
    };
    let surface = |rows, degree, knots| -> Result<Surface> {
        let net = Net::new(rows, degree, 1, knots, vec![0.0, 0.0, 1.0, 1.0])?;
        Ok(Surface::new(SurfaceKind::BSpline(
            BSplineSurface::from_nurb(net, true),
        )))
    };
    if !knots.is_empty() {
        return Ok(crate::topology::brep::sheet::sheet_on(
            k,
            surface(controls.into_iter().map(row).collect(), 3, knots)?,
            tol,
        )?
        .0);
    }
    let mut sheet = crate::topology::brep::p3::new_brep(k, width, width / tol)?;
    let domain = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
    for pair in controls.windows(2) {
        k.check_cancelled(OP)?;
        let &[from, to] = pair else { continue };
        let patch = surface(vec![row(from), row(to)], 1, vec![0.0, 0.0, 1.0, 1.0])?;
        crate::topology::brep::sheet::face_on(k, &mut sheet, patch, &domain)?;
    }
    stitch_chamfer_sheet(k, sheet, tol, controls.len())
}

fn smooth_chamfer_controls(profile: &[(f64, f64, f64)], over: f64) -> (Vec<Vec3>, Vec<f64>) {
    use super::fillet_section::form::{hermite_knots, hermite_points_sided};
    let points: Vec<_> = profile
        .iter()
        .map(|&(s, left, right)| Vec3::new(s, left, right))
        .collect();
    let slopes: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, point)| {
            let before = points.get(i.saturating_sub(1)).unwrap_or(point);
            let after = points.get(i + 1).unwrap_or(point);
            let span = after.x - before.x;
            let left = point.x - before.x;
            let right = after.x - point.x;
            // Keep the shared tangent, but shorten it if either adjacent Bézier
            // control would approach zero. Using a relative floor preserves side ratios.
            let slope = |value: f64, change: f64| {
                let raw = change / span;
                let lowering_span = if raw > 0.0 { left } else { right };
                if lowering_span > 0.0 {
                    let limit = (1.5 * value) / lowering_span;
                    if raw < -limit {
                        -limit
                    } else if raw > limit {
                        limit
                    } else {
                        raw
                    }
                } else {
                    raw
                }
            };
            Vec3::new(
                1.0,
                slope(point.y, after.y - before.y),
                slope(point.z, after.z - before.z),
            )
        })
        .collect();
    let mut stations: Vec<_> = points.iter().map(|p| p.x).collect();
    let mut controls = hermite_points_sided(&stations, &points, &slopes, &slopes);
    // Extend the end polynomials themselves: a knot on a cap leaves a kink and tiny trims.
    let extend = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        let fraction = -over / (d.x - a.x).abs();
        let mix = |p: Vec3, q: Vec3| p + fraction * (q - p);
        let (ab, bc, cd) = (mix(a, b), mix(b, c), mix(c, d));
        let (abc, bcd) = (mix(ab, bc), mix(bc, cd));
        [mix(abc, bcd), bcd, cd]
    };
    if let [a, b, c, d, ..] = controls.as_mut_slice() {
        [*a, *b, *c] = extend(*a, *b, *c, *d);
    }
    if let [.., d, c, b, a] = controls.as_mut_slice() {
        [*a, *b, *c] = extend(*a, *b, *c, *d);
    }
    if let [first, .., last] = stations.as_mut_slice() {
        *first -= over;
        *last += over;
    }
    let (knots, counts) = hermite_knots(&stations);
    (
        controls,
        knots
            .into_iter()
            .zip(counts)
            .flat_map(|(knot, count)| std::iter::repeat_n(knot, count))
            .collect(),
    )
}

/// The room a round's band has along the straight edge `e` between two planar faces: at its
/// start, at its end, and at each of `stations` (each a fraction of the way from the start
/// vertex to the end, strictly between 0 and 1), each a certified [`Room`].
///
/// # Errors
/// [`SolidError::RoundRefused`] with [`RoundRefusal::TaperEndUnsupported`] for an end where a
/// face's side leans away from the edge or is not straight, and
/// [`RoundRefusal::FacesCloseAtBothEnds`] where the faces close to a point at both ends;
/// [`SolidError::Unsupported`] for an edge that is not straight, not between two planar faces
/// it bounds once each, of no length, or whose faces are tangent; [`SolidError::InvalidInput`]
/// for a station not strictly inside (0, 1); the evaluators' errors.
pub fn band_room(k: &Kernel, b: &mut Brep, e: EdgeId, stations: &[f64]) -> Result<BandRoom> {
    if !stations.iter().all(|&u| u > 0.0 && u < 1.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a station lies strictly inside the edge",
        ));
    }
    let band = EdgeBand::of(k, b, e)?.ok_or_else(|| {
        unsupported("a band's room is measured along a straight edge between two planar faces")
    })?;
    let mut ends = [EndRoom::Undecided; 2];
    for (which, slot) in ends.iter_mut().enumerate() {
        *slot = match band.end(b, which)? {
            End::Room(r) => r,
            End::Leans(lean) => {
                let vertex = if which == 0 { band.v[0] } else { band.v[1] };
                return Err(refused(
                    OP,
                    RoundRefusal::TaperEndUnsupported { vertex, lean },
                ));
            }
        };
    }
    if ends == [EndRoom::ClosesToPoint; 2] {
        return Err(refused(OP, RoundRefusal::FacesCloseAtBothEnds { edge: e }));
    }
    let mut rooms = Vec::new();
    for &u in stations {
        rooms.push(band.room_at(b, u)?);
    }
    let [at_start, at_end] = ends;
    Ok(BandRoom {
        start: band.v[0],
        end: band.v[1],
        at_start,
        at_end,
        stations: rooms,
    })
}

/// Whether the variable round of the edge `e` with the radius `law` fits its faces at each of
/// `stations` (fractions of the way from the edge's start vertex, in [0, 1], the law's own
/// parameter; the ends' rooms where they are decided), on a straight edge between two planar
/// faces: refused at the first station where the law's radius, less its evaluation's
/// rounding, is above the room's upper end. A station where it is not proved too large
/// passes, and an edge that is not straight between two planar faces is not judged: this
/// decides only what it proves.
///
/// # Errors
/// [`SolidError::RoundRefused`] with [`RoundRefusal::RoomRunsOut`] (the station, and the
/// room's lower end there as the largest radius proved to fit); [`SolidError::InvalidInput`]
/// for a station outside [0, 1], a law that is not a B-spline radius, or one whose weights
/// are not positive or whose rounding bound overflows; those of the room's
/// measure (not [`band_room`]'s refusals: an end that leans is not judged) and of the law's
/// evaluation.
pub fn law_fits_band(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    stations: &[f64],
    law: &FilletLaw,
) -> Result<()> {
    if !stations.iter().all(|&u| (0.0..=1.0).contains(&u)) {
        return Err(SolidError::invalid_input(OP, "a station lies on the edge"));
    }
    let curve = law
        .law_curve()
        .ok_or_else(|| SolidError::invalid_input(OP, "the law is a B-spline radius"))?;
    // de Boor's evaluation of the radius (x) rounds within gamma_{2p+2} of its control radii
    let points = curve.control_points()?;
    let largest = points.iter().fold(0.0_f64, |m, c| m.max(c.x.abs()));
    let rounds = 2 * curve.degree()? + 2;
    let radius_error = if points.iter().all(|c| c.w == NOW || c.w == 1.0) {
        gamma(rounds) * largest
    } else {
        rational_radius_error(points, rounds)?
    };
    let Some(band) = EdgeBand::of(k, b, e)? else {
        return Ok(());
    };
    for &u in stations {
        let room = if u == 0.0 || u == 1.0 {
            match band.end(b, usize::from(u == 1.0))? {
                End::Room(EndRoom::Square(r)) => r,
                End::Room(EndRoom::ClosesToPoint) => Room {
                    lower: 0.0,
                    upper: 0.0,
                },
                End::Room(EndRoom::Undecided) | End::Leans(_) => continue,
            }
        } else {
            band.room_at(b, u)?
        };
        let r = curve.evaluate_point(u)?.x;
        if r - radius_error > room.upper {
            return Err(refused(
                OP,
                RoundRefusal::RoomRunsOut {
                    edge: band.edge,
                    at: u,
                    largest: room.lower,
                },
            ));
        }
    }
    Ok(())
}

/// The rounding of a rational radius law's evaluation, `x_h / w` with each sum evaluated by
/// de Boor's scheme within `gamma_rounds` of its control values (#35677): the numerator is
/// off by at most `gamma max |x_h|`, the weight by `gamma max w`, and the quotient by those
/// over the least weight, the radius itself being at most `max |x_h / w|`; one more rounding
/// for the division. A bound that overflows (control radii near the largest float over a
/// small weight) is refused rather than let every radius through.
fn rational_radius_error(points: &[CPoint], rounds: usize) -> Result<f64> {
    let (mut most_h, mut most_r, mut most_w, mut least_w) =
        (0.0_f64, 0.0_f64, 0.0_f64, f64::INFINITY);
    for c in points {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !(w > 0.0 && w.is_finite()) {
            return Err(SolidError::invalid_input(
                OP,
                "the law's weights are positive",
            ));
        }
        most_h = most_h.max(c.x.abs());
        most_r = most_r.max((c.x / w).abs() * (1.0 + gamma(1)));
        most_w = most_w.max(w);
        least_w = least_w.min(w);
    }
    let g = gamma(rounds + 1);
    let bound = g * (most_h + most_r * most_w) / least_w * (1.0 + gamma(3));
    if !bound.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "the law's rounding has a finite bound",
        ));
    }
    Ok(bound)
}

#[cfg(test)]
#[path = "band_room_tests.rs"]
mod tests;
