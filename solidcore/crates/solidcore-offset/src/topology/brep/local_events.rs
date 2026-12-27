//! The topology events a rigid move of planar faces causes, and when, before anything is
//! built: step L2 of the local operation design (solidcore #3608, §3.2 to §3.4).
//!
//! Upstream: none (solidcore's own; the design is on solidcore #3608).
//!
//! | Rust | Literature |
//! |------|------------|
//! | `vertex_track` (tests) | a vertex of three planes as a ratio of determinants (Cramer) |
//! | `Wave` | a coefficient held exactly: Shewchuk, "Adaptive Precision Floating-Point Arithmetic and Fast Robust Geometric Predicates" (1997), through [`crate::geom::expansion`] |
//!
//! A motion is taken at a fraction `t` of itself: a turn by `t` times its angle about its axis,
//! or a move by `t` times its translation. Every quantity of a vertex of three planes is then
//! `c0 + c1 g1 + c2 g2`, with `(g1, g2) = (t, 0)` for a translation and
//! `(cos(t angle), sin(t angle))` for a turn, and the coefficients are held exactly.
//!
//! Deviations: none.

use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::geom::expansion as ex;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::plane::Plane;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::local_operation::FaceMotion;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use crate::Result;
use solidcore_kernel::sort::{CollectBTree as _, SliceSort as _};
use std::collections::{BTreeMap, BTreeSet};

/// How a motion's fraction `t` enters a quantity: the basis `(g1, g2)` of its waves.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Basis {
    /// `(t, 0)`.
    Translation,
    /// `(cos(t angle), sin(t angle))`.
    Turn { angle: f64 },
}

/// A motion of the faces at a fraction of itself, with the parts each basis needs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Path {
    basis: Basis,
    translate: Vec3,
    origin: Vec3,
    axis: Vec3,
}

impl Path {
    /// The path of `motion`, or `None` for a turn and a move together (their vertex paths
    /// are not of the closed form here).
    pub(crate) fn of(motion: &FaceMotion) -> Option<Self> {
        let (translate, origin, axis, angle) = motion.parts();
        let basis = if angle == 0.0 {
            Basis::Translation
        } else if translate == Vec3::ZERO {
            Basis::Turn { angle }
        } else {
            return None;
        };
        Some(Self {
            basis,
            translate,
            origin,
            axis,
        })
    }
}

/// An exact value: a non-overlapping expansion of doubles ([`crate::geom::expansion`]).
type Exp = Vec<f64>;

/// The exact product of two expansions; `None` where a product leaves the range in which it
/// is exact.
fn mul(a: &[f64], b: &[f64]) -> Option<Exp> {
    let mut out = Exp::new();
    for &bi in b {
        out = ex::add(&out, &ex::scale(a, bi)?);
    }
    Some(out)
}

/// A certified enclosure of an expansion's value.
fn enclose(e: &[f64]) -> Ivl {
    e.iter().fold(Ivl::from(0.0), |sum, &c| sum + Ivl::from(c))
}

/// `c0 + c1 g1 + c2 g2`, every coefficient exact.
#[derive(Debug, Clone, Default, PartialEq)]
struct Wave([Exp; 3]);

impl Wave {
    fn constant(c: Exp) -> Self {
        Self([c, Exp::new(), Exp::new()])
    }

    fn is_constant(&self) -> bool {
        ex::is_zero(&self.0[1]) && ex::is_zero(&self.0[2])
    }

    fn add(&self, o: &Self) -> Self {
        let ([a0, a1, a2], [b0, b1, b2]) = (&self.0, &o.0);
        Self([ex::add(a0, b0), ex::add(a1, b1), ex::add(a2, b2)])
    }

    fn sub(&self, o: &Self) -> Self {
        let ([a0, a1, a2], [b0, b1, b2]) = (&self.0, &o.0);
        Self([ex::sub(a0, b0), ex::sub(a1, b1), ex::sub(a2, b2)])
    }

    /// The product, where one factor is constant: `None` otherwise (the product leaves the
    /// basis) or where an exact product leaves its range.
    fn mul(&self, o: &Self) -> Option<Self> {
        let (c, w) = if self.is_constant() {
            (&self.0[0], o)
        } else if o.is_constant() {
            (&o.0[0], self)
        } else {
            return None;
        };
        Some(Self([mul(c, &w.0[0])?, mul(c, &w.0[1])?, mul(c, &w.0[2])?]))
    }

    /// The three coefficients enclosed.
    fn coefficients(&self) -> [Ivl; 3] {
        let [c0, c1, c2] = &self.0;
        [enclose(c0), enclose(c1), enclose(c2)]
    }

    /// The value at fraction `t` of `basis`, enclosed.
    fn at(&self, basis: Basis, t: Ivl) -> Ivl {
        let [c0, c1, c2] = self.coefficients();
        match basis {
            Basis::Translation => c0 + c1 * t,
            Basis::Turn { angle } => {
                let (s, c) = sin_cos_certified(t.mul_f64(angle));
                c0 + c1 * c + c2 * s
            }
        }
    }
}

/// A vector of waves.
type WVec = [Wave; 3];

fn constant_vec(v: Vec3) -> WVec {
    [v.x, v.y, v.z].map(|c| Wave::constant(vec![c]))
}

fn dot(a: &WVec, b: &WVec) -> Option<Wave> {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    Some(a0.mul(b0)?.add(&a1.mul(b1)?).add(&a2.mul(b2)?))
}

fn cross(a: &WVec, b: &WVec) -> Option<WVec> {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    let c = |p: &Wave, q: &Wave, r: &Wave, s: &Wave| -> Option<Wave> {
        Some(p.mul(q)?.sub(&r.mul(s)?))
    };
    Some([c(a1, b2, a2, b1)?, c(a2, b0, a0, b2)?, c(a0, b1, a1, b0)?])
}

fn scaled(v: &WVec, s: &Wave) -> Option<WVec> {
    let [v0, v1, v2] = v;
    Some([v0.mul(s)?, v1.mul(s)?, v2.mul(s)?])
}

fn sum(a: &WVec, b: &WVec) -> WVec {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [a0.add(b0), a1.add(b1), a2.add(b2)]
}

/// A plane along a path: `normal(t) . x = offset(t)`.
#[derive(Debug, Clone)]
struct PlaneWave {
    normal: WVec,
    offset: Wave,
}

impl PlaneWave {
    /// A plane that stays.
    fn fixed(n: Vec3, q: Vec3) -> Option<Self> {
        Some(Self {
            normal: constant_vec(n),
            offset: Wave::constant(ex::dot(n, q)?),
        })
    }

    /// The plane with unit normal `n` through `q`, moved along `path`.
    fn moved(n: Vec3, q: Vec3, path: &Path) -> Option<Self> {
        match path.basis {
            Basis::Translation => Some(Self {
                normal: constant_vec(n),
                offset: Wave([ex::dot(n, q)?, ex::dot(n, path.translate)?, Exp::new()]),
            }),
            Basis::Turn { .. } => {
                // n(phi) = a (a.n) + (n - a (a.n)) cos phi + (a x n) sin phi
                let a = path.axis;
                let an = ex::dot(a, n)?;
                let [along_x, along_y, along_z] = [
                    ex::scale(&an, a.x)?,
                    ex::scale(&an, a.y)?,
                    ex::scale(&an, a.z)?,
                ];
                let [turn_x, turn_y, turn_z] = ex::cross(a, n)?;
                let normal: WVec = [
                    Wave([along_x.clone(), ex::sub(&[n.x], &along_x), turn_x]),
                    Wave([along_y.clone(), ex::sub(&[n.y], &along_y), turn_y]),
                    Wave([along_z.clone(), ex::sub(&[n.z], &along_z), turn_z]),
                ];
                // offset(phi) = n.q - n.o + n(phi).o: the plane turns about the axis through o
                let o = constant_vec(path.origin);
                let at_origin = dot(&normal, &o)?;
                let rest = ex::sub(&ex::dot(n, q)?, &ex::dot(n, path.origin)?);
                Some(Self {
                    normal,
                    offset: at_origin.add(&Wave::constant(rest)),
                })
            }
        }
    }
}

/// The point where three planes meet along a path: `numerator(t) / denominator(t)`, Cramer's
/// rule with the coefficients kept exact.
#[derive(Debug, Clone)]
pub(crate) struct PlaneTrack {
    numerator: WVec,
    denominator: Wave,
}

