//! The mitre of two rounds of one radius rolling on one plane, or of two chamfers held at
//! every station on one plane, built section by section (#23151, #38005).
//!
//! Upstream: none (solidcore-native; the fork's mitre is `ExactMitreCurve` for cylinders,
//! [`super::exact_mitre_curve`], and the rounds' traced intersection otherwise).
//!
//! | Rust                      | Upstream |
//! |---------------------------|----------|
//! | [`section_pair`]          | none     |
//! | [`section_mitre_curve`]   | none     |
//! | [`SectionPair`]           | none     |
//! | `Station` (private)       | none     |
//! | `meet` (private)          | none     |
//! | `Leaving` (private)       | none     |
//! | `leaving` (private)       | none     |
//! | `ChordAt` (private)       | none     |
//! | `crossing_step` (private) | none     |
//! | `meet_on_chords` (private) | none    |
//! | `leaving_on_chords` (private) | none |
//!
//! A Mitre turn's edge runs from X, where the two rounds' rails cross on the face they
//! share, to S on the side edge between their other faces. Both rounds are tangent to the
//! shared face along their rails, so at X they are tangent to each other, and beside X they
//! stand `a x d / r` apart: `a` the angle the rails cross at, `x` the distance along the
//! rails and `d` the height over the face. X is a tangential intersection point, where the
//! two normals do not give a marching trace its step (`docs/generic-blend.md` [2], [34]):
//! at a kink of 0.115 degrees (`a = 2e-3`) the trace ended 6.9e-4 from X, the face of one
//! round did not close and the result was open.
//!
//! **The construction.** A round of radius `r` on a plane is the envelope of the balls of
//! radius `r` centred on its spine, a curve in the plane `r` over the shared one
//! (`docs/generic-blend.md` [37], [6]). Its points at the height `h` over the shared plane
//! are the spine's offset by `rho(h) = sqrt(r^2 - (r - h)^2)` in that plane, so two such
//! rounds meet, at each height, where the two spines' offsets by one distance cross: over
//! the bisector of the two spines, the points equally far from both, from X (`rho = 0`,
//! under the spines' crossing) to S. Where both walls stand upright on the plane, both
//! sections are quarter circles made the same way and give one height to one value of the
//! parameter across, `v`, so the mitre's point at `v` is where `S1(u1, v) = S2(u2, v)`: two
//! unknowns, whose directions `dS1/du` and `dS2/du` make the rails' angle `a` at every `v`,
//! X included. The solve is conditioned by `1 / a` along the whole mitre, where the
//! intersection's is by `1 / (a d)`.
//!
//! **Which mitres take it** is read off the two rounds' definitions before anything is
//! solved ([`section_pair`]): circular or G2 sections of one constant radius, one plane among
//! their faces, and each one's other face a plane, a cylinder or an extrusion square to it (a
//! G2 pair's also a plane or a cone leaning on it, both by one angle).
//! A round of an exact class on such faces is one too (#30357): along a line a cylinder,
//! along an arc a torus, its net one quarter circle across, as a traced round's is. Where a
//! line meets an arc 0.08 degrees off tangent the two touch at X as any such pair does. Two
//! cylinders keep their plane conic ([`super::exact_mitre_curve`]), every other pair its
//! trace.
//! G2 rounds take it too: on a plane and a wall square to it, a G2 section is one profile
//! whichever way the rail runs, the wall's curvature across a section square to the plane
//! being 0 (a straight top edge's round meets an arc's at the half disc's end). Two drafted
//! walls serve as well where both lean by one angle: a plane, or a cone about the shared
//! plane's normal, is cut by a section square to the rail in a straight line, so the wedge
//! and with it the profile is the same on both (#36224: a drafted block's top edges, G2,
//! were left open by their trace). A G2 pair whose mitre is not proved keeps its trace.
//!
//! **Chamfers held at every station** (#38005). Round the foot of a loft from a circle to a
//! polygon the walls are tangent where a crease between two of them leaves the foot, and part
//! above it. A chamfer that holds its setback `d` there runs a contact line on the foot very
//! nearly `d` inside the circle on both sides of the crease, so the two contact lines cross at
//! a small angle: 0.095 degrees for 1 mm at the foot of a loft from a circle of radius 10 to a
//! square of side 10, 10 up. Both chords at X reach from X into the walls, so the bands'
//! normals there part by that angle only, and the trace is not determined at X, as for the
//! rounds above. Whether it closed was left to its rounding (0.25 built and 0.5 did not), and
//! where it did not the chamfer was made again on one offset, 0.826 of its size wide at the
//! corners. Two such bands, on one plane and touching at X within the kernel's parallel angle
//! (`ang_tol_deg`, half a degree), take the mitre section by section; two that cross more
//! openly are traced, as before.
//!
//! A chamfer's section is the chord between its feet, straight in `v`, and one height is not
//! one value of `v` on both bands where the walls are not each other's mirror image. So the
//! mitre's point at `v1` on the first band is where `S1(u1, v1) = S2(u2, v2)` with `v2` solved
//! for too: three equations in three unknowns, whose determinant is the triple product of
//! `dS1/du`, `dS2/du` and `dS2/dv`, the rails' angle `a` times the three lengths at X and more
//! above it. At X and S `v2` must come out on the second band's side, within the corner's
//! tolerance. A pair that is not proved keeps its trace, as a G2 pair does.
//!
//! **Its ends.** The curves take the mitre's own derivatives at X and S, from the same
//! equations. A distance proved over the whole edge says nothing of the tangent at its ends,
//! and a later round along the mitre is judged there: whether the plane square to the edge
//! holds the centre of a ball as wide as both rounds. Between a rib's and a boss's foot
//! rounds of radius 2, a curve through 16 stations alone stood 1.7e-5 off the mitre and that
//! plane up to 1e-3 off the centre, so the round along it was refused (#30357).
//!
//! **What is proved.** At every station the two rounds' points agree within [`AGREE`] of
//! the part's size, and the end stations are the vertices X and S within the corner's
//! tolerance. The edge's curve and its two trims are fitted through the stations, each trim
//! held in its round's domain, and the distance between each round at its trim and the
//! edge is enclosed over the whole edge ([`proved_trim_gap`]); the stations are doubled
//! until both are proved within the corner's tolerance. A mitre of this kind that is not
//! proved is refused, naming what failed; it is not handed to the trace.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::foot_on_surface;
use super::proved_trim::{held_in_domain, proved_trim_gap};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletEdgeType, FilletGeomId, FilletVertexType};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::chamfer::ChamferDefinition;
use crate::surface::procedural_blend::exact::ExactClass;
use crate::surface::procedural_blend::{BlendRef, NetScope};
use crate::surface::surf_of_extrusion::SurfOfExtrusion;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, VertexId};

