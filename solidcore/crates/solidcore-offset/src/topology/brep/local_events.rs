//! The topology events a rigid move of planar faces causes, and when, before anything is
//! built: step L2 of the local operation design (solidcore #3608, §3.2 to §3.4).
//!
//! Upstream: none (solidcore's own; the design is on solidcore #3608).
//!
//! | Rust | Literature |
//! |------|------------|
//! | [`vertex_track`] | a vertex of three planes as a ratio of determinants (Cramer) |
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
use crate::surface::plane::Plane;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::local_operation::FaceMotion;
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use crate::Result;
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
    #[cfg(test)]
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
        /// The faces.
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
    candidates.sort_by(f64::total_cmp);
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
/// the move (E1), and what could not be decided.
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
    let moved: BTreeSet<FaceId> = faces.iter().copied().collect();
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

    // every edge at a moved vertex
    let mut edges: BTreeSet<EdgeId> = BTreeSet::new();
    for (&v, p) in &paths {
        if !matches!(p, VertexPath::Unknown) {
            edges.extend(vertex::edges(b, v, None)?);
        }
    }
    for e in edges {
        k.check_cancelled(OP)?;
        let ends = edge::vertices(b, e, None)?;
        let [Some(v1), Some(v2)] = ends[..] else {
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
            continue;
        };
        let sides = edge::faces(b, e, None)?;
        let [g1, g2] = sides[..] else {
            continue;
        };
        if rigid1 && rigid2 && moved.contains(&g1) && moved.contains(&g2) {
            continue;
        }
        let (Some(p1), Some(p2)) = (plane_wave(g1, &mut report)?, plane_wave(g2, &mut report)?)
        else {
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
            }
        }
    }
    report.events.sort_by(|a, b| {
        a.at.lo
            .total_cmp(&b.at.lo)
            .then_with(|| event_key(&a.kind).cmp(&event_key(&b.kind)))
    });
    Ok(report)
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
            .map(|e| match e.kind {
                EventKind::EdgeVanishes { edge } => edge,
                ref other => panic!("unexpected event {other:?}"),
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

    #[test]
    fn a_box_top_moved_past_the_bottom_makes_its_side_edges_vanish() {
        let (b, report) = box_top_moved(-20.0);
        assert_vanish_at(&report, &vertical_edges(&b), 0.75);
        assert!(report.unclassified.is_empty(), "{report:?}");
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
            .map(|e| match e.kind {
                EventKind::EdgeVanishes { edge } => (edge, e.at, e.decided),
                ref other => panic!("unexpected event {other:?}"),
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
        // 1.1 - 0.1 rounds: the top lands within rounding of the bottom, short of it
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.1), 1.0, 1.0, 1.1 - 0.1).unwrap();
        let top = face_plane_at(&b, Point3::new(0.5, 0.5, 1.1)).0;
        let m =
            FaceMotion::new(Vec3::new(0.0, 0.0, -(1.1 - 0.1)), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let report = classify_planar(&k, &b, &[top], &m).unwrap();
        assert_eq!(report.events.len(), 4, "{report:?}");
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
}