impl PlaneTrack {
    /// The meeting point of three plane waves; `None` where it is not of this form (two
    /// planes turning at one vertex) or an exact product leaves its range.
    fn of(planes: [&PlaneWave; 3]) -> Option<Self> {
        let [p1, p2, p3] = planes;
        let n23 = cross(&p2.normal, &p3.normal)?;
        let n31 = cross(&p3.normal, &p1.normal)?;
        let n12 = cross(&p1.normal, &p2.normal)?;
        let numerator = sum(
            &sum(&scaled(&n23, &p1.offset)?, &scaled(&n31, &p2.offset)?),
            &scaled(&n12, &p3.offset)?,
        );
        let denominator = dot(&p1.normal, &n23)?;
        Some(Self {
            numerator,
            denominator,
        })
    }

    /// The point at fraction `t`, enclosed; `None` where the denominator's enclosure holds 0.
    fn at(&self, basis: Basis, t: Ivl) -> Option<[Ivl; 3]> {
        let d = self.denominator.at(basis, t);
        if d.lo.is_nan() || d.hi.is_nan() || (d.lo <= 0.0 && 0.0 <= d.hi) {
            return None;
        }
        Some(self.numerator.clone().map(|w| w.at(basis, t) / d))
    }
}

/// The unit normal and the origin of a plane.
fn plane_parts(p: &Plane) -> (Vec3, Vec3) {
    (p.evaluate_normal(), p.position().origin())
}

/// The vertex where the moved plane `moved` meets the two planes `fixed`, as a function of the
/// fraction of `motion`, with the basis it is in; `None` for a turn and a move together, or
/// where an exact product leaves its range. The classifier builds its tracks from its own
/// plane waves; this is the same construction for one vertex.
#[cfg(test)]
fn vertex_track(
    moved: &Plane,
    fixed: [&Plane; 2],
    motion: &FaceMotion,
) -> Option<(PlaneTrack, Basis)> {
    let path = Path::of(motion)?;
    let (n, q) = plane_parts(moved);
    let m = PlaneWave::moved(n, q, &path)?;
    let [(na, qa), (nb, qb)] = fixed.map(plane_parts);
    let (a, b) = (PlaneWave::fixed(na, qa)?, PlaneWave::fixed(nb, qb)?);
    Some((PlaneTrack::of([&m, &a, &b])?, path.basis))
}

/// What a move of faces does to the topology, as far as L2 can tell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventReport {
    /// The events in `(0, 1]`, in order of their fraction of the move.
    pub events: Vec<LocalEvent>,
    /// What the classifier could not decide, each once.
    pub unclassified: Vec<Unclassified>,
}

/// One topology event and the fraction of the move at which it occurs.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalEvent {
    /// What happens.
    pub kind: EventKind,
    /// The fraction of the move, enclosed.
    pub at: Ivl,
    /// How the event was decided.
    pub decided: Decision,
}

/// The events of solidcore #3608 §3.2 that L2 reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// E1: an edge shrinks to a point (and, past it, E2: it would turn inside out).
    EdgeVanishes {
        /// The edge.
        edge: EdgeId,
    },
    /// E3: a face closes to an edge.
    FaceToEdge {
        /// The face.
        face: FaceId,
    },
    /// E4: a face closes to a point.
    FaceToPoint {
        /// The face.
        face: FaceId,
    },
    /// E7: two faces come to lie on one plane.
    Cosurface {
        /// The faces: the moved one, then the neighbour.
        faces: [FaceId; 2],
    },
}

/// How an event was decided (§3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// By exact signs.
    Exact,
    /// By a certified enclosure of a single root.
    Certified,
    /// Its enclosure still straddles the threshold: the construction treats it as an event.
    Ambiguous,
}

/// What the classifier could not decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclassified {
    /// A face of a moved vertex is not a plane.
    NotPlanar {
        /// The face.
        face: FaceId,
    },
    /// A moved vertex where other than three faces meet: its path is not one closed form.
    VertexDegree {
        /// The vertex.
        vertex: VertexId,
        /// The number of faces there.
        degree: usize,
    },
    /// The planes at a moved vertex become parallel during the move, so it leaves for
    /// infinity.
    Degenerate {
        /// The vertex.
        vertex: VertexId,
    },
    /// An edge whose length is not of the closed form here (its line turns, or both its ends
    /// move under a turn).
    NotClosedForm {
        /// The edge.
        edge: EdgeId,
    },
    /// A turn and a move together, or a turn of more than a full turn.
    Motion,
    /// A moved vertex whose exact coefficients leave the range of doubles.
    OutOfRange {
        /// The vertex.
        vertex: VertexId,
    },
    /// A moved plane and a neighbour's plane whose exact coefficients leave the range of
    /// doubles, so whether they become one plane is not decided.
    OutOfRangeFaces {
        /// The moved face and the neighbour.
        faces: [FaceId; 2],
    },
    /// A face of other than one loop that loses edges: whether it closes is not followed.
    Loops {
        /// The face.
        face: FaceId,
    },
    /// A face whose use has no known side, so which way it faces is not known.
    Orientation {
        /// The face.
        face: FaceId,
    },
}

/// A vertex's path: where it is at each fraction of the move.
enum VertexPath {
    /// It moves along a track; `all_moved` when every face there moves, so it moves rigidly.
    Moving {
        track: Box<PlaneTrack>,
        all_moved: bool,
    },
    /// It moves, but the classifier has reported why it cannot follow it.
    Unknown,
}

/// The unit normal and origin of `f`'s plane, or `None` for a face that is not a plane.
fn face_plane(b: &Brep, f: FaceId) -> Result<Option<(Vec3, Vec3)>> {
    let Some(s) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    Ok(match s.kind() {
        SurfaceKind::Plane(p) => Some(plane_parts(p)),
        _ => None,
    })
}

/// The fractions in `(0, 1]` at which `w` changes sign, with how each was decided.
fn sign_changes(w: &Wave, basis: Basis) -> Vec<(Ivl, Decision)> {
    match basis {
        Basis::Translation => {
            let start = ex::sign(&w.0[0]);
            let end = ex::sign(&ex::add(&w.0[0], &w.0[1]));
            if start == 0 {
                Vec::new()
            } else if end == 0 {
                vec![(Ivl::from(1.0), Decision::Exact)]
            } else if end == -start {
                let t = Ivl::from(0.0) - enclose(&w.0[0]) / enclose(&w.0[1]);
                vec![(Ivl::new(t.lo.max(0.0), t.hi.min(1.0)), Decision::Exact)]
            } else {
                Vec::new()
            }
        }
        Basis::Turn { angle } => {
            if ex::sign(&ex::add(&w.0[0], &w.0[1])) == 0 {
                return Vec::new();
            }
            trig_roots(w.coefficients(), angle)
        }
    }
}

/// The half width, in the turned angle, of the first bracket that certifies a root of a turn's
/// wave. A bracket that does not certify is widened by [`BRACKET_GROWTH`], at most
/// [`BRACKET_TRIES`] times in all.
const BRACKET: f64 = 1e-13;
const BRACKET_GROWTH: f64 = 100.0;
const BRACKET_TRIES: i32 = 4;

/// The largest turn the classifier follows: one full turn. A larger one is reported as
/// [`Unclassified::Motion`] (its roots would be many, and its candidates' integer turns
/// would leave the doubles' exact integers).
const FULL_TURN: f64 = std::f64::consts::TAU;