/// How closely the two rounds' points at one station must agree, as a fraction of the
/// part's size (1 + the largest coordinate at X + the mitre's length): the rounding of the
/// two evaluations and of the solve, as [`super::exact_mitre_curve`] holds its curves.
pub(super) const AGREE: f64 = 1e-12;

/// The Newton steps a station's solve may take.
const STEPS: usize = 40;

/// The most intervals the mitre is cut into.
const MOST: usize = 256;

/// One station of the mitre: its point and its parameters on the two rounds.
#[derive(Clone, Copy)]
struct Station {
    point: Point3,
    uv: [Point2; 2],
}

/// The station where the two rounds meet at their parameters across `v`, from the guesses
/// `u` of their parameters along: Gauss-Newton on `S1(u1, v1) - S2(u2, v2)` in `u1, u2`.
/// `None` where the directions along are parallel, the solve does not settle or the two
/// points stand more than `agree` apart.
fn meet(
    k: &Kernel,
    surfaces: [&Surface; 2],
    v: [f64; 2],
    mut u: [f64; 2],
    agree: f64,
) -> Result<Option<Station>> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let [s1, s2] = surfaces;
    for _ in 0..STEPS {
        k.check_cancelled(OP)?;
        let d1 = s1.evaluate(k, Point2::new(u[0], v[0]), 1, 1, flags)?;
        let d2 = s2.evaluate(k, Point2::new(u[1], v[1]), 1, 1, flags)?;
        let at = |d: &[Vec<Point3>], i: usize| d.get(i).and_then(|row| row.first()).copied();
        let (Some(p1), Some(a), Some(p2), Some(b)) =
            (at(&d1, 0), at(&d1, 1), at(&d2, 0), at(&d2, 1))
        else {
            return Ok(None);
        };
        let r = p1 - p2;
        let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
        let det = aa * bb - ab * ab;
        if det <= EFF_ZERO * aa * bb {
            return Ok(None);
        }
        // the normal equations of r + a du1 - b du2
        let (ra, rb) = (r.dot(a), r.dot(b));
        let du1 = (ab * rb - bb * ra) / det;
        let du2 = (aa * rb - ab * ra) / det;
        u = [u[0] + du1, u[1] + du2];
        if du1.abs() + du2.abs() <= 4.0 * EFF_ZERO * (1.0 + u[0].abs() + u[1].abs()) {
            let uv = [Point2::new(u[0], v[0]), Point2::new(u[1], v[1])];
            let q1 = s1.evaluate_point(k, uv[0])?;
            let q2 = s2.evaluate_point(k, uv[1])?;
            if q1.distance(q2) > agree {
                return Ok(None);
            }
            return Ok(Some(Station {
                point: (q1 + q2) * 0.5,
                uv,
            }));
        }
    }
    Ok(None)
}

/// How the mitre leaves a station ([`leaving`]): the rate of its point and those of its
/// parameters on the two rounds (`z` unused).
#[derive(Clone, Copy)]
struct Leaving {
    point: Vec3,
    uv: [Vec3; 2],
}