/// The fractions `t` in `(0, 1]` at which `c0 + c1 cos(t angle) + c2 sin(t angle)` changes sign,
/// in order, for a turn of at most [`FULL_TURN`] (none for a larger one). A candidate root comes
/// from the closed form `R cos(phi - psi) = -c0`; it is [`Decision::Certified`] when the
/// certified enclosures at the ends of a bracket around it have opposite signs, the bracket
/// [`BRACKET`] wide in the angle and widened while it does not certify, and
/// [`Decision::Ambiguous`] otherwise when an end's enclosure holds zero (a touching root, or one
/// the enclosures cannot tell from zero). An ambiguous bracket is the narrowest one tried.
fn trig_roots(c: [Ivl; 3], angle: f64) -> Vec<(Ivl, Decision)> {
    let [e0, e1, e2] = c;
    let at = |t: f64| -> Ivl {
        let (s, co) = sin_cos_certified(Ivl::from(t).mul_f64(angle));
        e0 + e1 * co + e2 * s
    };
    let [c0, c1, c2] = c.map(Ivl::mid);
    let r = det::hypot(c1, c2);
    if r.is_nan() || r <= 0.0 || !angle.is_finite() || angle == 0.0 || angle.abs() > FULL_TURN {
        return Vec::new();
    }
    let ratio = -c0 / r;
    if ratio.is_nan() || ratio.abs() > 1.0 + 1e-9 {
        return Vec::new();
    }
    let psi = det::atan2(c2, c1);
    let half = det::acos(ratio.clamp(-1.0, 1.0));
    let tau = std::f64::consts::TAU;
    let step = BRACKET / angle.abs();
    let (lo_phi, hi_phi) = if angle > 0.0 {
        (0.0, angle)
    } else {
        (angle, 0.0)
    };
    let mut candidates: Vec<f64> = Vec::new();
    for base in [psi + half, psi - half] {
        // the integer turns k with base + k tau in [lo_phi, hi_phi], one either side spare;
        // |angle| <= tau and |base| <= 2 pi keep this to a handful
        let mut k = ((lo_phi - base) / tau).floor() - 1.0;
        let last = ((hi_phi - base) / tau).ceil() + 1.0;
        while k <= last {
            let t = (base + k * tau) / angle;
            if t > 0.0
                && t <= 1.0 + step
                && !candidates.iter().any(|&u| (u - t).abs() <= 2.0 * step)
            {
                candidates.push(t);
            }
            k += 1.0;
        }
    }
    solidcore_kernel::sort::f64_total(&mut candidates);
    let mut out = Vec::new();
    for t in candidates {
        let mut ambiguous = None;
        let mut certified = None;
        let mut width = step;
        for _ in 0..BRACKET_TRIES {
            let (lo, hi) = ((t - width).max(0.0), (t + width).min(1.0));
            let (a, b) = (at(lo), at(hi));
            if (a.hi < 0.0 && b.lo > 0.0) || (a.lo > 0.0 && b.hi < 0.0) {
                certified = Some(Ivl::new(lo, hi));
                break;
            }
            if ambiguous.is_none() && (a.lo <= 0.0 && 0.0 <= a.hi || b.lo <= 0.0 && 0.0 <= b.hi) {
                ambiguous = Some(Ivl::new(lo, hi));
            }
            width *= BRACKET_GROWTH;
        }
        if let Some(at) = certified {
            out.push((at, Decision::Certified));
        } else if let Some(at) = ambiguous {
            out.push((at, Decision::Ambiguous));
        }
    }
    out
}

/// The topology events of moving the planar faces `faces` of `b` by `motion`, without
/// building anything: each edge at a moved vertex whose length reaches zero in `(0, 1]` of
/// the move (E1), each face whose edges vanish together, so it closes to an edge or a point
/// (E3, E4), each moved plane that comes to lie on a neighbour's plane (E7), and what could
/// not be decided.
///
/// # Errors
///
/// Those of the face, edge and vertex reads; a cancellation.
pub fn classify_planar(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    motion: &FaceMotion,
) -> Result<EventReport> {
    const OP: &str = "topology::brep::local_events::classify_planar";
    let mut report = EventReport::default();
    let Some(path) = Path::of(motion) else {
        report.unclassified.push(Unclassified::Motion);
        return Ok(report);
    };
    if let Basis::Turn { angle } = path.basis {
        if angle.abs() > FULL_TURN {
            report.unclassified.push(Unclassified::Motion);
            return Ok(report);
        }
    }
    let moved: BTreeSet<FaceId> = faces.iter().copied().collect_btree_set();
    let mut planes: BTreeMap<FaceId, Option<PlaneWave>> = BTreeMap::new();
    let mut plane_wave = |f: FaceId, report: &mut EventReport| -> Result<Option<PlaneWave>> {
        if let Some(p) = planes.get(&f) {
            return Ok(p.clone());
        }
        let wave = match face_plane(b, f)? {
            None => {
                report
                    .unclassified
                    .push(Unclassified::NotPlanar { face: f });
                None
            }
            Some((n, q)) if moved.contains(&f) => PlaneWave::moved(n, q, &path),
            Some((n, q)) => PlaneWave::fixed(n, q),
        };
        planes.insert(f, wave.clone());
        Ok(wave)
    };

    // every vertex of a moved face, with its path
    let mut paths: BTreeMap<VertexId, VertexPath> = BTreeMap::new();
    for &f in &moved {
        for v in face4::vertices(b, f, None, false, None)? {
            if paths.contains_key(&v) {
                continue;
            }
            k.check_cancelled(OP)?;
            let around = vertex::faces(b, v)?;
            let [f1, f2, f3] = around[..] else {
                report.unclassified.push(Unclassified::VertexDegree {
                    vertex: v,
                    degree: around.len(),
                });
                paths.insert(v, VertexPath::Unknown);
                continue;
            };
            let waves = [
                plane_wave(f1, &mut report)?,
                plane_wave(f2, &mut report)?,
                plane_wave(f3, &mut report)?,
            ];
            let [Some(w1), Some(w2), Some(w3)] = waves else {
                let mut planar = true;
                for &f in &around {
                    planar &= face_plane(b, f)?.is_some();
                }
                if planar {
                    report
                        .unclassified
                        .push(Unclassified::OutOfRange { vertex: v });
                }
                paths.insert(v, VertexPath::Unknown);
                continue;
            };
            let all_moved = around.iter().all(|f| moved.contains(f));
            let track = PlaneTrack::of([&w1, &w2, &w3]);
            let Some(track) = track else {
                report
                    .unclassified
                    .push(Unclassified::OutOfRange { vertex: v });
                paths.insert(v, VertexPath::Unknown);
                continue;
            };
            if !track.denominator.is_constant()
                && !sign_changes(&track.denominator, path.basis).is_empty()
            {
                report
                    .unclassified
                    .push(Unclassified::Degenerate { vertex: v });
            }
            let path_of_v = VertexPath::Moving {
                track: Box::new(track),
                all_moved,
            };
            paths.insert(v, path_of_v);
        }
    }

    // every edge at a moved vertex; those whose length is not followed are kept apart, as a
    // face's closure cannot rest on them
    let mut edges: BTreeSet<EdgeId> = BTreeSet::new();
    let mut unmeasured: BTreeSet<EdgeId> = BTreeSet::new();
    for (&v, p) in &paths {
        if matches!(p, VertexPath::Unknown) {
            unmeasured.extend(vertex::edges(b, v, None)?);
        } else {
            edges.extend(vertex::edges(b, v, None)?);
        }
    }
    // the scaled length of each edge event, beside it: how a face's edges are proven to vanish
    // at one fraction
    let mut roots: Vec<Option<Wave>> = Vec::new();
    for e in edges {
        k.check_cancelled(OP)?;
        let ends = edge::vertices(b, e, None)?;
        let [Some(v1), Some(v2)] = ends[..] else {
            unmeasured.insert(e);
            continue;
        };
        let end = |v: VertexId| -> Result<Option<(WVec, Wave, bool)>> {
            Ok(match paths.get(&v) {
                Some(VertexPath::Moving { track, all_moved }) => Some((
                    track.numerator.clone(),
                    track.denominator.clone(),
                    *all_moved,
                )),
                Some(VertexPath::Unknown) => None,
                None => {
                    let p = vertex::point(b, v)?;
                    Some((constant_vec(p), Wave::constant(vec![1.0]), false))
                }
            })
        };
        let (Some((x1, d1, rigid1)), Some((x2, d2, rigid2))) = (end(v1)?, end(v2)?) else {
            unmeasured.insert(e);
            continue;
        };
        let sides = edge::faces(b, e, None)?;
        let [g1, g2] = sides[..] else {
            unmeasured.insert(e);
            continue;
        };
        if rigid1 && rigid2 && moved.contains(&g1) && moved.contains(&g2) {
            continue;
        }
        let (Some(p1), Some(p2)) = (plane_wave(g1, &mut report)?, plane_wave(g2, &mut report)?)
        else {
            unmeasured.insert(e);
            continue;
        };
        // the signed length along the edge's direction, times the two denominators
        let dir = cross(&p1.normal, &p2.normal);
        let length = dir
            .as_ref()
            .and_then(|dir| Some(dot(&x1, dir)?.mul(&d2)?.sub(&dot(&x2, dir)?.mul(&d1)?)));
        let (Some(dir), Some(length)) = (dir, length) else {
            report
                .unclassified
                .push(Unclassified::NotClosedForm { edge: e });
            unmeasured.insert(e);
            continue;
        };
        let found = report.events.len();
        for (at, decided) in sign_changes(&length, path.basis) {
            // a zero where an end leaves for infinity is not a length's zero: that vertex is
            // reported as degenerate
            if [&d1, &d2].iter().any(|d| {
                let v = d.at(path.basis, at);
                v.lo <= 0.0 && 0.0 <= v.hi
            }) {
                continue;
            }
            report.events.push(LocalEvent {
                kind: EventKind::EdgeVanishes { edge: e },
                at,
                decided,
            });
            roots.push(Some(length.clone()));
        }
        // a length that ends within tolerance of zero is decided as zero (§3.4): the exact
        // signs above are those of the rounded planes and points
        if report.events.len() == found {
            let tol = vertex::tolerance(b, v1)?
                .max(vertex::tolerance(b, v2)?)
                .max(k.tolerances.zone_tol_3d);
            if ends_within(&length, &dir, [&d1, &d2], path.basis, tol) {
                report.events.push(LocalEvent {
                    kind: EventKind::EdgeVanishes { edge: e },
                    at: Ivl::from(1.0),
                    decided: Decision::Ambiguous,
                });
                roots.push(None);
            }
        }
    }

    // E3 and E4: a face whose edges vanish at one fraction of the move; a face of other than
    // one loop that loses edges is named, not followed
    let mut losing = BTreeSet::new();
    for e in &report.events {
        if let EventKind::EdgeVanishes { edge } = e.kind {
            losing.extend(edge::faces(b, edge, None)?);
        }
    }
    for f in losing {
        if face4::upward_loopuses(b, f, false, None)?.len() != 1 {
            report.unclassified.push(Unclassified::Loops { face: f });
        }
    }
    let closures = face_closures(b, &report.events, &roots, path.basis, &unmeasured)?;
    report.events.extend(closures);

    // E7: a moved plane that comes to lie on a neighbour's plane, the neighbours counted
    // across a face that closes between them
    let closed: BTreeSet<FaceId> = report
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::FaceToEdge { face } | EventKind::FaceToPoint { face } => Some(face),
            _ => None,
        })
        .collect_btree_set();
    for &m in &moved {
        // a moved face that is not a plane is named at its vertices already
        let (nm, qm) = match outward_plane(b, m)? {
            Facing::Plane(n, q) => (n, q),
            Facing::NotPlane => continue,
            Facing::Unknown => {
                report
                    .unclassified
                    .push(Unclassified::Orientation { face: m });
                continue;
            }
        };
        let Some(wave) = PlaneWave::moved(nm, qm, &path) else {
            continue;
        };
        // the moved face's corners at the start and at the end of the move, where it follows
        // every one of them
        let mut start = Vec::new();
        let mut end = Vec::new();
        let mut tol = k.tolerances.zone_tol_3d;
        for v in face4::vertices(b, m, None, false, None)? {
            tol = tol.max(vertex::tolerance(b, v)?);
            let p = vertex::point(b, v)?;
            start.push([p.x, p.y, p.z].map(Ivl::from));
            match paths.get(&v) {
                Some(VertexPath::Moving { track, .. }) => {
                    if let Some(at) = track.at(path.basis, Ivl::from(1.0)) {
                        end.push(at);
                    }
                }
                Some(VertexPath::Unknown) => {}
                None => end.push([p.x, p.y, p.z].map(Ivl::from)),
            }
        }
        let followed = end.len() == start.len();
        let near = neighbours(b, m)?;
        let mut candidates = near.clone();
        for &c in near.intersection(&closed) {
            candidates.extend(neighbours(b, c)?);
        }
        for g in candidates {
            if moved.contains(&g) {
                continue;
            }
            k.check_cancelled(OP)?;
            let (n, q) = match outward_plane(b, g)? {
                Facing::Plane(n, q) => (n, q),
                Facing::NotPlane => continue,
                Facing::Unknown => {
                    // a neighbour of several moved faces is named once
                    let item = Unclassified::Orientation { face: g };
                    if !report.unclassified.contains(&item) {
                        report.unclassified.push(item);
                    }
                    continue;
                }
            };
            let Some(mut found) = coplanar(&wave, n, q, path.basis) else {
                report
                    .unclassified
                    .push(Unclassified::OutOfRangeFaces { faces: [m, g] });
                continue;
            };
            // a face that ends within tolerance of the neighbour's plane, facing its way, and
            // did not start there, is one plane with it at the end (§3.4)
            if found.is_empty()
                && followed
                && on_plane(&end, n, q, tol)
                && !on_plane(&start, n, q, tol)
                && facing_same_way(&wave, n, path.basis)
            {
                found.push((Ivl::from(1.0), Decision::Ambiguous));
            }
            for (at, decided) in found {
                report.events.push(LocalEvent {
                    kind: EventKind::Cosurface { faces: [m, g] },
                    at,
                    decided,
                });
            }
        }
    }
    report.events.sort_by_erased(|a, b| {
        a.at.lo
            .total_cmp(&b.at.lo)
            .then_with(|| event_key(&a.kind).cmp(&event_key(&b.kind)))
    });
    Ok(report)
}

/// The plane of a face as the face sees it: its outward normal and a point.
enum Facing {
    Plane(Vec3, Vec3),
    NotPlane,
    /// A plane whose face use has no known side.
    Unknown,
}

/// The outward unit normal of `f`'s plane (the surface's normal turned by the face's use) and
/// its origin.
///
/// # Errors
///
/// Those of the face and face use reads.
fn outward_plane(b: &Brep, f: FaceId) -> Result<Facing> {
    let Some((n, q)) = face_plane(b, f)? else {
        return Ok(Facing::NotPlane);
    };
    let Some(fu) = face_ops::outer_faceuse(b, f)? else {
        return Ok(Facing::Unknown);
    };
    Ok(match eu::faceuse_orientation(b, fu)? {
        OrientType::Same => Facing::Plane(n, q),
        OrientType::Opposite => Facing::Plane(-n, q),
        OrientType::Unknown => Facing::Unknown,
    })
}

/// Whether every one of `points` may lie within `tol` of the plane with normal `n` through
/// `q`.
fn on_plane(points: &[[Ivl; 3]], n: Vec3, q: Vec3, tol: f64) -> bool {
    let [nx, ny, nz] = [n.x, n.y, n.z].map(Ivl::from);
    let length = (nx * nx + ny * ny + nz * nz).sqrt();
    if length.lo <= 0.0 || length.lo.is_nan() {
        return false;
    }
    points.iter().all(|[x, y, z]| {
        let d =
            ((*x - Ivl::from(q.x)) * nx + (*y - Ivl::from(q.y)) * ny + (*z - Ivl::from(q.z)) * nz)
                / length;
        d.lo <= tol && -tol <= d.hi
    })
}

/// Whether the moved plane's normal at the end of the move points the way of `n`, certified.
fn facing_same_way(moved: &PlaneWave, n: Vec3, basis: Basis) -> bool {
    let end = Ivl::from(1.0);
    let [x, y, z] = moved.normal.clone().map(|w| w.at(basis, end));
    let along = x * Ivl::from(n.x) + y * Ivl::from(n.y) + z * Ivl::from(n.z);
    along.lo > 0.0
}

/// How two edge events stand in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Together {
    /// Their scaled lengths are exactly proportional, so their zeros are the same.
    Proven,
    /// Their enclosures overlap, and nothing proves them equal.
    Maybe,
    /// Apart.
    Apart,
}

/// Whether events `a` and `b`, with the scaled lengths whose zeros they are (where they have
/// them), are at one fraction of the move. Lengths exactly proportional have the same zeros;
/// under a translation a length is `c0 + c1 t`, so lengths that are not have different ones.
fn together(
    a: (&LocalEvent, &Option<Wave>),
    b: (&LocalEvent, &Option<Wave>),
    basis: Basis,
) -> Together {
    let (x, y) = (a.0.at, b.0.at);
    let overlap = x.lo <= y.hi && y.lo <= x.hi;
    if !overlap {
        return Together::Apart;
    }
    if let (Some(w), Some(v)) = (a.1, b.1) {
        let minor = |i: usize, j: usize| -> Option<bool> {
            let [wi, wj, vi, vj] = [w.0.get(i)?, w.0.get(j)?, v.0.get(i)?, v.0.get(j)?];
            Some(ex::is_zero(&ex::sub(&mul(wi, vj)?, &mul(wj, vi)?)))
        };
        match [minor(0, 1), minor(0, 2), minor(1, 2)] {
            [Some(true), Some(true), Some(true)] => return Together::Proven,
            [Some(_), Some(_), Some(_)] if basis == Basis::Translation => return Together::Apart,
            _ => {}
        }
    }
    Together::Maybe
}

/// The weaker of two decisions.
fn weaker(a: Decision, b: Decision) -> Decision {
    let rank = |d: Decision| match d {
        Decision::Exact => 0,
        Decision::Certified => 1,
        Decision::Ambiguous => 2,
    };
    if rank(a) >= rank(b) {
        a
    } else {
        b
    }
}

/// The faces across an edge from `f`.
fn neighbours(b: &Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut out = BTreeSet::new();
    for e in face4::edges(b, f, None, false, None)? {
        out.extend(edge::faces(b, e, None)?.into_iter().filter(|&g| g != f));
    }
    Ok(out)
}