/// How the mitre leaves a station: the rates of its point and of its parameters on the two
/// rounds, where the parameters across run at the rates `dv`. From `S1(u1, v1) = S2(u2, v2)`
/// along the mitre, `dS1/du u1' - dS2/du u2' = dS2/dv v2' - dS1/dv v1'`, the equations
/// [`meet`] solves for its step. `None` where the directions along are parallel.
fn leaving(
    k: &Kernel,
    surfaces: [&Surface; 2],
    station: &Station,
    dv: [f64; 2],
) -> Result<Option<Leaving>> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let [s1, s2] = surfaces;
    let [uv1, uv2] = station.uv;
    let d1 = s1.evaluate(k, uv1, 1, 1, flags)?;
    let d2 = s2.evaluate(k, uv2, 1, 1, flags)?;
    let at = |d: &[Vec<Point3>], i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    let (Some(a), Some(a_across), Some(b), Some(b_across)) =
        (at(&d1, 1, 0), at(&d1, 0, 1), at(&d2, 1, 0), at(&d2, 0, 1))
    else {
        return Ok(None);
    };
    let q = b_across * dv[1] - a_across * dv[0];
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    let det = aa * bb - ab * ab;
    if det <= EFF_ZERO * aa * bb {
        return Ok(None);
    }
    let (qa, qb) = (q.dot(a), q.dot(b));
    let du = [(bb * qa - ab * qb) / det, (ab * qa - aa * qb) / det];
    Ok(Some(Leaving {
        point: a * du[0] + a_across * dv[0],
        uv: [Vec3::new(du[0], dv[0], 0.0), Vec3::new(du[1], dv[1], 0.0)],
    }))
}

/// A chamfer's surface at a parameter pair ([`ChordAt::of`]): its point and its first partials.
#[derive(Clone, Copy)]
struct ChordAt {
    point: Point3,
    along: Vec3,
    across: Vec3,
}

impl ChordAt {
    /// The chamfer `surface` at `uv`. Its section is a straight chord in `v`, so past an end of
    /// `v` (`side`: its least and greatest) it is the chord run on: a solve may step there, and
    /// the surface's own evaluation would stop at the end. `None` where the evaluation returns
    /// too few partials.
    fn of(k: &Kernel, surface: &Surface, uv: Point2, side: [f64; 2]) -> Result<Option<Self>> {
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let v = uv.y.max(side[0]).min(side[1]);
        let d = surface.evaluate(k, Point2::new(uv.x, v), 1, 1, flags)?;
        let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(point), Some(along), Some(across)) = (at(0, 0), at(1, 0), at(0, 1)) else {
            return Ok(None);
        };
        Ok(Some(Self {
            point: point + across * (uv.y - v),
            along,
            across,
        }))
    }
}

/// The step `(du1, du2, dv2)` with `gap + a.along du1 = b.along du2 + b.across dv2`, by
/// Cramer's rule. `None` where the three directions lie in one plane (the two bands' directions
/// along are parallel, or the second's plane holds the first's).
fn crossing_step(a: &ChordAt, b: &ChordAt, gap: Vec3) -> Option<[f64; 3]> {
    let normal = b.along.cross(b.across);
    let det = a.along.dot(normal);
    let size = a.along.length() * b.along.length() * b.across.length();
    // (written so that a determinant that is not a number is no step either)
    if det.abs().partial_cmp(&(EFF_ZERO * size)) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    Some([
        -gap.dot(normal) / det,
        -gap.dot(a.along.cross(b.across)) / det,
        gap.dot(a.along.cross(b.along)) / det,
    ])
}

/// [`meet`] for two chamfers: the station where the first one at its parameter across `v[0]`
/// meets the second, from the guesses `u` of their parameters along and `v[1]` of the second's
/// across, all three solved for by Newton's method. `sides` are the ends of each one's `v`.
/// `None` where the directions lie in one plane or the solve does not bring the two points
/// within `agree`.
fn meet_on_chords(
    k: &Kernel,
    surfaces: [&Surface; 2],
    sides: [[f64; 2]; 2],
    v: [f64; 2],
    u: [f64; 2],
    agree: f64,
) -> Result<Option<Station>> {
    let mut uv = [Point2::new(u[0], v[0]), Point2::new(u[1], v[1])];
    let [s1, s2] = surfaces;
    for _ in 0..STEPS {
        k.check_cancelled(OP)?;
        let (Some(a), Some(b)) = (
            ChordAt::of(k, s1, uv[0], sides[0])?,
            ChordAt::of(k, s2, uv[1], sides[1])?,
        ) else {
            return Ok(None);
        };
        let gap = a.point - b.point;
        if gap.length() <= agree {
            return Ok(Some(Station {
                point: (a.point + b.point) * 0.5,
                uv,
            }));
        }
        let Some([du1, du2, dv2]) = crossing_step(&a, &b, gap) else {
            return Ok(None);
        };
        uv = [
            Point2::new(uv[0].x + du1, uv[0].y),
            Point2::new(uv[1].x + du2, uv[1].y + dv2),
        ];
    }
    Ok(None)
}