/// The faces of one loop that close at one fraction of the move (§3.2): to a point (E4)
/// when every edge of the loop vanishes there, and to an edge (E3) when every edge but two
/// that share no vertex does, so that those two meet. A closure is decided as the weakest of
/// its edges' events when their fractions are proven equal (their scaled lengths are exactly
/// proportional), and [`Decision::Ambiguous`] when only their enclosures overlap or an edge
/// of the loop is in `unmeasured` (its length is not followed).
///
/// # Errors
///
/// Those of the face and edge reads.
fn face_closures(
    b: &Brep,
    events: &[LocalEvent],
    roots: &[Option<Wave>],
    basis: Basis,
    unmeasured: &BTreeSet<EdgeId>,
) -> Result<Vec<LocalEvent>> {
    let vanishing = |i: usize| match events.get(i).map(|e| e.kind) {
        Some(EventKind::EdgeVanishes { edge }) => Some(edge),
        _ => None,
    };
    let mut faces = BTreeSet::new();
    for i in 0..events.len() {
        if let Some(e) = vanishing(i) {
            faces.extend(edge::faces(b, e, None)?);
        }
    }
    let mut out = Vec::new();
    for f in faces {
        if face4::upward_loopuses(b, f, false, None)?.len() != 1 {
            continue;
        }
        let loop_edges: BTreeSet<EdgeId> = face4::edges(b, f, None, false, None)?
            .into_iter()
            .collect_btree_set();
        let mine: Vec<usize> = (0..events.len())
            .filter(|&i| vanishing(i).is_some_and(|e| loop_edges.contains(&e)))
            .collect();
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for &i in &mine {
            let (Some(anchor), Some(anchor_root)) = (events.get(i), roots.get(i)) else {
                continue;
            };
            if used.contains(&i) {
                continue;
            }
            let mut members = vec![i];
            let mut proven = true;
            for &j in &mine {
                let (Some(other), Some(other_root)) = (events.get(j), roots.get(j)) else {
                    continue;
                };
                if j == i {
                    continue;
                }
                match together((anchor, anchor_root), (other, other_root), basis) {
                    Together::Proven => members.push(j),
                    Together::Maybe => {
                        members.push(j);
                        proven = false;
                    }
                    Together::Apart => {}
                }
            }
            let covered: BTreeSet<EdgeId> = members
                .iter()
                .filter_map(|&j| vanishing(j))
                .collect_btree_set();
            let rest: Vec<EdgeId> = loop_edges.difference(&covered).copied().collect();
            let kind = match rest[..] {
                [] => EventKind::FaceToPoint { face: f },
                [e1, e2] => {
                    let ends1 = edge::vertices(b, e1, None)?;
                    let ends2 = edge::vertices(b, e2, None)?;
                    if ends1.iter().flatten().any(|v| ends2.contains(&Some(*v))) {
                        continue;
                    }
                    EventKind::FaceToEdge { face: f }
                }
                _ => continue,
            };
            let mut at = anchor.at;
            let mut decided = anchor.decided;
            for e in members.iter().filter_map(|&j| events.get(j)) {
                at = Ivl::new(at.lo.min(e.at.lo), at.hi.max(e.at.hi));
                decided = weaker(decided, e.decided);
            }
            // a closure that rests on an edge whose length is not followed is not decided
            if !proven || loop_edges.iter().any(|e| unmeasured.contains(e)) {
                decided = Decision::Ambiguous;
            }
            used.extend(members);
            out.push(LocalEvent { kind, at, decided });
        }
    }
    Ok(out)
}

/// The fractions at which the moved plane `moved` and the fixed plane with normal `n` through
/// `q` become one plane, normals the same way (E7): exact under a translation, where the
/// normals stay and are parallel by exact signs or never; [`Decision::Ambiguous`] under a turn,
/// where a zero of the gap between them is kept when the normals' cross product's enclosures
/// all hold zero there (two conditions at once, which one sign change cannot certify). None
/// where an exact product leaves its range.
fn coplanar(moved: &PlaneWave, n: Vec3, q: Vec3, basis: Basis) -> Option<Vec<(Ivl, Decision)>> {
    let fixed = constant_vec(n);
    let nn = Wave::constant(ex::dot(n, n)?);
    let d = Wave::constant(ex::dot(n, q)?);
    let across = cross(&moved.normal, &fixed)?;
    let along = dot(&moved.normal, &fixed)?;
    // N = s n and O = s d for one s > 0 exactly when N x n = 0, N.n > 0 and O (n.n) = d (N.n)
    let gap = moved.offset.mul(&nn)?.sub(&along.mul(&d)?);
    if gap.is_constant() {
        return Some(Vec::new());
    }
    Some(match basis {
        Basis::Translation => {
            if !across
                .iter()
                .all(|w| w.is_constant() && ex::is_zero(&w.0[0]))
                || ex::sign(&along.0[0]) <= 0
            {
                return Some(Vec::new());
            }
            sign_changes(&gap, basis)
        }
        Basis::Turn { .. } => sign_changes(&gap, basis)
            .into_iter()
            .filter(|&(at, _)| {
                across.iter().all(|w| {
                    let v = w.at(basis, at);
                    v.lo <= 0.0 && 0.0 <= v.hi
                }) && along.at(basis, at).hi > 0.0
            })
            .map(|(at, _)| (at, Decision::Ambiguous))
            .collect(),
    })
}

/// Whether the edge's true length at the end of the move, `length / (D1 D2 |dir|)`, may be
/// within `tol` of zero; never where a denominator's enclosure holds zero.
fn ends_within(length: &Wave, dir: &WVec, ds: [&Wave; 2], basis: Basis, tol: f64) -> bool {
    let end = Ivl::from(1.0);
    let [dx, dy, dz] = dir.clone().map(|w| w.at(basis, end));
    let across = (dx * dx + dy * dy + dz * dz).sqrt();
    let scale = ds[0].at(basis, end) * ds[1].at(basis, end) * across;
    if scale.lo.is_nan() || scale.hi.is_nan() || (scale.lo <= 0.0 && 0.0 <= scale.hi) {
        return false;
    }
    let true_length = length.at(basis, end) / scale;
    true_length.lo <= tol && -tol <= true_length.hi
}