/// [`leaving`] for two chamfers: how their mitre leaves a station where the first one's
/// parameter across runs at the rate `dv1`, the second's following from the equations of
/// [`meet_on_chords`].
fn leaving_on_chords(
    k: &Kernel,
    surfaces: [&Surface; 2],
    sides: [[f64; 2]; 2],
    station: &Station,
    dv1: f64,
) -> Result<Option<Leaving>> {
    let [s1, s2] = surfaces;
    let (Some(a), Some(b)) = (
        ChordAt::of(k, s1, station.uv[0], sides[0])?,
        ChordAt::of(k, s2, station.uv[1], sides[1])?,
    ) else {
        return Ok(None);
    };
    Ok(
        crossing_step(&a, &b, a.across * dv1).map(|[du1, du2, dv2]| Leaving {
            point: a.along * du1 + a.across * dv1,
            uv: [Vec3::new(du1, dv1, 0.0), Vec3::new(du2, dv2, 0.0)],
        }),
    )
}

/// Whether two chamfers touch at `station` within the angle `within` (radians): their normals
/// there are parallel, either way, to within it.
fn touch_at(
    k: &Kernel,
    surfaces: [&Surface; 2],
    sides: [[f64; 2]; 2],
    station: &Station,
    within: f64,
) -> Result<bool> {
    let [s1, s2] = surfaces;
    let (Some(a), Some(b)) = (
        ChordAt::of(k, s1, station.uv[0], sides[0])?,
        ChordAt::of(k, s2, station.uv[1], sides[1])?,
    ) else {
        return Ok(false);
    };
    let (n1, n2) = (a.along.cross(a.across), b.along.cross(b.across));
    let sine = n1.cross(n2).length();
    Ok(sine <= crate::math::det::sin(within) * n1.length() * n2.length())
}

/// `station` with its place across the second chamfer put on that one's side `v`, where the
/// chamfer's point there is within `tol` of the station's: an end of the mitre is an end of
/// both bands. `None` where it is farther.
fn on_side(
    k: &Kernel,
    second: &Surface,
    station: Station,
    v: f64,
    tol: f64,
) -> Result<Option<Station>> {
    let [uv1, uv2] = station.uv;
    let uv2 = Point2::new(uv2.x, v);
    let held = second.evaluate_point(k, uv2)?;
    Ok((held.distance(station.point) <= tol).then_some(Station {
        point: station.point,
        uv: [uv1, uv2],
    }))
}

const OP: &str = "blend::blend_corner::section_mitre::section_mitre_curve";

/// A refusal of a mitre that is of this kind and is not proved.
const fn refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

const NO_ENDS: &str = "two rounds meeting at an angle on one flat face: the ends of their \
                       mitre are not on the sides of both rounds";
const NO_STATION: &str = "two rounds meeting at an angle on one flat face: they do not meet \
                          at one of the mitre's sections";
const NOT_PROVED: &str = "two rounds meeting at an angle on one flat face: their mitre is \
                          not proved within the tolerance of both rounds";
const NOT_TOUCHING: &str = "two chamfers meeting on one flat face: they do not touch where \
                            their contact lines cross, and their intersection is traced";

/// Two rounds, or two chamfers held at every station, whose mitre is built section by section,
/// and the mitre's ends ([`section_pair`]).
pub struct SectionPair {
    /// S, on the side edge between the rounds' other faces.
    s: VertexId,
    /// X, the rails' crossing.
    x: VertexId,
    /// Whether the edge starts at S.
    from_s: bool,
    /// The edge's two uses, on the first round and on the second.
    eus: [EdgeuseId; 2],
    /// The two rounds.
    geoms: [FilletGeomId; 2],
    /// Their surfaces.
    surfaces: [Surface; 2],
    /// Their sections' order: 0 the chord of a chamfer held at every station, 1 circular, 2
    /// curvature-continuous.
    order: u32,
}

impl SectionPair {
    /// Whether the pair keeps its trace where its section mitre is not made: G2 rounds and
    /// chamfers held at every station. A circular pair's is made or refused.
    #[must_use]
    pub const fn keeps_trace(&self) -> bool {
        self.order != 1
    }
}

/// The plane (a point and its unit normal) that a chamfer holding its setbacks at every
/// station has as its support `flat`. The chamfer is `surface`, read by its definition, its
/// chords across `v`. `None` for any other surface.
fn held_chamfer_plane(surface: &Surface, flat: usize) -> Option<(Point3, Vec3)> {
    let Some(BlendRef::Procedural(blend)) = surface.procedural_blend() else {
        return None;
    };
    let def = blend.definition();
    let held = def
        .chamfer
        .and_then(ChamferDefinition::station_setbacks)
        .is_some();
    if !held || def.order != 0 || def.law.is_some() || def.swapped {
        return None;
    }
    let SurfaceKind::Plane(plane) = blend.support(flat)?.kind() else {
        return None;
    };
    let (origin, normal, _) = plane.is_planar();
    let length = normal.length();
    if length.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return None;
    }
    Some((origin, normal * (1.0 / length)))
}

/// Whether both surfaces are chamfers held at every station, on one plane.
fn chamfers_held_on_one_plane(surface0: &Surface, surface1: &Surface) -> bool {
    [(0, 0), (0, 1), (1, 0), (1, 1)]
        .into_iter()
        .any(|(flat0, flat1)| {
            let (Some((o0, n0)), Some((o1, n1))) = (
                held_chamfer_plane(surface0, flat0),
                held_chamfer_plane(surface1, flat1),
            ) else {
                return false;
            };
            let size = 1.0 + o0.max_dimension() + o1.max_dimension();
            n0.cross(n1).length() <= AGREE && (o1 - o0).dot(n0).abs() <= AGREE * size
        })
}

/// A round of constant radius on a plane ([`round_on_plane`]).
struct RoundOnPlane {
    /// A point of the plane.
    origin: Point3,
    /// Its unit normal.
    normal: Vec3,
    /// The round's radius.
    radius: f64,
    /// Its sections' order: 1 circular, 2 curvature-continuous.
    order: u32,
    /// How far its other face leans off square to the plane: the sine of that angle, without
    /// its sense (two walls that lean opposite ways do not meet at one parameter across, and
    /// their mitre is then not proved); 0 for a wall square to the plane.
    lean: f64,
}

/// The plane a round of constant radius rolls on with a circular or G2 section, where its
/// other face stands upright on that plane, or for a G2 section leans on it by one angle all
/// along, for the plane of support `flat`. The round is `surface`, read by its definition:
/// one kept as that, or one of an exact class (a cylinder, a torus) whose net runs along
/// its leader in `u`. `None` for any other surface.
fn round_on_plane(k: &Kernel, surface: &Surface, flat: usize) -> Result<Option<RoundOnPlane>> {
    let Some(blend) = surface.procedural_blend() else {
        return Ok(None);
    };
    let radius = match blend {
        BlendRef::Procedural(blend) => {
            let def = blend.definition();
            let [r0, r1] = def.offsets;
            let one = def.law.is_none()
                && def.chamfer.is_none()
                && !def.swapped
                && (r0 - r1).abs() <= EFF_ZERO * r0;
            one.then_some(r0)
        }
        BlendRef::Exact { round, .. } => {
            let rolled = matches!(round.class(), ExactClass::Line | ExactClass::Circle);
            (rolled && round.chamfer().is_none() && !round.leader_map().along_v)
                .then_some(round.radius())
        }
        _ => None,
    };
    // a G2 round's section on two faces square to each other is one profile whichever way
    // its rail runs on the plane: the wall's curvature across a section square to the
    // plane is 0, so two such rounds meet at one parameter across at each height, as
    // circular ones do (procedural only: the exact classes are circular)
    let order = blend.order();
    let Some(radius) = radius.filter(|r| (order == 1 || order == 2) && *r > 0.0) else {
        return Ok(None);
    };
    let (Some(floor), Some(wall)) = (blend.support(flat), blend.support(1 - flat)) else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = floor.kind() else {
        return Ok(None);
    };
    let (origin, normal, _) = plane.is_planar();
    let length = normal.length();
    if length.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let normal = normal * (1.0 / length);
    // square to the plane: a plane whose normal lies in it, or a cylinder or an extrusion
    // along its normal; leaning by one angle, for a G2 section: any other plane, or a cone
    // about the normal
    let leaning = |lean: f64| {
        if lean <= AGREE {
            Some(0.0)
        } else {
            (order == 2).then_some(lean)
        }
    };
    let square = |upright: bool| upright.then_some(0.0);
    let lean = match wall.kind() {
        SurfaceKind::Plane(other) => {
            let (_, n, _) = other.is_planar();
            leaning(n.dot(normal).abs() / n.length())
        }
        SurfaceKind::Cone(cone) => {
            let about = cone.rev.position().z_axis().cross(normal).length() <= AGREE;
            if cone.is_cylinder_class() && cone.semi_angle_deg() == 0.0 {
                square(about)
            } else {
                // a cone kept as one with no angle (a rounded knob's wall) is no cylinder: a
                // circular round on it keeps the construction it had
                let lean = crate::math::det::sin(cone.semi_angle_deg().to_radians()).abs();
                (about && order == 2).then_some(lean)
            }
        }
        SurfaceKind::SurfOfExtrusion(extrusion) => {
            let along = extrusion.extrusion_vector();
            square(along.cross(normal).length() <= AGREE * along.length())
        }
        SurfaceKind::BSpline(net) => {
            // (a G2 round, which main traced without asking, keeps its trace on an error
            // here: only a cancel passes)
            match SurfOfExtrusion::is_nurb_surface_surf_of_extrusion(k, net, 1.0) {
                Ok(Some(extrusion)) => {
                    let along = extrusion.extrusion_vector();
                    square(along.cross(normal).length() <= AGREE * along.length())
                }
                Ok(None) => None,
                Err(e) if order == 2 && !e.is_cancelled() => None,
                Err(e) => return Err(e),
            }
        }
        _ => None,
    };
    Ok(lean.map(|lean| RoundOnPlane {
        origin,
        normal,
        radius,
        order,
        lean,
    }))
}