/// A total order of event kinds, for a deterministic report.
fn event_key(kind: &EventKind) -> (u8, u32) {
    match *kind {
        EventKind::EdgeVanishes { edge } => (0, edge.index()),
        EventKind::FaceToEdge { face } => (1, face.index()),
        EventKind::FaceToPoint { face } => (2, face.index()),
        EventKind::Cosurface { faces } => (3, faces[0].index()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::brep::p1 as bp1;

    /// The face of `b` whose plane holds `at`, and that plane.
    fn face_plane_at(b: &Brep, at: Point3) -> (FaceId, Plane) {
        bp1::faces(b, None)
            .unwrap()
            .into_iter()
            .find_map(|f| {
                let s = face_ops::surface(b, f).unwrap()?;
                let SurfaceKind::Plane(p) = s.kind() else {
                    return None;
                };
                let (n, q) = plane_parts(p);
                (n.dot(at - q).abs() < 1e-9 && on_face(b, f, at)).then(|| (f, p.clone()))
            })
            .unwrap()
    }

    /// Whether `at` is inside the box of the face's vertices (enough for boxes).
    fn on_face(b: &Brep, f: FaceId, at: Point3) -> bool {
        let vs = crate::topology::face::p4::vertices(b, f, None, false, None).unwrap();
        let ps: Vec<Point3> = vs
            .into_iter()
            .map(|v| vertex::point(b, v).unwrap())
            .collect();
        let lo = |g: fn(&Point3) -> f64| ps.iter().map(g).fold(f64::INFINITY, f64::min) - 1e-9;
        let hi = |g: fn(&Point3) -> f64| ps.iter().map(g).fold(f64::NEG_INFINITY, f64::max) + 1e-9;
        [
            (lo(|p| p.x), hi(|p| p.x), at.x),
            (lo(|p| p.y), hi(|p| p.y), at.y),
            (lo(|p| p.z), hi(|p| p.z), at.z),
        ]
        .iter()
        .all(|&(l, h, v)| l <= v && v <= h)
    }

    fn plane_at(b: &Brep, at: Point3) -> Plane {
        face_plane_at(b, at).1
    }

    #[test]
    fn a_box_corner_follows_its_moved_top() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let top = plane_at(&b, Point3::new(5.0, 5.0, 15.0));
        let east = plane_at(&b, Point3::new(10.0, 5.0, 7.5));
        let north = plane_at(&b, Point3::new(5.0, 10.0, 7.5));
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, -20.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let (track, basis) = vertex_track(&top, [&east, &north], &motion).unwrap();
        for t in [0.0, 0.25, 0.75, 1.0] {
            let p = track.at(basis, Ivl::from(t)).unwrap();
            for (got, want) in p.iter().zip([10.0, 10.0, 15.0 - 20.0 * t]) {
                assert!(
                    got.lo <= want && want <= got.hi,
                    "t = {t}: {got:?} misses {want}"
                );
                assert!(got.hi - got.lo <= 1e-12, "t = {t}: {got:?} is too wide");
            }
        }
    }

    /// The events and unclassified items of moving the box's top by `(0, 0, dz)`.
    fn box_top_moved(dz: f64) -> (Brep, EventReport) {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let top = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, dz), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top], &motion).unwrap();
        (b, report)
    }

    /// The box's four vertical edges.
    fn vertical_edges(b: &Brep) -> Vec<EdgeId> {
        let mut out: Vec<EdgeId> = bp1::edges(b, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let vs = edge::vertices(b, e, None).unwrap();
                let [Some(v), Some(w)] = vs[..] else {
                    return false;
                };
                let (p, q) = (vertex::point(b, v).unwrap(), vertex::point(b, w).unwrap());
                p.x == q.x && p.y == q.y
            })
            .collect();
        out.sort();
        out
    }

    fn assert_vanish_at(report: &EventReport, edges: &[EdgeId], t: f64) {
        let mut got: Vec<EdgeId> = report
            .events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::EdgeVanishes { edge } => Some(edge),
                _ => None,
            })
            .collect();
        got.sort();
        assert_eq!(got, edges, "{report:?}");
        for e in &report.events {
            assert!(
                e.at.lo <= t && t <= e.at.hi && e.at.hi - e.at.lo <= 1e-12,
                "{e:?} misses {t}"
            );
            assert_eq!(e.decided, Decision::Exact, "{e:?}");
        }
    }

    /// The faces of `report` that close to an edge, sorted.
    fn closing_to_edges(report: &EventReport) -> Vec<FaceId> {
        let mut out: Vec<FaceId> = report
            .events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::FaceToEdge { face } => Some(face),
                _ => None,
            })
            .collect();
        out.sort();
        out
    }

    /// The 10 x 10 x 15 box's four sides, sorted.
    fn box_sides(b: &Brep) -> Vec<FaceId> {
        let mut out: Vec<FaceId> = [(10.0, 5.0), (0.0, 5.0), (5.0, 0.0), (5.0, 10.0)]
            .into_iter()
            .map(|(x, y)| face_plane_at(b, Point3::new(x, y, 7.5)).0)
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_box_top_moved_past_the_bottom_makes_its_side_edges_vanish() {
        let (b, report) = box_top_moved(-20.0);
        assert_vanish_at(&report, &vertical_edges(&b), 0.75);
        assert!(report.unclassified.is_empty(), "{report:?}");
        // each side loses both its vertical edges there: its top and bottom edges meet
        assert_eq!(closing_to_edges(&report), box_sides(&b), "{report:?}");
    }

    #[test]
    fn a_box_top_moved_less_than_its_height_has_no_event() {
        let (_, report) = box_top_moved(-10.0);
        assert!(
            report.events.is_empty() && report.unclassified.is_empty(),
            "{report:?}"
        );
    }

    #[test]
    fn an_event_at_the_end_of_the_move_is_reported() {
        let (b, report) = box_top_moved(-15.0);
        assert_vanish_at(&report, &vertical_edges(&b), 1.0);
        assert_eq!(closing_to_edges(&report), box_sides(&b), "{report:?}");
    }

    #[test]
    fn a_vertex_of_four_faces_is_unclassified() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_pyramid(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            10.0,
        )
        .unwrap();
        let base = face_plane_at(&b, Point3::new(0.0, 0.0, 0.0)).0;
        let down = FaceMotion::new(Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[base], &down).unwrap();
        assert!(
            report.events.is_empty() && report.unclassified.is_empty(),
            "{report:?}"
        );

        // the side through (5, 0, 0) and the apex: its middle is the triangle's centroid
        let middle = Point3::new(10.0 / 3.0, 0.0, 10.0 / 3.0);
        let (side, plane) = face_plane_at(&b, middle);
        let (n, _) = plane_parts(&plane);
        let out = FaceMotion::new(n, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[side], &out).unwrap();
        assert!(
            report
                .unclassified
                .iter()
                .any(|u| matches!(u, Unclassified::VertexDegree { degree: 4, .. })),
            "{report:?}"
        );
    }

    /// The report of turning the box's top by `angle` about the line `x = 0, z = 15`.
    fn box_top_turned(angle: f64) -> (Brep, EventReport) {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let top = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let motion = FaceMotion::new(
            Vec3::ZERO,
            Point3::new(0.0, 0.0, 15.0),
            Vec3::new(0.0, 1.0, 0.0),
            angle,
        )
        .unwrap();
        let report = classify_planar(&k, &b, &[top], &motion).unwrap();
        (b, report)
    }

    /// The box's vertical edges at `x = 10`.
    fn far_vertical_edges(b: &Brep) -> Vec<EdgeId> {
        vertical_edges(b)
            .into_iter()
            .filter(|&e| {
                let Some(v) = edge::vertices(b, e, None).unwrap()[0] else {
                    return false;
                };
                vertex::point(b, v).unwrap().x == 10.0
            })
            .collect()
    }

    fn vanishing(report: &EventReport) -> Vec<(EdgeId, Ivl, Decision)> {
        let mut out: Vec<_> = report
            .events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::EdgeVanishes { edge } => Some((edge, e.at, e.decided)),
                _ => None,
            })
            .collect();
        out.sort_by_key(|x| x.0);
        out
    }

    #[test]
    fn a_box_top_turned_about_an_edge_drops_its_far_side_edges() {
        let angle = det::atan(3.0);
        let (b, report) = box_top_turned(angle);
        let want = det::atan(1.5) / angle;
        let got = vanishing(&report);
        assert_eq!(
            got.iter().map(|x| x.0).collect::<Vec<_>>(),
            far_vertical_edges(&b),
            "{report:?}"
        );
        // the turned top's own four edges have a line that turns: no closed form in L2a
        let not_closed = report
            .unclassified
            .iter()
            .filter(|u| matches!(u, Unclassified::NotClosedForm { .. }))
            .count();
        assert_eq!(not_closed, 4, "{report:?}");
        for (_, at, decided) in got {
            assert!(
                at.lo <= want && want <= at.hi && at.hi - at.lo <= 1e-12,
                "{at:?} misses {want}"
            );
            assert_eq!(decided, Decision::Certified);
        }
        // the side at x = 10 loses both its vertical edges at one fraction (their scaled
        // lengths are the same wave): its top edge comes down onto its bottom edge. That top
        // edge is the turned top's own, whose length L2 does not follow, so the closure is
        // not decided
        let east = face_plane_at(&b, Point3::new(10.0, 5.0, 7.5)).0;
        assert_eq!(closing_to_edges(&report), vec![east], "{report:?}");
        for e in report
            .events
            .iter()
            .filter(|e| e.kind == (EventKind::FaceToEdge { face: east }))
        {
            assert!(
                e.at.lo <= want && want <= e.at.hi && e.at.hi - e.at.lo <= 1e-12,
                "{e:?}"
            );
            assert_eq!(e.decided, Decision::Ambiguous, "{e:?}");
        }
    }

    #[test]
    fn a_turn_short_of_the_event_has_none() {
        let (_, report) = box_top_turned(det::atan(1.0));
        assert!(report.events.is_empty(), "{report:?}");
        assert!(
            !report
                .unclassified
                .iter()
                .any(|u| matches!(u, Unclassified::Degenerate { .. })),
            "{report:?}"
        );
    }

    #[test]
    fn planes_that_become_parallel_are_unclassified() {
        let angle = 0.6 * std::f64::consts::PI;
        let (b, report) = box_top_turned(angle);
        let want = det::atan(1.5) / angle;
        let got = vanishing(&report);
        assert_eq!(
            got.iter().map(|x| x.0).collect::<Vec<_>>(),
            far_vertical_edges(&b),
            "{report:?}"
        );
        for (_, at, _) in &got {
            assert!(at.lo <= want && want <= at.hi, "{at:?} misses {want}");
            assert!(at.lo.is_finite() && at.hi.is_finite());
        }
        // the two far top corners leave for infinity at the quarter turn
        for e in far_vertical_edges(&b) {
            let far_top = edge::vertices(&b, e, None)
                .unwrap()
                .into_iter()
                .flatten()
                .find(|&v| vertex::point(&b, v).unwrap().z == 15.0)
                .unwrap();
            assert!(
                report
                    .unclassified
                    .contains(&Unclassified::Degenerate { vertex: far_top }),
                "{report:?}"
            );
        }
    }

    #[test]
    fn trig_roots_lists_each_root_in_order() {
        let tau = std::f64::consts::TAU;
        let roots = trig_roots([Ivl::from(0.0), Ivl::from(1.0), Ivl::from(0.0)], tau);
        assert_eq!(roots.len(), 2, "{roots:?}");
        for ((at, decided), want) in roots.iter().zip([0.25, 0.75]) {
            assert!(
                at.lo <= want && want <= at.hi && at.hi - at.lo <= 1e-12,
                "{at:?} misses {want}"
            );
            assert_eq!(*decided, Decision::Certified);
        }
    }

    #[test]
    fn a_turn_of_many_turns_answers_at_once() {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut k = Kernel::default();
            let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
            let top = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
            let m = FaceMotion::new(
                Vec3::ZERO,
                Point3::new(0.0, 0.0, 15.0),
                Vec3::new(0.0, 1.0, 0.0),
                1e17,
            )
            .unwrap();
            let _ = send.send(classify_planar(&k, &b, &[top], &m).unwrap());
        });
        let report = receive
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a turn of 1e17 rad is answered within 10 s");
        assert!(report.events.is_empty(), "{report:?}");
        assert_eq!(report.unclassified, vec![Unclassified::Motion]);
    }

    #[test]
    fn an_edge_that_ends_within_tolerance_of_zero_is_an_event() {
        // the top's z rounds: 0.1 + 1.0 is 1.1000000000000000888, so the top moved down 1.0
        // lands at 0.10000000000000009, within rounding of the bottom at 0.1, short of it
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.1), 1.0, 1.0, 1.0).unwrap();
        let top = face_plane_at(&b, Point3::new(0.5, 0.5, 1.1)).0;
        let m = FaceMotion::new(Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top], &m).unwrap();
        let edges = report
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::EdgeVanishes { .. }))
            .count();
        assert_eq!(edges, 4, "{report:?}");
        // the four sides close to an edge with them, as undecided as their edges
        assert_eq!(closing_to_edges(&report).len(), 4, "{report:?}");
        for e in &report.events {
            assert!(e.at.hi >= 1.0 - 1e-9, "{e:?}");
        }
    }

    #[test]
    fn trig_roots_certifies_a_root_of_a_small_turn() {
        // 0.3 cos(phi) + 1.1 sin(phi) - its value at 5e-4, over a turn of 1e-3: a root half way
        let angle = 1e-3;
        let (sh, ch) = det::sin_cos(0.5 * angle);
        let c0 = -(0.3 * ch + 1.1 * sh);
        let roots = trig_roots([Ivl::from(c0), Ivl::from(0.3), Ivl::from(1.1)], angle);
        assert_eq!(roots.len(), 1, "{roots:?}");
        let (at, decided) = roots[0];
        assert!(
            at.lo <= 0.5 && 0.5 <= at.hi && at.hi - at.lo <= 1e-9,
            "{at:?}"
        );
        assert_eq!(decided, Decision::Certified);
    }

    /// The events of `report` as (kind, enclosure, decision), sorted by kind.
    fn kinds(report: &EventReport) -> Vec<(EventKind, Ivl, Decision)> {
        let mut out: Vec<_> = report
            .events
            .iter()
            .map(|e| (e.kind, e.at, e.decided))
            .collect();
        out.sort_by_key(|(kind, _, _)| event_key(kind));
        out
    }

    /// The edges of `f` whose two ends have the same `coord`.
    fn edges_level_in(b: &Brep, f: FaceId, coord: fn(&Point3) -> f64) -> Vec<EdgeId> {
        let mut out: Vec<EdgeId> = face4::edges(b, f, None, false, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let vs = edge::vertices(b, e, None).unwrap();
                let [Some(v), Some(w)] = vs[..] else {
                    return false;
                };
                coord(&vertex::point(b, v).unwrap()) == coord(&vertex::point(b, w).unwrap())
            })
            .collect();
        out.sort();
        out
    }

    /// Every event is exactly at `t` and decided exactly.
    fn assert_all_exact_at(report: &EventReport, t: f64) {
        for e in &report.events {
            assert!(
                e.at.lo <= t && t <= e.at.hi && e.at.hi - e.at.lo <= 1e-12,
                "{e:?}"
            );
            assert_eq!(e.decided, Decision::Exact, "{e:?}");
        }
    }

    /// A prism 20 long in z whose section is the trapezoid with base x in [0, 10] at y = 0
    /// and top x in [4, 6] at y = 4: its band at y = 4 is 2 wide, between sides at 45 degrees.
    /// The right side moved 4 in -x moves the band's right edge 4 in -x, so its two long
    /// edges meet half way: the band closes to an edge, and its two short edges vanish.
    #[test]
    fn a_wedge_band_closes_to_an_edge() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_wedge(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            [10.0, 4.0, 20.0],
            [4.0, 6.0],
            [0.0, 20.0],
        )
        .unwrap();
        let band = face_plane_at(&b, Point3::new(5.0, 4.0, 10.0)).0;
        let right = face_plane_at(&b, Point3::new(8.0, 2.0, 10.0)).0;
        let motion = FaceMotion::new(Vec3::new(-4.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[right], &motion).unwrap();
        let short = edges_level_in(&b, band, |p| p.z);
        assert_eq!(short.len(), 2);
        let got: Vec<EventKind> = kinds(&report)
            .into_iter()
            .map(|(kind, _, _)| kind)
            .collect();
        let mut want: Vec<EventKind> = short
            .iter()
            .map(|&edge| EventKind::EdgeVanishes { edge })
            .collect();
        want.push(EventKind::FaceToEdge { face: band });
        assert_eq!(got, want, "{report:?}");
        assert_all_exact_at(&report, 0.5);
        assert!(report.unclassified.is_empty(), "{report:?}");
    }

    /// The frustum with base x and z in [0, 10] at y = 0 and top x and z in [4, 6] at y = 4:
    /// its top is 2 by 2 and its sides are at 45 degrees, so each unit of rise takes 1 off the
    /// top's half width. The top moved up 2 closes to a point half way.
    #[test]
    fn a_pyramid_frustum_top_closes_to_a_point() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_wedge(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            [10.0, 4.0, 10.0],
            [4.0, 6.0],
            [4.0, 6.0],
        )
        .unwrap();
        let top = face_plane_at(&b, Point3::new(5.0, 4.0, 5.0)).0;
        let motion = FaceMotion::new(Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top], &motion).unwrap();
        let mut edges = face4::edges(&b, top, None, false, None).unwrap();
        edges.sort();
        let got: Vec<EventKind> = kinds(&report)
            .into_iter()
            .map(|(kind, _, _)| kind)
            .collect();
        let mut want: Vec<EventKind> = edges
            .iter()
            .map(|&edge| EventKind::EdgeVanishes { edge })
            .collect();
        want.push(EventKind::FaceToPoint { face: top });
        assert_eq!(got, want, "{report:?}");
        assert_all_exact_at(&report, 0.5);
        assert!(report.unclassified.is_empty(), "{report:?}");
    }

    /// An L block 20 by 10 (x by y) with a lower step at z = 10 over x in [10, 20] and an
    /// upper top at z = 15 over x in [0, 10], the riser between them at x = 10.
    fn l_block(k: &mut Kernel) -> Brep {
        use crate::curve::curve::Curve;
        use crate::primitive::api_curves::create_line_segment;
        let section = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 10.0),
            (10.0, 10.0),
            (10.0, 15.0),
            (0.0, 15.0),
        ];
        let curves: Vec<Curve> = (0..section.len())
            .map(|i| {
                let (ax, az) = section[i];
                let (bx, bz) = section[(i + 1) % section.len()];
                Curve::from(
                    create_line_segment(Vec3::new(ax, 0.0, az), Vec3::new(bx, 0.0, bz)).unwrap(),
                )
            })
            .collect();
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        crate::sweep::api_brep::create_linear_sweep(k, &refs, Vec3::Y, 10.0, true).unwrap()
    }

    /// The lower step of [`l_block`] moved up 5 lies on the upper top's plane at the end of the
    /// move; the riser between them closes to an edge there.
    #[test]
    fn a_step_face_moved_flush_becomes_one_plane_with_its_neighbour() {
        let mut k = Kernel::default();
        let b = l_block(&mut k);
        let step = face_plane_at(&b, Point3::new(15.0, 5.0, 10.0)).0;
        let upper = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let riser = face_plane_at(&b, Point3::new(10.0, 5.0, 12.5)).0;
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[step], &motion).unwrap();
        let got: Vec<EventKind> = kinds(&report)
            .into_iter()
            .map(|(kind, _, _)| kind)
            .collect();
        let mut want: Vec<EventKind> = edges_level_in(&b, riser, |p| p.x)
            .into_iter()
            .filter(|&e| {
                let vs = edge::vertices(&b, e, None).unwrap();
                let [Some(v), Some(w)] = vs[..] else {
                    return false;
                };
                vertex::point(&b, v).unwrap().y == vertex::point(&b, w).unwrap().y
            })
            .map(|edge| EventKind::EdgeVanishes { edge })
            .collect();
        assert_eq!(want.len(), 2);
        want.push(EventKind::FaceToEdge { face: riser });
        want.push(EventKind::Cosurface {
            faces: [step, upper],
        });
        assert_eq!(got, want, "{report:?}");
        assert_all_exact_at(&report, 1.0);
        assert!(report.unclassified.is_empty(), "{report:?}");
    }

    /// The L block's riser turned by -2 about the line x = 10, z = 10 (along y), where it
    /// meets the step. Its normal +x turns to (cos phi, 0, -sin phi), and its plane holds the
    /// line, as the step's plane z = 10 does: the gap between the planes is 10 cos phi, zero at
    /// phi = -pi / 2, a fraction pi / 4 of the turn, the normals both +z there. Two conditions
    /// at once under a turn are not certified by one sign change: the event is ambiguous.
    #[test]
    fn a_riser_turned_onto_its_step_becomes_one_plane_with_it() {
        let mut k = Kernel::default();
        let b = l_block(&mut k);
        let step = face_plane_at(&b, Point3::new(15.0, 5.0, 10.0)).0;
        let riser = face_plane_at(&b, Point3::new(10.0, 5.0, 12.5)).0;
        let motion =
            FaceMotion::new(Vec3::ZERO, Point3::new(10.0, 0.0, 10.0), Vec3::Y, -2.0).unwrap();
        let report = classify_planar(&k, &b, &[riser], &motion).unwrap();
        let want = std::f64::consts::FRAC_PI_4;
        let found: Vec<&LocalEvent> = report
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Cosurface { .. }))
            .collect();
        assert_eq!(found.len(), 1, "{report:?}");
        for e in found {
            assert_eq!(
                e.kind,
                EventKind::Cosurface {
                    faces: [riser, step]
                }
            );
            assert!(
                e.at.lo <= want && want <= e.at.hi && e.at.hi - e.at.lo <= 1e-9,
                "{e:?}"
            );
            assert_eq!(e.decided, Decision::Ambiguous, "{e:?}");
        }
    }

    /// The L block of [`l_block`] made by cutting the box 20 x 10 x 15 with a box over the
    /// step: the step's face lies on the tool's bottom, whose surface normal is -z, so only
    /// the face's use turns it to +z. Moved up 5 it lies on the upper top's plane at the end
    /// of the move, both faces facing +z.
    #[test]
    fn a_step_face_cut_by_a_boolean_moved_flush_becomes_one_plane_with_its_neighbour() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 10.0, 15.0).unwrap();
        let tool = create_box(&mut k, Point3::new(10.0, -1.0, 10.0), 11.0, 12.0, 6.0).unwrap();
        let b = crate::boolean::api_brep::boolean_difference(&mut k, block, tool).unwrap();
        let step = face_plane_at(&b, Point3::new(15.0, 5.0, 10.0)).0;
        let upper = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[step], &motion).unwrap();
        let found: Vec<&LocalEvent> = report
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Cosurface { .. }))
            .collect();
        assert_eq!(found.len(), 1, "{report:?}");
        for e in found {
            assert_eq!(
                e.kind,
                EventKind::Cosurface {
                    faces: [step, upper]
                }
            );
            assert_eq!(
                (e.at.lo, e.at.hi, e.decided),
                (1.0, 1.0, Decision::Exact),
                "{e:?}"
            );
        }
    }

    /// The step moved up 4.999999999999999 stops short of the upper top by the rounding of
    /// that number: its plane is within tolerance of the upper top's at the end of the move,
    /// so they are one plane there, undecided (§3.4: "same plane within tolerance").
    #[test]
    fn a_step_face_moved_within_rounding_of_its_neighbour_is_an_ambiguous_event() {
        let mut k = Kernel::default();
        let b = l_block(&mut k);
        let step = face_plane_at(&b, Point3::new(15.0, 5.0, 10.0)).0;
        let upper = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let motion = FaceMotion::new(
            Vec3::new(0.0, 0.0, 4.999999999999999),
            Vec3::ZERO,
            Vec3::Z,
            0.0,
        )
        .unwrap();
        let report = classify_planar(&k, &b, &[step], &motion).unwrap();
        let found: Vec<&LocalEvent> = report
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Cosurface { .. }))
            .collect();
        assert_eq!(found.len(), 1, "{report:?}");
        for e in found {
            assert_eq!(
                e.kind,
                EventKind::Cosurface {
                    faces: [step, upper]
                }
            );
            assert_eq!(
                (e.at.lo, e.at.hi, e.decided),
                (1.0, 1.0, Decision::Ambiguous),
                "{e:?}"
            );
        }
    }

    /// The box's top and its side at x = 10 moved together, with the side at y = 0 (beside
    /// both) given no known orientation: that side is named once, not once for each moved
    /// face beside it.
    #[test]
    fn a_neighbour_of_two_moved_faces_is_named_once() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let top = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let east = face_plane_at(&b, Point3::new(10.0, 5.0, 7.5)).0;
        let south = face_plane_at(&b, Point3::new(5.0, 0.0, 7.5)).0;
        let fu = face_ops::outer_faceuse(&b, south).unwrap().unwrap();
        b.faceuse_mut(fu).unwrap().orientation = OrientType::Unknown;
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top, east], &motion).unwrap();
        let named = report
            .unclassified
            .iter()
            .filter(|u| **u == Unclassified::Orientation { face: south })
            .count();
        assert_eq!(named, 1, "{report:?}");
    }

    /// The box's side at x = 10 with a pocket cut into it has two loops: the top moved down
    /// past the bottom takes its vertical edges, but L2 does not follow a face of two loops,
    /// so it is named, not passed over. The other three sides close to an edge.
    #[test]
    fn a_face_of_two_loops_is_named_not_passed_over() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 15.0).unwrap();
        let tool = create_box(&mut k, Point3::new(9.0, 4.0, 6.0), 2.0, 2.0, 2.0).unwrap();
        let b = crate::boolean::api_brep::boolean_difference(&mut k, block, tool).unwrap();
        let top = face_plane_at(&b, Point3::new(5.0, 5.0, 15.0)).0;
        let east = face_plane_at(&b, Point3::new(10.0, 1.0, 1.0)).0;
        let motion = FaceMotion::new(Vec3::new(0.0, 0.0, -20.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top], &motion).unwrap();
        assert!(
            report
                .unclassified
                .contains(&Unclassified::Loops { face: east }),
            "{report:?}"
        );
        let closing = closing_to_edges(&report);
        assert_eq!(closing.len(), 3, "{report:?}");
        assert!(!closing.contains(&east), "{report:?}");
    }

    /// The band of [`a_wedge_band_closes_to_an_edge`] with one of its long edges taken as not
    /// measured: what that edge does is unknown, so the closure is not exact.
    #[test]
    fn a_closure_resting_on_an_edge_not_measured_is_ambiguous() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_wedge(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            [10.0, 4.0, 20.0],
            [4.0, 6.0],
            [0.0, 20.0],
        )
        .unwrap();
        let band = face_plane_at(&b, Point3::new(5.0, 4.0, 10.0)).0;
        let right = face_plane_at(&b, Point3::new(8.0, 2.0, 10.0)).0;
        let motion = FaceMotion::new(Vec3::new(-4.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[right], &motion).unwrap();
        let edges: Vec<LocalEvent> = report
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::EdgeVanishes { .. }))
            .cloned()
            .collect();
        assert_eq!(edges.len(), 2);
        let long = edges_level_in(&b, band, |p| p.x);
        let Some(&one_long) = long.first() else {
            panic!("the band has no long edge: {long:?}")
        };
        // both short edges as the one length -1 + 2t: proven to vanish together at 1/2
        let half = Wave([vec![-1.0], vec![2.0], Exp::new()]);
        let roots: Vec<Option<Wave>> = vec![Some(half); edges.len()];
        let unmeasured: BTreeSet<EdgeId> = [one_long].into_iter().collect();
        let closures = face_closures(&b, &edges, &roots, Basis::Translation, &unmeasured).unwrap();
        let band_closures: Vec<&LocalEvent> = closures
            .iter()
            .filter(|e| e.kind == (EventKind::FaceToEdge { face: band }))
            .collect();
        assert_eq!(band_closures.len(), 1, "{closures:?}");
        for e in band_closures {
            assert_eq!(e.decided, Decision::Ambiguous, "{e:?}");
        }
    }
}