/// Whether the mitre `mitre` is one this module builds, read off the two rounds before
/// anything is solved (module docs): a Mitre turn's edge between the rails' crossing X and
/// the side vertex S, on two rounds read by their definitions, of one constant radius with
/// circular or G2 sections (both alike), rolling on one plane, each one's other face square to
/// that plane, or for G2 sections both leaning on it by one angle; or on two chamfers held at
/// every station on one plane.
/// `None` for every other edge, which keeps its own construction.
///
/// # Errors
///
/// [`crate::error::SolidError::NotFound`] for a dangling id; those of reading the faces.
pub fn section_pair(k: &Kernel, pseudo: &FilletBrep, mitre: EdgeId) -> Result<Option<SectionPair>> {
    let Some(start) = edge::vertex(pseudo.brep(), mitre)? else {
        return Ok(None);
    };
    let Some(end) = edge::other_vertex(pseudo.brep(), mitre, Some(start))? else {
        return Ok(None);
    };
    let from_s = pseudo.fillet_vertex(start)?.vertex_type == FilletVertexType::RailXEdgeuse;
    let (s, x) = if from_s { (start, end) } else { (end, start) };
    {
        let sv = pseudo.fillet_vertex(s)?;
        let xv = pseudo.fillet_vertex(x)?;
        if sv.vertex_type != FilletVertexType::RailXEdgeuse
            || xv.vertex_type != FilletVertexType::RailXRail
            || !sv.is_processed()
            || !xv.is_processed()
        {
            return Ok(None);
        }
    }
    let Some(prim) = eu1::primary_edgeuse(pseudo.brep(), mitre)? else {
        return Ok(None);
    };
    let Some(mate) = eu1::mate(pseudo.brep(), prim)? else {
        return Ok(None);
    };
    let (Some(g0), Some(g1)) = (
        pseudo.fillet_edgeuse(prim)?.fillet_geom(),
        pseudo.fillet_edgeuse(mate)?.fillet_geom(),
    ) else {
        return Ok(None);
    };
    if g0 == g1 {
        return Ok(None);
    }
    let (Some(surface0), Some(surface1)) = (
        pseudo.geom(g0)?.fillet_surface(None)?,
        pseudo.geom(g1)?.fillet_surface(None)?,
    ) else {
        return Ok(None);
    };
    // one plane among the faces of both, their other faces at one angle to it
    let mut shared = None;
    for (flat0, flat1) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let (Some(a), Some(b)) = (
            round_on_plane(k, surface0, flat0)?,
            round_on_plane(k, surface1, flat1)?,
        ) else {
            continue;
        };
        let size = 1.0 + a.origin.max_dimension() + b.origin.max_dimension();
        if a.order == b.order
            && (a.radius - b.radius).abs() <= EFF_ZERO * a.radius
            && (a.lean - b.lean).abs() <= AGREE
            && a.normal.cross(b.normal).length() <= AGREE
            && (b.origin - a.origin).dot(a.normal).abs() <= AGREE * size
        {
            shared = Some(a.order);
            break;
        }
    }
    let order = match shared {
        Some(order) => order,
        None if chamfers_held_on_one_plane(surface0, surface1) => 0,
        None => return Ok(None),
    };
    Ok(Some(SectionPair {
        s,
        x,
        from_s,
        eus: [prim, mate],
        geoms: [g0, g1],
        surfaces: [surface0.clone(), surface1.clone()],
        order,
    }))
}

/// The mitre `mitre` of `corner` between the two bands of `pair` ([`section_pair`]), built
/// section by section and proved (module docs): the edge's curve through the stations, its
/// trims on both rounds, and X and S at the end stations.
///
/// # Errors
///
/// `Unsupported`, naming what failed, where the mitre's ends are not on the rounds' sides,
/// the rounds do not meet at a section, two chamfers do not touch at X or the curve is not
/// proved within the corner's tolerance of both rounds;
/// [`crate::error::SolidError::NotFound`] for a dangling id; those of the evaluations, the drops, the curve fits and the enclosure; cancellation.
#[allow(clippy::too_many_lines)] // one construction
pub fn section_mitre_curve(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    mitre: EdgeId,
    pair: SectionPair,
) -> Result<()> {
    let SectionPair {
        s,
        x,
        from_s,
        eus,
        geoms,
        surfaces: [surface0, surface1],
        order,
    } = pair;
    let chords = order == 0;
    // rounds kept as their definitions: each evaluates as itself here, not as its net
    let _scope = NetScope::exact(k);
    let surfaces = [&surface0, &surface1];
    let tol = corner.approx_tol_3d;
    let x_pnt = pseudo.vertex_point(x)?;
    let s_pnt = pseudo.vertex_point(s)?;
    let agree = AGREE * (1.0 + x_pnt.max_dimension() + x_pnt.distance(s_pnt));

    // X and S on each round: on its sides across, one each
    let mut at_x = [Point2::default(); 2];
    let mut at_s = [Point2::default(); 2];
    let mut sides = [[0.0; 2]; 2];
    // how near a side of its band an end's foot counts as on it, as a part of the band's width.
    // S lies on a chamfer's side to the corner's tolerance only: it is the one crossing of the
    // side edge for both bands, whose contact lines each cross it where their own wall has them
    let near = if chords {
        (tol / x_pnt.distance(s_pnt)).clamp(1e-9, 0.25)
    } else {
        1e-9
    };
    for (ii, surface) in surfaces.into_iter().enumerate() {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let (lo, hi) = (domain.min().y, domain.max().y);
        let side = |v: f64| {
            let reach = near * (hi - lo);
            if (v - lo).abs() <= reach {
                Some(lo)
            } else if (v - hi).abs() <= reach {
                Some(hi)
            } else {
                None
            }
        };
        if let Some(slot) = sides.get_mut(ii) {
            *slot = [lo, hi];
        }
        let mut found = [Point2::default(); 2];
        for (p, slot) in [x_pnt, s_pnt].into_iter().zip(&mut found) {
            let dropped =
                surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
            if !dropped.success || dropped.gap > tol {
                return Err(refused(NO_ENDS));
            }
            let Some(uv) = foot_on_surface(k, surface, p, dropped.result_uv)? else {
                return Err(refused(NO_ENDS));
            };
            let Some(v) = side(uv.y) else {
                return Err(refused(NO_ENDS));
            };
            *slot = Point2::new(uv.x, v);
        }
        let [x_uv, s_uv] = found;
        if x_uv.y == s_uv.y {
            return Err(refused(NO_ENDS));
        }
        if let (Some(x_slot), Some(s_slot)) = (at_x.get_mut(ii), at_s.get_mut(ii)) {
            *x_slot = x_uv;
            *s_slot = s_uv;
        }
    }
    let [x0, x1] = at_x;
    let [s0, s1] = at_s;
    // the station at t: 0 at X, 1 at S, the rounds' parameters across running together
    let station = |t: f64, guess: [f64; 2]| {
        let v = [x0.y + t * (s0.y - x0.y), x1.y + t * (s1.y - x1.y)];
        if chords {
            meet_on_chords(k, surfaces, sides, v, guess, agree)
        } else {
            meet(k, surfaces, v, guess, agree)
        }
    };
    let between = |t: f64, a: &Station, b: &Station, ta: f64, tb: f64| {
        let w = (t - ta) / (tb - ta);
        [
            a.uv[0].x + w * (b.uv[0].x - a.uv[0].x),
            a.uv[1].x + w * (b.uv[1].x - a.uv[1].x),
        ]
    };
    let (Some(mut first), Some(mut last)) =
        (station(0.0, [x0.x, x1.x])?, station(1.0, [s0.x, s1.x])?)
    else {
        return Err(refused(NO_STATION));
    };
    if chords {
        let (Some(x_held), Some(s_held)) = (
            on_side(k, &surface1, first, x1.y, tol)?,
            on_side(k, &surface1, last, s1.y, tol)?,
        ) else {
            return Err(refused(NO_ENDS));
        };
        (first, last) = (x_held, s_held);
        if !touch_at(
            k,
            surfaces,
            sides,
            &first,
            k.tolerances.ang_tol_deg.to_radians(),
        )? {
            return Err(refused(NOT_TOUCHING));
        }
    }
    if first.point.distance(x_pnt) > tol || last.point.distance(s_pnt) > tol {
        return Err(refused(NO_ENDS));
    }

    // how the mitre leaves its two ends, as the edge runs (from S, against t)
    let dv = [s0.y - x0.y, s1.y - x1.y];
    let leaves = |station: &Station| {
        if chords {
            leaving_on_chords(k, surfaces, sides, station, dv[0])
        } else {
            leaving(k, surfaces, station, dv)
        }
    };
    let (Some(at_first), Some(at_last)) = (leaves(&first)?, leaves(&last)?) else {
        return Err(refused(NO_STATION));
    };
    let ends = |pick: &dyn Fn(&Leaving) -> Vec3| {
        if from_s {
            [pick(&at_last) * -1.0, pick(&at_first) * -1.0]
        } else {
            [pick(&at_first), pick(&at_last)]
        }
    };

    // the stations, doubled until the curves through them are proved on both rounds
    let mut count = 8;
    let (curve, uvs) = loop {
        let mut stations = vec![first];
        for ii in 1..count {
            let t = ii as f64 / count as f64;
            let prev = stations.last().copied().unwrap_or(first);
            let guess = between(t, &prev, &last, (ii - 1) as f64 / count as f64, 1.0);
            let Some(found) = station(t, guess)? else {
                return Err(refused(NO_STATION));
            };
            stations.push(found);
        }
        stations.push(last);
        // along the edge: from its start
        let ordered: Vec<(f64, Station)> = stations
            .iter()
            .enumerate()
            .map(|(ii, st)| (ii as f64 / count as f64, *st))
            .collect();
        let ordered: Vec<(f64, Station)> = if from_s {
            ordered
                .into_iter()
                .rev()
                .map(|(t, st)| (1.0 - t, st))
                .collect()
        } else {
            ordered
        };
        let through = |pick: &dyn Fn(&Station) -> Point3,
                       ends: [Vec3; 2],
                       dim: u64|
         -> Result<BSplineCurve> {
            let (params, points): (Vec<f64>, Vec<Point3>) =
                ordered.iter().map(|(t, st)| (*t, pick(st))).unzip();
            BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::ChordLength,
                dim,
                3,
                &points,
                &ends,
                None,
                false,
                Some(&params),
            )
        };
        let curve = Curve::from(through(&|st| st.point, ends(&|at| at.point), 3)?);
        let mut trims = Vec::with_capacity(2);
        for (ii, surface) in surfaces.into_iter().enumerate() {
            let mut trim = through(
                &|st| {
                    let uv = st.uv.get(ii).copied().unwrap_or_default();
                    Point3::new(uv.x, uv.y, 0.0)
                },
                ends(&|at| at.uv.get(ii).copied().unwrap_or_default()),
                2,
            )?;
            held_in_domain(&mut trim, &surface.natural_uv_domain_with_nurb(k)?)?;
            let trim = Curve::from(trim);
            let ivl = curve.natural_interval();
            if proved_trim_gap(k, surface, &trim, &curve, ivl, tol)?.is_none() {
                break;
            }
            trims.push(trim);
        }
        if let Ok(both) = <[Curve; 2]>::try_from(trims) {
            break (curve, both);
        }
        if count >= MOST {
            return Err(refused(NOT_PROVED));
        }
        count *= 2;
    };

    // S's place on the side edge, as the exact mitre notes it
    if let Some(EntityRef::Edgeuse(side_eu)) =
        pseudo.fillet_vertex(s)?.point_classification().object()
    {
        if let Some(side_edge) = eu1::edge(target, side_eu)? {
            if let Some(side_curve) = edge::curve(target, side_edge)? {
                let ivl = edge::interval(target, side_edge)?;
                let dropped = side_curve.drop_point(
                    k,
                    &ivl,
                    last.point,
                    None,
                    tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                if dropped.success {
                    pseudo
                        .fillet_vertex_mut(s)?
                        .set_original_t_param(dropped.parameter);
                }
            }
        }
    }
    set_edge_curve(pseudo.brep_mut(), mitre, Some(curve))?;
    pseudo.set_vertex_point(x, first.point)?;
    pseudo.set_vertex_point(s, last.point)?;
    let [uv0, uv1] = uvs;
    for ((eu, g), uv) in eus.into_iter().zip(geoms).zip([uv0, uv1]) {
        pseudo.set_edgeuse_uv_curve(eu, Some(uv), true, true)?;
        pseudo.geom_mut(g)?.add_side_fillet_edgeuse(eu);
    }
    pseudo
        .fillet_edge_mut(mitre)?
        .set_fillet_edge_type(FilletEdgeType::Precomputed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(along: Vec3, across: Vec3) -> ChordAt {
        ChordAt {
            point: Point3::default(),
            along,
            across,
        }
    }

    /// The step of two chamfers' solve, by hand: along x on the first and along y on the
    /// second, whose chord stands along z, a gap of (3, 4, 5) closes with 3 back along the
    /// first, 4 along the second and 5 up its chord, both then at (0, 4, 5). Two bands running
    /// one way have no step.
    #[test]
    fn crossing_step_closes_the_gap() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let gap = Vec3::new(3.0, 4.0, 5.0);
        assert_eq!(
            crossing_step(&at(x, z), &at(y, z), gap),
            Some([-3.0, 4.0, 5.0])
        );
        assert_eq!(crossing_step(&at(x, z), &at(x, z), gap), None);
    }
}
