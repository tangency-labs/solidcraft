//! Tangent rollover of a whole rail (not upstream; solidcore-native).
//!
//! A rolling ball's support on each side is a chain of faces meeting smoothly, not one face.
//! Where a face beside a round is narrower than the ball reaches and its far edge is smooth
//! (G1) to the face beyond, the ball does not leave the body there: it rolls on across that
//! edge onto the face beyond, and the face it rolled off lies wholly inside the round's band
//! (it is consumed). A concave round beside a strip whose far rim is already rounded is the
//! case: rolling on the strip's plane continued, the ball's contact lies past the strip, over
//! the rim's round, and is refused as a blend leaving its face; rolling on the rim's round, it
//! is an ordinary round between the wall and that round.
//!
//! SMLib's rollover recovery (`ProcessRollOver`) switches a rail's support where it crosses a
//! tangent edge partway along (`FilletGeomType::TangentRollover`); a rail that never touches its
//! face is a full rollover there, which upstream builds only round a cliff
//! ("Unimplemented Tangent Rollover Case", [`FilletSolver::process_full_roll_over`]). Here the
//! full tangent rollover is decided before the trace, in the round's section, where it is exact
//! ([`tangent_rollover_supports`]), and the solver rolls the ball on the face beyond from the
//! start. The same
//! section decides a lone round along a straight edge between faces each a plane or a circular
//! cylinder parallel to the edge (#15767: two joined cylinders, the ball rolling over one's
//! seam), whose section is the same all along the edge (`cylinder_rollover_supports`). It decides
//! a round of several the same way where no other round's edge meets the round's edge or a face
//! it may roll off or onto (#18411: both rims of a pocket). Any other round (one of a chain,
//! #15767) is decided from its ball's sections along its edge (the session's
//! `roll_over_tangent_edges`).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`tangent_rollover_supports`] | none (solidcore-native) |
//! | `cylinder_rollover_supports`, `cylinder_section`, `CylinderSection`, `prismatic_profile`, `prismatic_support`, `PrismaticSupport`, `Profile`, `offset_meet`, `full_span_line` (private) | none (solidcore-native) |
//! | `supports_past_unmet_strip`, `cylinder_contact_drift`, `offset_lines_meet`, `nearest_far_edge`, `FarEdgeSection`, `FarEdge`, `band_within_plane_face`, `band_within_cylinder_face`, `hull_clear_of_band`, `RolledBand` (private) | none (solidcore-native) |
//! | [`rolled_edge_point`], [`rolled_chord_radius`] | none (solidcore-native) |
//! | `carried_flat_offsets`, `flat_past_round_sides`, `CarriedFlat` (crate) | none (solidcore-native) |
//! | `flat_on_feet`, `run_on_past_far_edges` (private) | none (solidcore-native) |
//! | `section_seeds`, `SectionSeed` (crate) | none (solidcore-native) |
//! | `planar_section`, `planar_section_of_stretch`, `PlanarSection` (crate) | none (solidcore-native) |
//! | `straight_stretch`, `section_along` (private) | none (solidcore-native) |
//!
//! Deviations: none of upstream's; there is no recursion.
//!
//! [`FilletSolver::process_full_roll_over`]: crate::blend::fillet_solver::p1::FilletSolver::process_full_roll_over

use crate::blend::blend_corner::tight_corner::{edge_convexity_readonly, EdgeConvexity};
use crate::blend::chamfer_section::AskedFeet;
use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p1::{test_manifold_tangent_rollover, FilletSolver};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::knots::Side as KnotSide;
use crate::surface::procedural_blend::chamfer::ChamferDefinition;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, FaceId};

const OP: &str = "blend::fillet_tangent_rollover";

/// A face of the caller's body the roll-over reads without a surface
/// ([`BlendFailure::FaceHasNoSurface`] at the face, with the fork's status `SM_ERR`).
fn face_without_surface(face: FaceId) -> SolidError {
    Failure::new(OP, BlendFailure::FaceHasNoSurface)
        .with_status(SM_ERR)
        .at(EntityRef::Face(face))
        .into_error()
}

/// The tolerance the edges' curves are recognised as lines within.
const CURVE_TOL: f64 = 1.0e-8;

/// The sine of the angle two directions may make and still count as parallel.
const DIR_TOL: f64 = 1.0e-9;

/// A face the ball rolls onto across a smooth edge of the face beside the round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rollover {
    /// The smooth edge the ball rolls over (the far edge of the face beside the round).
    pub edge: EdgeId,
    /// The face beyond it, which the ball rolls on.
    pub face: FaceId,
    /// Whether that face's surface normal is opposite the rolled-off face's across the edge
    /// (`sm_TestManifoldTangentRollover`'s second answer): the offset changes sign.
    pub opposite_normals: bool,
    /// Whether the face beyond is a plane or a circular cylinder parallel to the filleted
    /// straight edge, so that the closed form's one section ([`tangent_rollover_supports`])
    /// is the round's section all along the edge on it too (#18411). `false` for a rollover
    /// proposed from the ball's sections.
    pub prismatic_beyond: bool,
    /// The ball rolls on `edge` itself, a sharp far edge: `face` is the face beyond it that
    /// keeps the edge, and the rolled support is the edge's pipe ([`crate::blend::edge_support`]).
    pub onto_edge: bool,
}

/// Whether two prismatic profiles lie on the same geometric surface (the same plane or the same
/// circular cylinder) within `tol`.
fn same_profile(a: Profile, b: Profile, tol: f64) -> bool {
    match (a, b) {
        (Profile::Line { n: n0, h: h0 }, Profile::Line { n: n1, h: h1 }) => {
            let dot = n0.0 * n1.0 + n0.1 * n1.1;
            if dot.is_nan() || dot.abs() < 1.0 - DIR_TOL {
                return false;
            }
            let h_aligned = if dot >= 0.0 { h1 } else { -h1 };
            (h0 - h_aligned).abs() <= tol
        }
        (
            Profile::Circle {
                c: c0, radius: r0, ..
            },
            Profile::Circle {
                c: c1, radius: r1, ..
            },
        ) => {
            let (dx, dy) = (c0.0 - c1.0, c0.1 - c1.1);
            let dc = (dx * dx + dy * dy).sqrt();
            dc <= tol && (r0 - r1).abs() <= tol
        }
        _ => false,
    }
}

/// The faces a constant round's ball rolls onto across a smooth far edge of the face on each
/// side, or `None` on a side where it touches its own face.
///
/// `filleted` is the round's edge, `faces[i]` the face of its rail `i` and `offsets[i]` the
/// solver's signed offset of that face's surface (the ball's centre lies at the face's point
/// plus its surface normal times the offset). Decided in the section across the middle of a
/// straight edge between two planes: the ball's centre is where the offset lines meet, and its
/// contact on a face is that centre's foot on the face's line. A side rolls over when the face's
/// other edge that runs the filleted edge's whole length (a straight edge parallel to it whose
/// span covers it) is tangent to the face beyond (`sm_TestManifoldTangentRollover` within
/// `tangency_tol_rad`) and the contact lies past it, by more than the body's tolerance. A
/// straight edge where a face is a circular cylinder whose axis is parallel to the edge (the
/// other a plane or such a cylinder) is decided in the same section by
/// `cylinder_rollover_supports`. A round with no such side gives `[None, None]`; any other
/// round, outside these sections, `None` (#18411: the session tells a round the closed form
/// decides from one it does not).
///
/// # Errors
///
/// Those of the topology queries, the curves' recognisers, the evaluations and the tangency
/// test; `SM_ERR` for a face of a straight edge without a surface (the planes' section,
/// `planar_section`, reads each face in turn and stops at the first that is not a plane).
pub fn tangent_rollover_supports(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    offsets: [f64; 2],
    tangency_tol_rad: f64,
) -> Result<Option<[Option<Rollover>; 2]>> {
    let none = [None, None];
    let tol = target.tolerance();
    let Some(PlanarSection {
        d,
        ends,
        m,
        x,
        y,
        n2,
        centre,
    }) = planar_section(k, target, filleted, faces, offsets)?
    else {
        return cylinder_rollover_supports(k, target, filleted, faces, offsets, tangency_tol_rad);
    };
    let to2 = |p: Point3| {
        let v = p - m;
        (v.dot(x), v.dot(y))
    };
    let mut out = none;
    let frame = [d, x, y];
    for (((slot, &(na, nb)), &offset), &face) in out.iter_mut().zip(&n2).zip(&offsets).zip(&faces) {
        // the contact: the centre's foot on the face's line
        let contact = (centre.0 - na * offset, centre.1 - nb * offset);
        let contact_dist = (contact.0 * contact.0 + contact.1 * contact.1).sqrt();
        if contact_dist.is_nan() || contact_dist <= tol {
            continue;
        }
        let u = (contact.0 / contact_dist, contact.1 / contact_dist);
        let own_profile = Profile::Line {
            n: (na, nb),
            h: 0.0,
        };
        let mut cur = face;
        let mut cur_width = 0.0;
        let mut parity = false;
        let mut last_smooth: Option<EdgeId> = None;
        let mut visited = vec![face];
        loop {
            k.check_cancelled(OP)?;
            // nearest full-span parallel edge of `cur` on the face's line past `cur_width`
            let mut next_edge: Option<(EdgeId, f64, (f64, f64))> = None;
            for e in face_p4::edges(target, cur, None, false, None)? {
                if e == filleted || Some(e) == last_smooth {
                    continue;
                }
                let Some(point) = full_span_line(
                    k,
                    target,
                    (cur, last_smooth.unwrap_or(filleted)),
                    e,
                    d,
                    ends,
                    m,
                    tol,
                )?
                else {
                    continue;
                };
                let t = to2(point);
                if (t.0 * na + t.1 * nb).abs() > tol {
                    continue;
                }
                let width = t.0 * u.0 + t.1 * u.1;
                if width.is_nan() || width <= cur_width + tol {
                    continue;
                }
                if next_edge.is_none_or(|(_, best_w, _)| width < best_w) {
                    next_edge = Some((e, width, t));
                }
            }
            let Some((e, width, t)) = next_edge else {
                if let Some(edge) = last_smooth {
                    *slot = Some(Rollover {
                        edge,
                        face: cur,
                        opposite_normals: parity,
                        prismatic_beyond: true,
                        onto_edge: false,
                    });
                }
                break;
            };
            if contact_dist <= width + tol {
                if let Some(edge) = last_smooth {
                    *slot = Some(Rollover {
                        edge,
                        face: cur,
                        opposite_normals: parity,
                        prismatic_beyond: true,
                        onto_edge: false,
                    });
                }
                break;
            }
            let (tangent, opposite_normals) =
                test_manifold_tangent_rollover(k, target, e, tangency_tol_rad)?;
            if !tangent {
                // `e` is sharp and the contact lies past it: no smooth face carries the ball here
                // (leaving the side unrolled for edge-contact rollover onto `e`)
                break;
            }
            let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != cur) else {
                break;
            };
            if visited.contains(&beyond) {
                break;
            }
            let new_parity = parity != opposite_normals;
            // the face beyond must carry the ball: its offset by the ball's offset (signed by the
            // normals across the edge) may not fold across the edge, or no ball rolls on it (a
            // convex round larger than the convex round beyond); the side is then left to the
            // refusals as before
            let offset_beyond = if new_parity { -offset } else { offset };
            let far_point = m + x * t.0 + y * t.1;
            if offset_folds(k, target, beyond, far_point, d, offset_beyond)? {
                break;
            }
            let beyond_profile = prismatic_profile(k, target, beyond, far_point, m, frame, tol)?;
            if beyond_profile.is_some_and(|bp| same_profile(own_profile, bp, tol)) {
                cur = beyond;
                cur_width = width;
                parity = new_parity;
                last_smooth = Some(e);
                visited.push(beyond);
                continue;
            }
            *slot = Some(Rollover {
                edge: e,
                face: beyond,
                opposite_normals: new_parity,
                prismatic_beyond: beyond_profile.is_some(),
                onto_edge: false,
            });
            break;
        }
    }
    Ok(Some(out))
}

/// A constant round's section across the middle of a straight edge between two planes, in
/// closed form ([`planar_section`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PlanarSection {
    /// The edge's unit direction.
    pub d: Vec3,
    /// The edge's ends.
    pub ends: [Point3; 2],
    /// The edge's middle, the section's origin.
    pub m: Point3,
    /// The section's x axis: the first face's surface normal there, square to the edge.
    pub x: Vec3,
    /// The section's y axis, `d x x`.
    pub y: Vec3,
    /// Each face's surface normal in the section's frame.
    pub n2: [(f64, f64); 2],
    /// The ball's centre in the section's frame, where the offset lines meet.
    pub centre: (f64, f64),
}

impl PlanarSection {
    /// The ball's contact on face `rail`'s plane (the centre's foot on its line), in space,
    /// for the offset `offset` of that face; `None` for a rail other than 0 or 1.
    pub(crate) fn contact(&self, rail: usize, offset: f64) -> Option<Point3> {
        let &(na, nb) = self.n2.get(rail)?;
        let c = (self.centre.0 - na * offset, self.centre.1 - nb * offset);
        Some(self.m + self.x * c.0 + self.y * c.1)
    }
}

/// A chamfer kept as its own flat past a crease ([`carried_flat_offsets`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CarriedFlat {
    /// The signed offsets from the two faces it runs on, from each one's surface normal as the
    /// rolled solver keeps them, whose point's feet are where the flat meets those faces.
    pub offsets: [f64; 2],
    /// The same offsets, each positive towards the other face's foot (the sign a chamfer's
    /// definition takes, `ChamferDefinition::of_offsets`): one is negative where the point lies
    /// outside the wedge, in a sharp corner with one leg much shorter than the other.
    pub into_wedge: [f64; 2],
    /// The angle (radians) between the two faces inside the wedge the flat cuts across.
    pub wedge: f64,
}

/// A chamfer of signed offsets `offsets` on `faces` along the straight edge `filleted`, both faces
/// planes, rolled as `rollovers` says onto planes past far edges of its faces, kept as its own
/// flat: the line through its two contacts on `faces`, each face carried on past its far edge,
/// run on until it meets each face it lies on once rolled ([`CarriedFlat`]).
///
/// A ball rolled onto a face beyond keeps its offset from that face, and its section there is
/// another flat; these offsets keep the chamfer's (tangency-labs/solidcraft#42206).
///
/// `None` where the section is not one of planes, a face beyond is not a plane, the flat runs
/// along a face it lies on or meets a face beyond outside it (no further on than the edge rolled
/// over, or past the face's nearest other side parallel to the filleted edge, or the face has no
/// such side), the two faces are parallel, or an offset would change sides.
///
/// # Errors
///
/// Those of [`planar_section`], [`prismatic_profile`] and the evaluations.
pub(crate) fn carried_flat_offsets(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    offsets: [f64; 2],
    rollovers: &[Option<Rollover>; 2],
) -> Result<Option<CarriedFlat>> {
    let Some(PlanarSection {
        d,
        m,
        x,
        y,
        n2,
        centre,
        ..
    }) = planar_section(k, target, filleted, faces, offsets)?
    else {
        return Ok(None);
    };
    let tol = target.tolerance();
    let to2 = |p: Point3| {
        let v = p - m;
        (v.dot(x), v.dot(y))
    };
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    // the flat: through each face's contact, the foot of the section's centre on its line
    let [c0, c1] = [0, 1].map(|rail| {
        let (n, offset) = (n2.get(rail).copied(), offsets.get(rail).copied());
        n.zip(offset)
            .map(|(n, o)| (centre.0 - n.0 * o, centre.1 - n.1 * o))
    });
    let (Some(a), Some(b)) = (c0, c1) else {
        return Ok(None);
    };
    let along = (b.0 - a.0, b.1 - a.1);
    let length = dot(along, along).sqrt();
    if length.is_nan() || length <= tol {
        return Ok(None);
    }
    // each rail's face once rolled (its unit normal and its line's `h`, `n . q = h`), the rail's
    // offset from it, and the flat's foot on it
    let mut supports = [((0.0, 0.0), 0.0, 0.0, (0.0, 0.0)); 2];
    for (((support, &n), &offset), rollover) in
        supports.iter_mut().zip(&n2).zip(&offsets).zip(rollovers)
    {
        let Some(r) = rollover else {
            *support = (n, 0.0, offset, (0.0, 0.0));
            continue;
        };
        let Some(curve) = edge::curve(target, r.edge)? else {
            return Ok(None);
        };
        let far = curve.evaluate_point(k, edge::interval(target, r.edge)?.evaluate(0.5))?;
        let Some(Profile::Line { n: beyond, h }) =
            prismatic_profile(k, target, r.face, far, m, [d, x, y], tol)?
        else {
            return Ok(None);
        };
        let offset = if r.opposite_normals { -offset } else { offset };
        *support = (beyond, h, offset, to2(far));
    }
    let mut feet = [(0.0, 0.0); 2];
    for ((foot, &(n, h, _, far)), rollover) in feet.iter_mut().zip(&supports).zip(rollovers) {
        let rate = dot(n, along);
        if rate.is_nan() || rate.abs() <= DIR_TOL * length {
            return Ok(None);
        }
        let t = (h - dot(n, a)) / rate;
        *foot = (a.0 + along.0 * t, a.1 + along.1 * t);
        let Some(r) = rollover else {
            continue;
        };
        // the face beyond runs on from the far edge away from the filleted edge (the section's
        // origin), along its line, as far as its nearest other side parallel to the filleted
        // edge: the foot must lie on it, past the far edge and short of that side
        let mut on = (-n.1, n.0);
        if dot(on, far) < 0.0 {
            on = (-on.0, -on.1);
        }
        let along_face = |p: (f64, f64)| dot(on, (p.0 - far.0, p.1 - far.1));
        let mut width = f64::INFINITY;
        for e in face_p4::edges(target, r.face, None, false, None)? {
            if e == r.edge {
                continue;
            }
            let Some(curve) = edge::curve(target, e)? else {
                continue;
            };
            let Some((point, vector)) = curve.is_line(k, 3, CURVE_TOL)? else {
                continue;
            };
            let Ok(direction) = vector.unitize() else {
                continue;
            };
            let side = along_face(to2(point));
            if d.cross(direction).length() <= DIR_TOL && side > tol {
                width = width.min(side);
            }
        }
        let past = along_face(*foot);
        if !(width.is_finite() && past > tol && past < width - tol) {
            return Ok(None);
        }
    }
    let [(n, _, first, _), (o, _, second, _)] = supports;
    Ok(flat_on_feet([n, o], feet, [first, second]))
}

/// The chamfer between the feet `feet` on two faces of unit normals `normals` there, in the
/// section: the offsets of the point on both faces' normals at the feet ([`CarriedFlat`]). `None`
/// where the normals are parallel or an offset is not on the side of its one in `was`.
fn flat_on_feet(
    normals: [(f64, f64); 2],
    feet: [(f64, f64); 2],
    was: [f64; 2],
) -> Option<CarriedFlat> {
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let ([n, o], [p, q], [first, second]) = (normals, feet, was);
    // the point on both faces' normals at the feet: p + s n = q + t o
    let turn = cross(n, o);
    if turn.is_nan() || turn.abs() <= DIR_TOL {
        return None;
    }
    let gap = (q.0 - p.0, q.1 - p.1);
    let (s, t) = (cross(gap, o) / turn, cross(gap, n) / turn);
    if !(s * first > 0.0 && t * second > 0.0) {
        return None;
    }
    // each normal turned into the wedge, towards the other face's foot: the faces meet at pi less
    // the angle between them. That point lies outside the wedge where one leg is shorter than
    // the other times the wedge's cosine, so it does not tell the way in
    let (into_n, into_o) = (
        dot(n, (q.0 - p.0, q.1 - p.1)).signum(),
        dot(o, (p.0 - q.0, p.1 - q.1)).signum(),
    );
    let (inward_n, inward_o) = ((n.0 * into_n, n.1 * into_n), (o.0 * into_o, o.1 * into_o));
    let wedge = det::atan2(cross(inward_n, inward_o).abs(), -dot(inward_n, inward_o));
    Some(CarriedFlat {
        offsets: [s, t],
        into_wedge: [s * into_n, t * into_o],
        wedge,
    })
}

/// The chamfer whose flat ends at `asked` ([`FilletSolver::chamfer_asked_feet`]) along the straight edge `filleted`, between faces each a
/// plane or a circular cylinder parallel to it, where a face beside the edge is shorter than
/// the chamfer is long: the flat between its two feet, each on its own face carried on, run on until
/// it meets the face beyond that one's smooth far edge. With the sides that roll over, the
/// offsets that keep the flat there.
///
/// No offset from a round face holds a foot whose normals meet past the face's centre, so the
/// offsets `offsets` such a chamfer comes with are the straight section's. A ball of those
/// rolled onto the face beyond ([`supports_past_unmet_strip`]) cuts another, larger flat, so where
/// this flat isn't proved, `decided` stands without its rolls from such a face: the chamfer is
/// refused as too large.
///
/// Proved in the section, which is the same all along the edge: the flat crosses the face beyond
/// once from the other foot on, past the far edge; the band from there to that crossing lies in the
/// face as trimmed ([`band_within_plane_face`], [`band_within_cylinder_face`]); and the flat's
/// line doesn't cross the face rolled off, which then lies wholly past the chamfer.
///
/// # Errors
///
/// Those of the topology queries, the curves' recognisers, the evaluations, the binormals and
/// the tangency test.
pub(crate) fn flat_past_round_sides(
    k: &Kernel,
    target: &mut Brep,
    (filleted, faces): (EdgeId, [FaceId; 2]),
    offsets: [f64; 2],
    asked: AskedFeet,
    decided: [Option<Rollover>; 2],
    tangency_tol_rad: f64,
) -> Result<([Option<Rollover>; 2], Option<CarriedFlat>)> {
    let tol = target.tolerance();
    let Some(CylinderSection {
        d,
        ends,
        m,
        t_mid,
        x,
        y,
        profiles,
        ..
    }) = cylinder_section(k, target, filleted, faces, tol)?
    else {
        return Ok((decided, None));
    };
    let section = FarEdgeSection {
        filleted,
        d,
        ends,
        m,
        x,
        y,
        tol,
    };
    let run_on = match asked {
        AskedFeet::At(asked) => run_on_past_far_edges(
            k,
            target,
            &section,
            t_mid,
            faces,
            profiles,
            offsets,
            asked,
            tangency_tol_rad,
        )?,
        AskedFeet::Nowhere => None,
    };
    if let Some((rollovers, flat)) = run_on {
        return Ok((rollovers, Some(flat)));
    }
    let mut kept = decided;
    if offset_meet(profiles, offsets, (0.0, 0.0), tol).is_none() {
        for (slot, profile) in kept.iter_mut().zip(profiles) {
            if matches!(profile, Profile::Circle { .. }) {
                *slot = None;
            }
        }
    }
    Ok((kept, None))
}

/// [`flat_past_round_sides`] in the section `section`: `None` where no side's foot lies past a
/// smooth far edge of its face, or the flat isn't proved to run on there.
#[allow(clippy::too_many_arguments)]
fn run_on_past_far_edges(
    k: &Kernel,
    target: &mut Brep,
    section: &FarEdgeSection,
    t_mid: f64,
    faces: [FaceId; 2],
    profiles: [Profile; 2],
    offsets: [f64; 2],
    asked: [[f64; 2]; 2],
    tangency_tol_rad: f64,
) -> Result<Option<([Option<Rollover>; 2], CarriedFlat)>> {
    let FarEdgeSection {
        filleted,
        d,
        m,
        x,
        y,
        tol,
        ..
    } = *section;
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    let mut into = [(0.0, 0.0); 2];
    for (slot, face) in into.iter_mut().zip(faces) {
        let Some(binormal) = face_binormal(k, target, filleted, face, t_mid)? else {
            return Ok(None);
        };
        *slot = section.to2(m + binormal);
    }
    let [b0, b1] = into;
    // each foot in the section: along its face from the edge, and square to that towards the other
    let foot = |own: (f64, f64), other: (f64, f64), [along, towards]: [f64; 2]| {
        let across = dot(own, other);
        let v = (other.0 - own.0 * across, other.1 - own.1 * across);
        let wide = dot(v, v).sqrt();
        (wide > DIR_TOL).then(|| {
            let towards = towards / wide;
            (own.0 * along + v.0 * towards, own.1 * along + v.1 * towards)
        })
    };
    let [a0, a1] = asked;
    let (Some(f0), Some(f1)) = (foot(b0, b1, a0), foot(b1, b0, a1)) else {
        return Ok(None);
    };
    let feet = [f0, f1];
    if !profiles.iter().zip(feet).all(|(p, f)| p.holds(f, tol)) {
        return Ok(None);
    }
    let mut rollovers = [None, None];
    let (mut supports, mut was, mut ends) = (profiles, offsets, feet);
    let sides = faces.into_iter().zip(profiles).zip(offsets).zip(into);
    let slots = rollovers
        .iter_mut()
        .zip(&mut supports)
        .zip(&mut was)
        .zip(&mut ends);
    for ((((((face, own), offset), towards), foot), from), (((slot, support), was), end)) in
        sides.zip(feet).zip([f1, f0]).zip(slots)
    {
        let Some(far) = nearest_far_edge(k, target, section, face, own, towards)? else {
            continue;
        };
        let Some(reach) = own.travel(towards, foot, tol) else {
            return Ok(None);
        };
        if reach <= far.along + tol {
            continue;
        }
        let (tangent, opposite_normals) =
            test_manifold_tangent_rollover(k, target, far.edge, tangency_tol_rad)?;
        let other = edge::faces(target, far.edge, None)?;
        let (true, Some(&beyond)) = (tangent, other.iter().find(|&&f| f != face)) else {
            return Ok(None);
        };
        let far_point = m + x * far.point.0 + y * far.point.1;
        let Some(profile) = prismatic_profile(k, target, beyond, far_point, m, [d, x, y], tol)?
        else {
            return Ok(None);
        };
        // the flat's line, 0 at the other foot and 1 at this one
        let line = (foot.0 - from.0, foot.1 - from.1);
        let length = dot(line, line).sqrt();
        if length.is_nan() || length <= tol {
            return Ok(None);
        }
        let on = |t: f64| (from.0 + line.0 * t, from.1 + line.1 * t);
        // it doesn't come back through the face rolled off
        let on_strip = |t: f64| {
            own.travel(towards, on(t), tol)
                .is_none_or(|s| s <= far.along + tol || s >= own.round_length() - tol)
        };
        if (own.crossings(from, line).into_iter().flatten())
            .any(|t| (t - 1.0).abs() * length > tol && on_strip(t))
        {
            return Ok(None);
        }
        // and meets the face beyond first there
        let mut ahead = profile
            .crossings(from, line)
            .map(|t| t.filter(|t| *t > 0.0));
        ahead.sort_by(|a, b| {
            let at = |t: &Option<f64>| t.unwrap_or(f64::INFINITY);
            at(a).total_cmp(&at(b))
        });
        let [Some(first), _] = ahead else {
            return Ok(None);
        };
        let contact = on(first);
        let Some(normal) = profile.normal(contact) else {
            return Ok(None);
        };
        let sine = dot(normal, line).abs() / length;
        if sine.is_nan() || sine <= DIR_TOL {
            return Ok(None);
        }
        let middle = edge::interval(target, far.edge)?.evaluate(0.5);
        let Some(binormal) = face_binormal(k, target, far.edge, beyond, middle)? else {
            return Ok(None);
        };
        let run = section.to2(m + binormal);
        let past = dot((contact.0 - far.point.0, contact.1 - far.point.1), run);
        let band = RolledBand {
            far_edge: far.edge,
            far_point: far.point,
            into: run,
            reach: past,
            margin: tol + section.drift(sine),
        };
        let within = match profile {
            Profile::Line { .. } => {
                past > band.margin && band_within_plane_face(k, target, section, beyond, &band)?
            }
            Profile::Circle { .. } => {
                band_within_cylinder_face(k, target, section, beyond, profile, contact, &band)?
            }
        };
        if !within {
            return Ok(None);
        }
        *slot = Some(Rollover {
            edge: far.edge,
            face: beyond,
            opposite_normals,
            prismatic_beyond: true,
            onto_edge: false,
        });
        *support = profile;
        *was = if opposite_normals { -offset } else { offset };
        *end = contact;
    }
    if rollovers.iter().all(Option::is_none) {
        return Ok(None);
    }
    let ([p, q], [e, f]) = (supports, ends);
    let (Some(n), Some(o)) = (p.normal(e), q.normal(f)) else {
        return Ok(None);
    };
    let Some(flat) = flat_on_feet([n, o], ends, was) else {
        return Ok(None);
    };
    // each offset short of its cylinder's axis, and the setbacks a chamfer's definition takes
    let holds = supports
        .iter()
        .zip(flat.offsets)
        .all(|(p, r)| match p.offset(r) {
            Profile::Circle { radius, .. } => radius > tol,
            Profile::Line { .. } => true,
        });
    if !holds || ChamferDefinition::of_offsets(flat.into_wedge, flat.wedge).is_err() {
        return Ok(None);
    }
    Ok(Some((rollovers, flat)))
}

/// The section of the constant round of signed offsets `offsets` on `faces` across the middle
/// of the straight edge `filleted`, both faces planes: the ball's centre is where the offset
/// lines meet (the ball's centre lies at a face's point plus its surface normal times the
/// offset). `None` where the edge has no curve or is not a line, a face is not a plane or its
/// normal does not drop or is along the edge, or the faces' lines are parallel in the section.
///
/// # Errors
///
/// Those of the curve's recogniser, the evaluations and the drops; `SM_ERR` for a face without
/// a surface.
pub(crate) fn planar_section(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    offsets: [f64; 2],
) -> Result<Option<PlanarSection>> {
    let Some(curve) = edge::curve(target, filleted)?.cloned() else {
        return Ok(None);
    };
    match curve.is_line(k, 3, CURVE_TOL)? {
        Some((_, along)) => section_along(k, target, filleted, &curve, along, faces, offsets),
        None => Ok(None),
    }
}

/// [`planar_section`] of an edge that is a straight stretch of a curve that is no line. A round
/// of a bent wall's upright leaves the wall's foot on one curve (a line, an arc and a line), and
/// each edge of the foot is its own stretch of it: straight within the body's tolerance, which
/// holds the rounding of a part far from the origin too, though the curve is not. `None` also
/// where the whole curve is a line, whose section [`planar_section`] gives.
///
/// # Errors
///
/// Those of [`planar_section`].
pub(crate) fn planar_section_of_stretch(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    offsets: [f64; 2],
) -> Result<Option<PlanarSection>> {
    let Some(curve) = edge::curve(target, filleted)?.cloned() else {
        return Ok(None);
    };
    if curve.is_line(k, 3, CURVE_TOL)?.is_some() {
        return Ok(None);
    }
    match straight_stretch(
        &curve,
        &edge::interval(target, filleted)?,
        target.tolerance(),
    ) {
        Some(along) => section_along(k, target, filleted, &curve, along, faces, offsets),
        None => Ok(None),
    }
}

/// The vector between the ends of `curve`'s stretch over `interval` where the whole stretch is
/// proved to lie within `tol` of the line through them: every point of a hull that holds it
/// does, with that point's own error ([`Curve::piece_hull_points`]). `None` where it does not,
/// where the ends are no farther apart than `tol`, and for a curve without such a hull.
fn straight_stretch(curve: &Curve, interval: &Extent1d, tol: f64) -> Option<Vec3> {
    let hull = curve.piece_hull_points(interval)?;
    let (&(first, _), &(last, _)) = (hull.first()?, hull.last()?);
    let along = last - first;
    let length = along.length();
    if length.is_nan() || length <= tol {
        return None;
    }
    let u = along / length;
    hull.iter()
        .all(|&(p, error)| (p - first).cross(u).length() + error <= tol)
        .then_some(along)
}

/// [`planar_section`] across the middle of the edge `filleted`, on `curve` and straight along
/// `along`.
fn section_along(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeId,
    curve: &Curve,
    along: Vec3,
    faces: [FaceId; 2],
    offsets: [f64; 2],
) -> Result<Option<PlanarSection>> {
    let tol = target.tolerance();
    let Ok(d) = along.unitize() else {
        return Ok(None);
    };
    let ivl = edge::interval(target, filleted)?;
    let ends = [
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ];
    let m = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    // each face a plane, its surface normal at the section, square to the edge
    let mut normals = [Vec3::UNDEF; 2];
    for (normal, &face) in normals.iter_mut().zip(&faces) {
        let surface = crate::topology::face::p2::surface(target, face)?
            .ok_or_else(|| face_without_surface(face))?
            .clone_for_evaluation()?;
        if !surface.is_planar(k, tol)?.is_planar {
            return Ok(None);
        }
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let dropped =
            surface.drop_point::<NoObject>(k, m, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Ok(None);
        }
        let n = surface.evaluate_normal(k, dropped.result_uv, KnotSide::Left, KnotSide::Left)?;
        let Ok(n) = (n - d * n.dot(d)).unitize() else {
            return Ok(None);
        };
        *normal = n;
    }
    // the section's frame: x along the first face's normal, y square to it and the edge
    let x = normals[0];
    let y = d.cross(x);
    let n2 = normals.map(|n| (n.dot(x), n.dot(y)));
    // the ball's centre: n_i . p = offset_i (both face lines pass through the section origin)
    let [(a0, b0), (a1, b1)] = n2;
    let det = a0 * b1 - b0 * a1;
    if det.is_nan() || det.abs() <= DIR_TOL {
        return Ok(None);
    }
    let [o0, o1] = offsets;
    let centre = ((o0 * b1 - b0 * o1) / det, (a0 * o1 - o0 * a1) / det);
    Ok(Some(PlanarSection {
        d,
        ends,
        m,
        x,
        y,
        n2,
        centre,
    }))
}

/// The ball's contact on the plane `own` (its face and signed offset) in the round's section
/// `section`, where the other rail rolled over a smooth far edge of its face `from` onto the face
/// `onto`, `rolled` being `([from, onto], offset)` with the offset signed by `onto`'s surface
/// normal. The ball touches the plane and `onto` then, not the two planes beside the filleted
/// edge, so its contact on the plane lies elsewhere than [`PlanarSection::contact`]'s.
///
/// The centre is where the offset profiles of the plane and of `onto` (a plane or a circular
/// cylinder parallel to the edge, [`prismatic_profile`]) meet. A line and a circle meet in two
/// points, mirror images across the line square to the plane through the circle's centre. As the
/// radius grows the ball leaves the rolled-over edge and rolls on `onto` toward that mirror, where
/// the two points become one and no larger ball fits. So it never passes the mirror, and its
/// centre is the point on the rolled-over edge's side: the section's origin is put on that edge,
/// and [`offset_meet`] takes the point nearer the origin.
///
/// `None` where `onto` is another surface, `from` and `onto` share no smooth edge, or the offset
/// profiles don't meet.
///
/// # Errors
///
/// Those of [`rolled_edge_point`] and [`prismatic_profile`].
pub(crate) fn contact_beside_rolled_rail(
    k: &Kernel,
    target: &mut Brep,
    section: &PlanarSection,
    own: (FaceId, f64),
    rolled: ([FaceId; 2], f64),
    tangency_tol_rad: f64,
) -> Result<Option<Point3>> {
    let tol = target.tolerance();
    let (face, offset) = own;
    let ([from, onto], rolled_offset) = rolled;
    let PlanarSection { m, d, x, y, .. } = *section;
    let Some(origin) = rolled_edge_point(k, target, from, onto, m, tangency_tol_rad)? else {
        return Ok(None);
    };
    let frame = [d, x, y];
    let Some(plane) = prismatic_profile(k, target, face, m, origin, frame, tol)? else {
        return Ok(None);
    };
    let Some(beyond) = prismatic_profile(k, target, onto, origin, origin, frame, tol)? else {
        return Ok(None);
    };
    let meet = offset_lines_meet(plane.offset(offset), beyond.offset(rolled_offset))
        .or_else(|| offset_meet([plane, beyond], [offset, rolled_offset], (0.0, 0.0), tol));
    let Some((centre, _)) = meet else {
        return Ok(None);
    };
    Ok(plane
        .contact(offset, centre)
        .map(|c| origin + x * c.0 + y * c.1))
}

/// A face's section square to a straight edge along `d`, in the section's frame (its origin the
/// edge's middle): the line of a plane that contains the edge's direction, or the circle of a
/// circular cylinder whose axis is parallel to the edge ([`prismatic_profile`]). Either surface
/// is the same in every such section, so a round between two of them has the same section at
/// every point of its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Profile {
    /// A plane: the points `q` with `n . q = h`.
    Line {
        /// The surface's unit normal.
        n: (f64, f64),
        /// The line's signed distance from the origin along `n`.
        h: f64,
    },
    /// A circular cylinder.
    Circle {
        /// Its axis.
        c: (f64, f64),
        /// Its radius.
        radius: f64,
        /// `+1` where the surface's normal points away from the axis, `-1` where toward it.
        side: f64,
    },
}

impl Profile {
    /// Whether `q` lies on the profile within `tol`.
    fn holds(self, q: (f64, f64), tol: f64) -> bool {
        let miss = match self {
            Self::Line { n, h } => n.0 * q.0 + n.1 * q.1 - h,
            Self::Circle { c, radius, .. } => {
                let v = (q.0 - c.0, q.1 - c.1);
                (v.0 * v.0 + v.1 * v.1).sqrt() - radius
            }
        };
        miss.abs() <= tol
    }

    /// The point of the profile the ball of centre `centre` touches, the profile's surface
    /// offset by `offset` passing through `centre`: the centre's foot on a line, its radial
    /// point on a circle. `None` for a centre on a circle's axis.
    fn contact(self, offset: f64, centre: (f64, f64)) -> Option<(f64, f64)> {
        match self {
            Self::Line { n, .. } => Some((centre.0 - n.0 * offset, centre.1 - n.1 * offset)),
            Self::Circle { c, radius, .. } => {
                let v = (centre.0 - c.0, centre.1 - c.1);
                let l = (v.0 * v.0 + v.1 * v.1).sqrt();
                (l > 0.0).then(|| (c.0 + v.0 * (radius / l), c.1 + v.1 * (radius / l)))
            }
        }
    }

    /// How far along the profile from the origin (the edge's point, which the profile holds)
    /// the point `q` of it lies, in the sense the point `towards` of it lies from the origin:
    /// along a line the signed distance, round a circle the arc in that sense, in `[0, 2 pi
    /// radius)`. `None` where `towards` names no sense: within `tol` of the origin across the
    /// profile's direction there, or (on a circle) of the point opposite it.
    fn travel(self, towards: (f64, f64), q: (f64, f64), tol: f64) -> Option<f64> {
        match self {
            Self::Line { n, .. } => {
                let u = (-n.1, n.0);
                let s = towards.0 * u.0 + towards.1 * u.1;
                (s.abs() > tol).then(|| s.signum() * (q.0 * u.0 + q.1 * u.1))
            }
            Self::Circle { c, radius, .. } => {
                let angle = |p: (f64, f64)| det::atan2(p.1 - c.1, p.0 - c.0);
                let origin = angle((0.0, 0.0));
                let s = det::sin(angle(towards) - origin);
                (s.abs() * radius > tol).then(|| {
                    radius
                        * (s.signum() * (angle(q) - origin)).rem_euclid(2.0 * std::f64::consts::PI)
                })
            }
        }
    }

    /// Whether the profile, leaving the origin in the sense the point `towards` of it lies in
    /// ([`Profile::travel`]), runs along `direction` (a unit vector in the section): its unit
    /// tangent there in that sense makes an angle below 60 degrees with `direction`. `false`
    /// where `towards` names no sense, and for a non-finite value.
    fn leads_into(self, towards: (f64, f64), direction: (f64, f64), tol: f64) -> bool {
        let tangent = match self {
            Self::Line { n, .. } => {
                let u = (-n.1, n.0);
                let s = towards.0 * u.0 + towards.1 * u.1;
                if s.is_nan() || s.abs() <= tol {
                    return false;
                }
                (u.0 * s.signum(), u.1 * s.signum())
            }
            Self::Circle { c, radius, .. } => {
                let angle = |p: (f64, f64)| det::atan2(p.1 - c.1, p.0 - c.0);
                let origin = angle((0.0, 0.0));
                let s = det::sin(angle(towards) - origin);
                if s.is_nan() || s.abs() * radius <= tol {
                    return false;
                }
                // counterclockwise round the axis at the origin, turned by the sense
                let r = (-c.0 / radius, -c.1 / radius);
                (-r.1 * s.signum(), r.0 * s.signum())
            }
        };
        let cos = tangent.0 * direction.0 + tangent.1 * direction.1;
        cos > 0.5
    }

    /// The surface's unit normal at the point `q` of the profile; `None` at a circle's axis.
    fn normal(self, q: (f64, f64)) -> Option<(f64, f64)> {
        match self {
            Self::Line { n, .. } => Some(n),
            Self::Circle { c, side, .. } => {
                let v = (q.0 - c.0, q.1 - c.1);
                let l = (v.0 * v.0 + v.1 * v.1).sqrt();
                (l > 0.0).then(|| (side * v.0 / l, side * v.1 / l))
            }
        }
    }

    /// The length once round the profile: a circle's, and no end of a line.
    fn round_length(self) -> f64 {
        match self {
            Self::Line { .. } => f64::INFINITY,
            Self::Circle { radius, .. } => 2.0 * std::f64::consts::PI * radius,
        }
    }

    /// Where the line `from + t line` meets the profile, as `t`: once or never a line, twice or
    /// never a circle. A line along the profile, and one that only touches a circle within
    /// rounding, meets it nowhere.
    fn crossings(self, from: (f64, f64), line: (f64, f64)) -> [Option<f64>; 2] {
        let square = line.0 * line.0 + line.1 * line.1;
        match self {
            Self::Line { n, h } => {
                let rate = n.0 * line.0 + n.1 * line.1;
                let meets = rate.abs() > DIR_TOL * square.sqrt();
                [
                    meets.then(|| (h - n.0 * from.0 - n.1 * from.1) / rate),
                    None,
                ]
            }
            Self::Circle { c, radius, .. } => {
                let v = (from.0 - c.0, from.1 - c.1);
                let half = (v.0 * line.0 + v.1 * line.1) / square;
                let rest = (v.0 * v.0 + v.1 * v.1 - radius * radius) / square;
                let under = half * half - rest;
                if !(under > 0.0 && under.is_finite()) {
                    return [None, None];
                }
                let root = under.sqrt();
                [Some(-half - root), Some(-half + root)]
            }
        }
    }

    /// The profile's surface offset by `offset` along its normal (where the ball's centre lies):
    /// a line moved along its normal, a circle of radius `radius + side offset`.
    fn offset(self, offset: f64) -> Self {
        match self {
            Self::Line { n, h } => Self::Line { n, h: h + offset },
            Self::Circle { c, radius, side } => Self::Circle {
                c,
                radius: radius + side * offset,
                side,
            },
        }
    }
}

/// The ball's centre in a section of the round between the profiles `profiles`, of offsets
/// `offsets`: of the two points where the offset profiles meet (each pair of a line and a
/// circle, or of two circles, meets in two points, mirror images across the line through the
/// circles' centres, or square to the line through the circle's centre), the one nearer
/// `from`: the picked edge's point (the origin, held by both profiles) for a ball still on
/// its own faces, or the smooth seam's point for a ball rolling onto the face beyond. The
/// seam, not the old edge's point off that face, fixes the rolled branch. `None` for two lines
/// (the planes' closed form, [`planar_section`]), an offset circle of no radius above `tol`, offset
/// profiles that do not meet, and where the two points lie within `tol` of the same distance
/// from `from` (the starting point on the mirror: faces tangent there). With the centre, the
/// sine of the angle the offset profiles cross at there (`None` where it is not above 0).
fn offset_meet(
    profiles: [Profile; 2],
    offsets: [f64; 2],
    from: (f64, f64),
    tol: f64,
) -> Option<((f64, f64), f64)> {
    let [p0, p1] = profiles;
    let [o0, o1] = offsets;
    let (q0, q1) = (p0.offset(o0), p1.offset(o1));
    let points = match (q0, q1) {
        (Profile::Line { .. }, Profile::Line { .. }) => return None,
        (Profile::Line { n, h }, Profile::Circle { c, radius, .. })
        | (Profile::Circle { c, radius, .. }, Profile::Line { n, h }) => {
            if radius.is_nan() || radius <= tol {
                return None;
            }
            // the line's signed distance from the centre, and its foot there
            let along = h - (n.0 * c.0 + n.1 * c.1);
            if along.is_nan() || along.abs() > radius {
                return None;
            }
            let half = (radius * radius - along * along).sqrt();
            let foot = (c.0 + n.0 * along, c.1 + n.1 * along);
            let t = (-n.1, n.0);
            [
                (foot.0 + t.0 * half, foot.1 + t.1 * half),
                (foot.0 - t.0 * half, foot.1 - t.1 * half),
            ]
        }
        (
            Profile::Circle {
                c: c0, radius: r0, ..
            },
            Profile::Circle {
                c: c1, radius: r1, ..
            },
        ) => {
            if !(r0 > tol && r1 > tol) {
                return None;
            }
            let v = (c1.0 - c0.0, c1.1 - c0.1);
            let dist = (v.0 * v.0 + v.1 * v.1).sqrt();
            if dist.is_nan() || dist <= tol {
                return None;
            }
            let along = (dist * dist + r0 * r0 - r1 * r1) / (2.0 * dist);
            let across = r0 * r0 - along * along;
            if across.is_nan() || across < 0.0 {
                return None;
            }
            let half = across.sqrt();
            let u = (v.0 / dist, v.1 / dist);
            let foot = (c0.0 + u.0 * along, c0.1 + u.1 * along);
            [
                (foot.0 - u.1 * half, foot.1 + u.0 * half),
                (foot.0 + u.1 * half, foot.1 - u.0 * half),
            ]
        }
    };
    let [a, b] = points.map(|p| {
        let v = (p.0 - from.0, p.1 - from.1);
        (v.0 * v.0 + v.1 * v.1).sqrt()
    });
    let apart = (a - b).abs();
    if apart.is_nan() || apart <= tol {
        return None;
    }
    let [pa, pb] = points;
    let centre = if a < b { pa } else { pb };
    // the sine of the angle the offset profiles cross at there: a move of either profile by
    // `e` moves their meeting point by at most `e / sine`
    let normal = |q: Profile| match q {
        Profile::Line { n, .. } => Some(n),
        Profile::Circle { c, .. } => {
            let v = (centre.0 - c.0, centre.1 - c.1);
            let l = (v.0 * v.0 + v.1 * v.1).sqrt();
            (l > 0.0).then(|| (v.0 / l, v.1 / l))
        }
    };
    let (n0, n1) = (normal(q0)?, normal(q1)?);
    let sine = (n0.0 * n1.1 - n0.1 * n1.0).abs();
    if sine.is_nan() || sine <= 0.0 {
        return None;
    }
    Some((centre, sine))
}

/// Whether the whole surface a face lies on contains `point`, irrespective of the face's
/// trimmed angular domain: a seam in a cylinder or a cone does not change its support. A plane
/// or circular cylinder is read in its section square to `along`, a circular cone (the corner
/// between two drafted walls, which has no such section) by its distance from `point`.
/// `None` means the support is outside these classes.
pub(crate) fn support_contains_point(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    at: Point3,
    along: Vec3,
    point: Point3,
) -> Result<Option<bool>> {
    let tol = target.tolerance();
    if let Some(contains) = cone_contains_point(k, target, face, point, tol)? {
        return Ok(Some(contains));
    }
    let d = along.unitize()?;
    let axis = if d.x.abs() < 0.5 { Vec3::X } else { Vec3::Y };
    let x = (axis - d * axis.dot(d)).unitize()?;
    let y = d.cross(x);
    Ok(
        prismatic_profile(k, target, face, at, point, [d, x, y], tol)?
            .map(|profile| profile.holds((0.0, 0.0), tol)),
    )
}

/// Whether the circular cone `face` lies on contains `point` within `tol`. `None` for any other
/// surface, a cylinder included, and for a face without one.
///
/// # Errors
///
/// Those of the evaluation and of reading the quadric.
fn cone_contains_point(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    point: Point3,
    tol: f64,
) -> Result<Option<bool>> {
    use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    if !matches!(surface.kind(), SurfaceKind::Cone(cone) if !cone.is_cylinder()) {
        return Ok(None);
    }
    let surface = surface.clone_for_evaluation()?;
    let uv = surface.natural_uv_domain_with_nurb(k)?.mid();
    let q = match BlendQuadric::from_surface(k, &surface, uv, tol) {
        Ok(q) => q,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    if q.kind != QuadricKind::Cone {
        return Ok(None);
    }
    let distance = q.distance(point);
    Ok(distance.is_finite().then(|| distance.abs() <= tol))
}

/// The profile of `face` in the section through `m` square to the unit `d`, with axes `x` and
/// `y` ([`Profile`]), read at the point of its surface nearest `at`: its surface a circular
/// cylinder (the cylinder kind, or a surface of extrusion certified on a cylinder by its
/// implicit equation) whose axis is parallel
/// to `d` within [`DIR_TOL`], or planar within `tol` with its normal square to `d` within
/// [`DIR_TOL`]. `None` for any other surface, a face without one, or where `at` does not drop on it.
///
/// # Errors
///
/// Those of the evaluations, the drop and the planarity test; [`SolidError::Unported`] and a
/// cancellation from reading the quadric.
pub(crate) fn prismatic_profile(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    at: Point3,
    m: Point3,
    frame: [Vec3; 3],
    tol: f64,
) -> Result<Option<Profile>> {
    Ok(prismatic_support(k, target, face, at, m, frame, tol)?.map(|s| s.profile))
}

/// As [`prismatic_profile`], retaining the defining plane or cylinder in space
/// for the span check in [`cylinder_contact_drift`].
fn prismatic_support(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    at: Point3,
    m: Point3,
    [d, x, y]: [Vec3; 3],
    tol: f64,
) -> Result<Option<PrismaticSupport>> {
    use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    let surface = surface.clone_for_evaluation()?;
    // Classify by definition before the drop. An arc's extrusion is not necessarily of
    // the cylinder kind; its exact form must prove that cylinder over every Bezier patch.
    let cylinder = match surface.kind() {
        SurfaceKind::Cone(cone) => {
            if !cone.is_cylinder() {
                return Ok(None);
            }
            Some(surface.clone_for_evaluation()?)
        }
        SurfaceKind::SurfOfExtrusion(extrusion) => {
            if surface.is_planar(k, tol)?.is_planar {
                None
            } else {
                use crate::surface::cone::Cone;
                use crate::surface::implicit::{lies_on, AnalyticSupport};
                let form = extrusion.base_with_nurb(k)?;
                // The recogniser only proposes a cylinder. Its scale derives from the face's
                // tolerance; acceptance is the coefficient identity below, at rounding only.
                let scale = tol / EFF_ZERO;
                if !scale.is_finite() || scale <= 0.0 {
                    return Ok(None);
                }
                let Some(cylinder) = Cone::is_nurb_surface_cylinder(k, &form, scale)? else {
                    return Ok(None);
                };
                let candidate = crate::surface::surface::Surface::from(cylinder);
                let Some(analytic) = AnalyticSupport::of(&candidate) else {
                    return Ok(None);
                };
                if !lies_on(&form, &analytic.implicit())? {
                    return Ok(None);
                }
                Some(candidate)
            }
        }
        _ => {
            if !surface.is_planar(k, tol)?.is_planar {
                return Ok(None);
            }
            None
        }
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(None);
    }
    let to2 = |v: Vec3| (v.dot(x), v.dot(y));
    if let Some(cylinder) = cylinder {
        // The candidate has its own parametrisation. Read its geometry there, then orient
        // its radial normal by the original surface's normal at the original foot. Sharing
        // an implicit cylinder does not identify either surface's UVs or its orientation.
        let cylinder_uv = cylinder.natural_uv_domain_with_nurb(k)?.mid();
        let mut q = match BlendQuadric::from_surface(k, &cylinder, cylinder_uv, tol) {
            Ok(q) => q,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let skew = q.dir.cross(d).length();
        if q.kind != QuadricKind::Cylinder
            || q.radius.is_nan()
            || q.radius <= tol
            || skew.is_nan()
            || skew > DIR_TOL
        {
            return Ok(None);
        }
        let point = surface.evaluate_point(k, dropped.result_uv)?;
        let normal =
            surface.evaluate_normal(k, dropped.result_uv, KnotSide::Left, KnotSide::Left)?;
        q.side = 1.0;
        let alignment = q.normal(point).dot(normal);
        if !alignment.is_finite() || alignment == 0.0 {
            return Ok(None);
        }
        q.side = alignment.signum();
        return Ok(Some(PrismaticSupport {
            profile: Profile::Circle {
                c: to2(q.point - m),
                radius: q.radius,
                side: q.side,
            },
            // is_cylinder() also accepts a cone with a tiny nonzero taper.
            // The span proof needs a constant radius.
            definition:
                matches!(cylinder.kind(), SurfaceKind::Cone(c) if c.semi_angle_deg() == 0.0)
                    .then_some((q.point, q.dir)),
        }));
    }
    let n = surface.evaluate_normal(k, dropped.result_uv, KnotSide::Left, KnotSide::Left)?;
    let Ok(n) = n.unitize() else {
        return Ok(None);
    };
    let along_edge = n.dot(d).abs();
    if along_edge.is_nan() || along_edge > DIR_TOL {
        return Ok(None);
    }
    let Ok(n) = (n - d * n.dot(d)).unitize() else {
        return Ok(None);
    };
    let n = to2(n);
    let point = surface.evaluate_point(k, dropped.result_uv)?;
    let foot = to2(point - m);
    Ok(Some(PrismaticSupport {
        profile: Profile::Line {
            n,
            h: n.0 * foot.0 + n.1 * foot.1,
        },
        // A surface planar within tolerance can still have a changing normal.
        // Keep its line for the original section tests, but only a native plane
        // supplies the defining equation for the plane/cylinder span proof.
        definition: match surface.kind() {
            SurfaceKind::Plane(plane) => {
                let (origin, normal, _) = plane.is_planar();
                Some((origin, normal))
            }
            _ => None,
        },
    }))
}

/// A section of a round along a straight edge between faces each a plane or a circular
/// cylinder parallel to it, at least one a cylinder ([`cylinder_section`]).
struct CylinderSection {
    /// The edge's unit direction.
    d: Vec3,
    /// The edge's ends.
    ends: [Point3; 2],
    /// The edge's middle, the section's origin.
    m: Point3,
    /// The edge's parameter there.
    t_mid: f64,
    /// The section's axes, square to the edge and to each other.
    x: Vec3,
    /// See `x`.
    y: Vec3,
    /// Each face's profile ([`Profile`]), through the origin.
    profiles: [Profile; 2],
    /// The same with the plane or cylinder each is the section of.
    supports: [PrismaticSupport; 2],
}

/// The section across the middle of the straight edge `filleted` whose faces are each a plane
/// containing its direction or a circular cylinder whose axis is parallel to it, at least one a
/// cylinder ([`prismatic_profile`]), each holding the edge's middle within `tol`. Its x axis is
/// the unit vector square to the edge nearest the coordinate axis least along it. `None` for
/// any other edge.
///
/// # Errors
///
/// Those of the curve's recogniser, the evaluations and [`prismatic_profile`].
fn cylinder_section(
    k: &Kernel,
    target: &Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    tol: f64,
) -> Result<Option<CylinderSection>> {
    let Some(curve) = edge::curve(target, filleted)?.cloned() else {
        return Ok(None);
    };
    let Some((_, vector)) = curve.is_line(k, 3, CURVE_TOL)? else {
        return Ok(None);
    };
    let Ok(d) = vector.unitize() else {
        return Ok(None);
    };
    let ivl = edge::interval(target, filleted)?;
    let ends = [
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    ];
    let t_mid = ivl.evaluate(0.5);
    let m = curve.evaluate_point(k, t_mid)?;
    let axis = if d.x.abs() <= d.y.abs() && d.x.abs() <= d.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if d.y.abs() <= d.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let Ok(x) = (axis - d * axis.dot(d)).unitize() else {
        return Ok(None);
    };
    let y = d.cross(x);
    let mut supports = Vec::with_capacity(2);
    for &face in &faces {
        let Some(support) = prismatic_support(k, target, face, m, m, [d, x, y], tol)? else {
            return Ok(None);
        };
        if !support.profile.holds((0.0, 0.0), tol) {
            return Ok(None);
        }
        supports.push(support);
    }
    let Ok(supports) = <[PrismaticSupport; 2]>::try_from(supports) else {
        return Ok(None);
    };
    let profiles = supports.map(|s| s.profile);
    if profiles.iter().all(|p| matches!(p, Profile::Line { .. })) {
        return Ok(None);
    }
    Ok(Some(CylinderSection {
        d,
        ends,
        m,
        t_mid,
        x,
        y,
        profiles,
        supports,
    }))
}

/// [`tangent_rollover_supports`] for a straight edge between faces each a plane or a circular
/// cylinder parallel to it, at least one a cylinder ([`cylinder_section`]). Both surfaces are
/// the same in every section square to the edge, so the round's section at the edge's middle
/// is its section everywhere along it: the ball's centre is where the faces' offset profiles
/// meet ([`offset_meet`]), and its contact on a face the centre's foot on its profile. A side
/// rolls over when, of the face's other edges that run the filleted edge's whole length (a
/// straight edge parallel to it whose span covers it) and lie on its profile, the one nearest
/// the filleted edge along the profile in the sense the contact lies in ([`Profile::travel`])
/// is tangent to the face beyond (`sm_TestManifoldTangentRollover` within `tangency_tol_rad`),
/// the contact lies past it by more than the body's tolerance, and the face beyond is a plane
/// or a circular cylinder parallel to the edge too whose offset by the ball (signed by the
/// normals across the edge) does not fold across the edge there, which then holds all along
/// it. Where the offset profiles do not meet, no ball touches both faces, and a side rolls over
/// when the ball touching the other face and the face beyond its far edge does
/// ([`supports_past_unmet_strip`]). A round with no such side gives `[None, None]`; a round
/// outside the section ([`cylinder_section`]), `None`.
///
/// # Errors
///
/// Those of the topology queries, the curves' recognisers, the evaluations, the binormals and
/// the tangency test.
fn cylinder_rollover_supports(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeId,
    faces: [FaceId; 2],
    offsets: [f64; 2],
    tangency_tol_rad: f64,
) -> Result<Option<[Option<Rollover>; 2]>> {
    let none = [None, None];
    let tol = target.tolerance();
    let Some(CylinderSection {
        d,
        ends,
        m,
        t_mid,
        x,
        y,
        profiles,
        supports,
    }) = cylinder_section(k, target, filleted, faces, tol)?
    else {
        return Ok(None);
    };
    let section = FarEdgeSection {
        filleted,
        d,
        ends,
        m,
        x,
        y,
        tol,
    };
    let Some((centre, sine)) = offset_meet(profiles, offsets, (0.0, 0.0), tol) else {
        // Rolling past the strip is a chance to build, never a new way to fail: where its
        // queries fail the round goes on as before, with no rollover; a cancel or a spent
        // budget still stops it.
        return match supports_past_unmet_strip(
            k,
            target,
            &section,
            t_mid,
            faces,
            supports,
            offsets,
            tangency_tol_rad,
        ) {
            Ok(rolled) => Ok(Some(rolled)),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            Err(_) => Ok(Some(none)),
        };
    };
    let to2 = |p: Point3| section.to2(p);
    let drift = section.drift(sine);
    let mut out = none;
    for (((slot, &profile), &offset), &face) in
        out.iter_mut().zip(&profiles).zip(&offsets).zip(&faces)
    {
        let Some(contact) = profile.contact(offset, centre) else {
            continue;
        };
        let Some(reach) = profile.travel(contact, contact, tol) else {
            continue;
        };
        // the face lies on the side of the edge the contact moves to: the profile's direction at
        // the edge's point, in the contact's sense, is the face's binormal there (its normal x
        // the edge use's tangent, into the face), not the other way round the profile
        let Some(binormal) = face_binormal(k, target, filleted, face, t_mid)? else {
            continue;
        };
        if !profile.leads_into(contact, to2(m + binormal), tol) {
            continue;
        }
        // walk across any split pieces sharing `profile` until the face holding `contact` or a
        // sharp/different-surface far edge is reached
        let mut cur = face;
        let mut cur_along = 0.0;
        let mut parity = false;
        let mut last_smooth: Option<EdgeId> = None;
        let mut visited = vec![face];
        loop {
            k.check_cancelled(OP)?;
            let Some(FarEdge {
                edge: e,
                along,
                point: t,
            }) = nearest_far_edge_past(k, target, &section, cur, profile, contact, cur_along)?
            else {
                if let Some(edge) = last_smooth {
                    *slot = Some(Rollover {
                        edge,
                        face: cur,
                        opposite_normals: parity,
                        prismatic_beyond: true,
                        onto_edge: false,
                    });
                }
                break;
            };
            if reach.is_nan() || reach <= along + tol + drift {
                if let Some(edge) = last_smooth {
                    *slot = Some(Rollover {
                        edge,
                        face: cur,
                        opposite_normals: parity,
                        prismatic_beyond: true,
                        onto_edge: false,
                    });
                }
                break;
            }
            let (tangent, opposite_normals) =
                test_manifold_tangent_rollover(k, target, e, tangency_tol_rad)?;
            if !tangent {
                break;
            }
            let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != cur) else {
                break;
            };
            if visited.contains(&beyond) {
                break;
            }
            let new_parity = parity != opposite_normals;
            // the face beyond carries the ball all along the edge: a plane or a circular cylinder
            // parallel to it (the same in every section), whose offset by the ball's offset (signed
            // by the normals across the edge) does not fold across the edge
            let far_point = m + x * t.0 + y * t.1;
            let Some(beyond_profile) =
                prismatic_profile(k, target, beyond, far_point, m, [d, x, y], tol)?
            else {
                break;
            };
            let offset_beyond = if new_parity { -offset } else { offset };
            if offset_folds(k, target, beyond, far_point, d, offset_beyond)? {
                break;
            }
            if same_profile(profile, beyond_profile, tol) {
                cur = beyond;
                cur_along = along;
                parity = new_parity;
                last_smooth = Some(e);
                visited.push(beyond);
                continue;
            }
            *slot = Some(Rollover {
                edge: e,
                face: beyond,
                opposite_normals: new_parity,
                prismatic_beyond: true,
                onto_edge: false,
            });
            break;
        }
    }
    Ok(Some(out))
}

/// The section across the middle of a straight filleted edge in which its faces' far edges are
/// found ([`nearest_far_edge`]): the edge, its unit direction and ends, the section's origin (the
/// edge's middle) and axes, and the body's tolerance.
struct FarEdgeSection {
    /// The filleted edge.
    filleted: EdgeId,
    /// Its unit direction.
    d: Vec3,
    /// Its ends.
    ends: [Point3; 2],
    /// Its middle, the section's origin.
    m: Point3,
    /// The section's x axis, square to the edge.
    x: Vec3,
    /// The section's y axis, square to the edge and to `x`.
    y: Vec3,
    /// The body's tolerance.
    tol: f64,
}

impl FarEdgeSection {
    /// The point `p` in the section's frame (its offset from the origin along the axes).
    fn to2(&self, p: Point3) -> (f64, f64) {
        let v = p - self.m;
        (v.dot(self.x), v.dot(self.y))
    }

    /// A margin, to first order, for the skew the section's lines are allowed (the edge, each
    /// face's axis or plane direction, the far edge, each within `DIR_TOL` of the edge's
    /// direction), where the ball's centre is the meet of two offset profiles crossing at the
    /// angle of sine `sine`: over the edge's length each line moves at most `length DIR_TOL` in
    /// the section, the centre about twice that over `sine`, and a contact and the far edge by
    /// about that and their own line's move. It is not a strict bound (a circle's contact moves
    /// with the centre scaled by its radius over the offset one's, and near tangency the meet
    /// moves as the root of the skew), but every term is orders of magnitude under the body's
    /// tolerance it is added to.
    fn drift(&self, sine: f64) -> f64 {
        let [e0, e1] = self.ends;
        let skew = e1.distance(e0) * DIR_TOL;
        skew * (3.0 + 2.0 / sine)
    }
}

/// The nearest of `face`'s other edges that run the filleted edge's whole length (a straight edge
/// parallel to it whose span covers it, [`full_span_line`]) and lie on the face's `profile`,
/// along the profile from the filleted edge in the sense the point `towards` lies in
/// ([`Profile::travel`]) ([`FarEdge`]). `None` where the face has no such edge.
///
/// # Errors
///
/// Those of the topology queries, the curves' recognisers and the evaluations.
fn nearest_far_edge(
    k: &Kernel,
    target: &Brep,
    section: &FarEdgeSection,
    face: FaceId,
    profile: Profile,
    towards: (f64, f64),
) -> Result<Option<FarEdge>> {
    nearest_far_edge_past(k, target, section, face, profile, towards, 0.0)
}

/// Like [`nearest_far_edge`], considering only edges strictly farther along `profile` than
/// `min_along + tol`.
fn nearest_far_edge_past(
    k: &Kernel,
    target: &Brep,
    section: &FarEdgeSection,
    face: FaceId,
    profile: Profile,
    towards: (f64, f64),
    min_along: f64,
) -> Result<Option<FarEdge>> {
    let FarEdgeSection {
        filleted,
        d,
        ends,
        m,
        tol,
        ..
    } = *section;
    let mut nearest: Option<FarEdge> = None;
    for e in face_p4::edges(target, face, None, false, None)? {
        if e == filleted {
            continue;
        }
        let Some(point) = full_span_line(k, target, (face, filleted), e, d, ends, m, tol)? else {
            continue;
        };
        let t = section.to2(point);
        if !profile.holds(t, tol) {
            continue;
        }
        let Some(along) = profile.travel(towards, t, tol) else {
            continue;
        };
        if along > min_along + tol && nearest.is_none_or(|n| along < n.along) {
            nearest = Some(FarEdge {
                edge: e,
                along,
                point: t,
            });
        }
    }
    Ok(nearest)
}

/// A face's far edge along its profile ([`nearest_far_edge`]).
#[derive(Debug, Clone, Copy)]
struct FarEdge {
    /// The edge.
    edge: EdgeId,
    /// How far along the face's profile from the filleted edge it lies.
    along: f64,
    /// Its point in the section.
    point: (f64, f64),
}

/// Where two offset profiles that are both lines meet (`n_i . q = h_i`), with the sine of the
/// angle they cross at; `None` for any other pair, and for parallel lines.
fn offset_lines_meet(q0: Profile, q1: Profile) -> Option<((f64, f64), f64)> {
    let (Profile::Line { n: (a0, b0), h: h0 }, Profile::Line { n: (a1, b1), h: h1 }) = (q0, q1)
    else {
        return None;
    };
    let det = a0 * b1 - b0 * a1;
    if det.is_nan() || det.abs() <= DIR_TOL {
        return None;
    }
    let centre = ((h0 * b1 - b0 * h1) / det, (a0 * h1 - h0 * a1) / det);
    Some((centre, det.abs()))
}

/// The sides of a round in the prismatic section ([`cylinder_section`]) whose face's offset
/// profile does not meet the other face's ([`offset_meet`] finds no ball): no ball touches both
/// faces' surfaces there, and a ball that touches the other face rolls past this face onto the
/// face beyond its far edge. A side rolls over when its face's nearest other edge that runs the
/// filleted edge's whole length, along its profile in the sense of the face (its binormal at the
/// filleted edge, [`face_binormal`]), is tangent to the face beyond
/// (`sm_TestManifoldTangentRollover` within `tangency_tol_rad`), the face beyond is a plane or
/// circular cylinder parallel to the edge whose offset by the ball (signed by the normals
/// across the edge) does not fold, the other face is a plane, and the ball between those
/// supports' offsets touches the face beyond past the far edge by more than the body's
/// tolerance and the other face on its side of the filleted edge, and
/// the band between the far edge and that contact, all along the filleted edge, is proved
/// within the face beyond as trimmed ([`band_within_plane_face`] or
/// [`band_within_cylinder_face`]: a lone round's rollover decided here is not proved again
/// after the trace). The face rolled off then lies wholly
/// inside the round's band, as for a contact past the far edge ([`cylinder_rollover_supports`]).
/// A cylindrical other face or a contact not proved on the face beyond (past its own far
/// edge: the ball would need a further face, which this closed form does not follow) is left
/// as before (`None` on that side).
///
/// # Errors
///
/// Those of the topology queries, the curves' recognisers, the evaluations, the binormals and
/// the tangency test.
#[allow(clippy::too_many_arguments)]
fn supports_past_unmet_strip(
    k: &Kernel,
    target: &mut Brep,
    section: &FarEdgeSection,
    t_mid: f64,
    faces: [FaceId; 2],
    supports: [PrismaticSupport; 2],
    offsets: [f64; 2],
    tangency_tol_rad: f64,
) -> Result<[Option<Rollover>; 2]> {
    let FarEdgeSection {
        filleted,
        d,
        m,
        x,
        y,
        tol,
        ..
    } = *section;
    let mut out = [None, None];
    for (side, other) in [(0usize, 1usize), (1, 0)] {
        let (Some(&face), Some(&own), Some(&offset)) =
            (faces.get(side), supports.get(side), offsets.get(side))
        else {
            continue;
        };
        let (Some(&other_face), Some(&opposite), Some(&other_offset)) =
            (faces.get(other), supports.get(other), offsets.get(other))
        else {
            continue;
        };
        let (profile, other_profile) = (own.profile, opposite.profile);
        // the face's sense along its profile from the edge: its binormal there, into the face
        let Some(binormal) = face_binormal(k, target, filleted, face, t_mid)? else {
            continue;
        };
        let towards = section.to2(m + binormal);
        let Some(FarEdge {
            edge: e, point: t, ..
        }) = nearest_far_edge(k, target, section, face, profile, towards)?
        else {
            continue;
        };
        let (tangent, opposite_normals) =
            test_manifold_tangent_rollover(k, target, e, tangency_tol_rad)?;
        if !tangent {
            continue;
        }
        let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != face) else {
            continue;
        };
        let far_point = m + x * t.0 + y * t.1;
        let Some(support) = prismatic_support(k, target, beyond, far_point, m, [d, x, y], tol)?
        else {
            continue;
        };
        let beyond_profile = support.profile;
        let offset_beyond = if opposite_normals { -offset } else { offset };
        if offset_folds(k, target, beyond, far_point, d, offset_beyond)? {
            continue;
        }
        // the ball touching the other face and the face beyond
        let meet = match (other_profile, beyond_profile) {
            (Profile::Line { .. }, Profile::Line { .. }) => offset_lines_meet(
                other_profile.offset(other_offset),
                beyond_profile.offset(offset_beyond),
            ),
            (Profile::Line { .. }, Profile::Circle { .. }) => offset_meet(
                [other_profile, beyond_profile],
                [other_offset, offset_beyond],
                t,
                tol,
            ),
            // Keep the other rail on a plane. Two rolled sides would need one joint
            // decision, not two independent balls solved against the old opposite support.
            _ => None,
        };
        let Some((centre, sine)) = meet else {
            continue;
        };
        let drift = match beyond_profile {
            Profile::Line { .. } => section.drift(sine),
            // a flat spline wall or a cylinder with a hair of taper has no definition to bound
            // the drift by: it keeps the first-order margin
            Profile::Circle { .. }
                if opposite.definition.is_none() || support.definition.is_none() =>
            {
                section.drift(sine)
            }
            Profile::Circle { .. } => {
                let offsets = [other_offset, offset_beyond];
                let Some(bound) =
                    cylinder_contact_drift(section, opposite, support, offsets, centre)
                else {
                    continue;
                };
                bound
            }
        };
        // its contact on the face beyond lies past the far edge, into that face
        let Some(contact) = beyond_profile.contact(offset_beyond, centre) else {
            continue;
        };
        let far_ivl = edge::interval(target, e)?;
        let Some(into_beyond) = face_binormal(k, target, e, beyond, far_ivl.evaluate(0.5))? else {
            continue;
        };
        let (bx, by) = section.to2(m + into_beyond);
        let past = (contact.0 - t.0) * bx + (contact.1 - t.1) * by;
        if !past.is_finite() || !drift.is_finite() || past <= tol + drift {
            continue;
        }
        // and within the face beyond as trimmed, all along the edge: a lone round's rollover
        // decided here is not proved again after the trace (`RolloverProof::ClosedForm`)
        let band = RolledBand {
            far_edge: e,
            far_point: t,
            into: (bx, by),
            reach: past,
            margin: tol + drift,
        };
        let within = match beyond_profile {
            Profile::Line { .. } => band_within_plane_face(k, target, section, beyond, &band)?,
            Profile::Circle { .. } => band_within_cylinder_face(
                k,
                target,
                section,
                beyond,
                beyond_profile,
                contact,
                &band,
            )?,
        };
        if !within {
            continue;
        }
        // and its contact on the other face lies on that face's side of the filleted edge
        let Some(other_contact) = other_profile.contact(other_offset, centre) else {
            continue;
        };
        let Some(other_binormal) = face_binormal(k, target, filleted, other_face, t_mid)? else {
            continue;
        };
        let margin = match beyond_profile {
            Profile::Line { .. } => tol,
            Profile::Circle { .. } => band.margin,
        };
        if !other_profile.leads_into(other_contact, section.to2(m + other_binormal), margin) {
            continue;
        }
        if let Some(slot) = out.get_mut(side) {
            *slot = Some(Rollover {
                edge: e,
                face: beyond,
                opposite_normals,
                prismatic_beyond: true,
                onto_edge: false,
            });
        }
    }
    Ok(out)
}

/// A section and, where proved, the plane's origin and normal or the
/// cylinder's axis point and direction. A fitted line alone proves no plane.
#[derive(Clone, Copy)]
struct PrismaticSupport {
    profile: Profile,
    definition: Option<(Point3, Vec3)>,
}

/// Bound the change of both contacts from the section used to propose them.
/// In a section normal to the cylinder's axis `v`, the offset circle of radius
/// `rho` meets the offset plane at coordinates (a, ±sqrt(rho² - a²)). The
/// signed distance `a` is affine in the station on the axis. Enclose it over
/// the entire span before taking the root. A positive discriminant at the
/// middle alone does not prove the two branches persist to both ends.
fn cylinder_contact_drift(
    section: &FarEdgeSection,
    plane: PrismaticSupport,
    cylinder: PrismaticSupport,
    [plane_offset, cylinder_offset]: [f64; 2],
    centre: (f64, f64),
) -> Option<f64> {
    use crate::blend::fillet_section::interval::{box3, Ivl};
    use box3::{add, boxed, cross, dot, norm, scale, subtract};
    let Profile::Circle { c, radius, side } = cylinder.profile else {
        return None;
    };
    let xyz = |p: Point3| boxed([p.x, p.y, p.z]);
    let unit = |u| scale(u, Ivl::from(1.0) / norm(u));
    let (axis, v) = cylinder.definition?;
    let (point, n) = plane.definition?;
    let (v, n) = (unit(xyz(v)), unit(xyz(n)));
    let (d, x, y) = (xyz(section.d), xyz(section.x), xyz(section.y));
    let m = xyz(section.m);
    let origin = subtract(xyz(axis), m);
    let wall = subtract(xyz(point), xyz(axis));
    let rho = Ivl::from(radius) + Ivl::from(side * cylinder_offset);
    if !rho.is_positive() {
        return None;
    }

    // Include every station where the centre or either contact can be between
    // the ends. A radial vector's projection on d is at most |v × d| times
    // its length. The plane contact also moves by the offset along n.
    let [lo, hi] = section.ends.map(|p| dot(subtract(xyz(p), m), d));
    let reach = norm(cross(v, d)) * rho.hull(Ivl::from(radius))
        + Ivl::from(dot(n, d).mag()) * Ivl::from(plane_offset.abs());
    let pad = reach.mag();
    let station = (lo.hull(hi) + Ivl::new(-pad, pad) - dot(origin, d)) / dot(v, d);
    let tangent = cross(v, n);
    let a = (dot(n, wall) + Ivl::from(plane_offset) - station * dot(n, v)) / norm(tangent);
    let disc = rho.square() - a.square();
    if !disc.is_finite() || !disc.is_positive() {
        return None;
    }

    // Follow the branch of the proposed centre. Project v before multiplying
    // by the station so a long parallel edge adds no apparent transverse motion.
    let t = unit(tangent);
    let sign = dot(t, x) * (Ivl::from(centre.0) - Ivl::from(c.0))
        + dot(t, y) * (Ivl::from(centre.1) - Ivl::from(c.1));
    if !sign.is_finite() || sign.mig() <= 0.0 {
        return None;
    }
    let b = disc.sqrt().mul_f64(sign.lo.signum());
    let radial = add(scale(cross(t, v), a), scale(t, b));
    let error = |shift, (px, py): (f64, f64)| {
        let delta =
            |axis, q| dot(origin, axis) + station * dot(v, axis) + dot(shift, axis) - Ivl::from(q);
        (delta(x, px).square() + delta(y, py).square()).sqrt()
    };
    let on_cylinder = error(
        scale(radial, Ivl::from(radius) / rho),
        cylinder.profile.contact(cylinder_offset, centre)?,
    );
    let on_plane = error(
        subtract(radial, scale(n, Ivl::from(plane_offset))),
        plane.profile.contact(plane_offset, centre)?,
    );
    // The far edge can also drift from its middle at most tan(asin(DIR_TOL))
    // per unit length along d.
    let skew = Ivl::from(DIR_TOL);
    let far = (hi - lo) * skew / (Ivl::from(1.0) - skew.square()).sqrt();
    let total = on_cylinder.hull(on_plane) + Ivl::from(far.mag());
    total.is_finite().then_some(total.hi)
}

/// The band a rolled rail sweeps on the face beyond a smooth far edge, in the section
/// ([`band_within_plane_face`], [`band_within_cylinder_face`]).
struct RolledBand {
    /// The far edge the ball rolls over, which spans the filleted edge.
    far_edge: EdgeId,
    /// The far edge's point in the section.
    far_point: (f64, f64),
    /// The face beyond's direction away from the far edge, into the face, in the section (its
    /// binormal there, a unit vector square to the edge).
    into: (f64, f64),
    /// How far into the face the ball's contact lies.
    reach: f64,
    /// The margin a boundary must clear the contact by (the body's tolerance and the section's
    /// drift, [`FarEdgeSection::drift`]).
    margin: f64,
}

/// Whether the band of the plane `face` between its edge `band.far_edge` and the ball's
/// contact `band.reach` into the face, over the filleted edge's whole span along `d`, lies in the
/// face as trimmed. In the plane's coordinates (`a` along the edge, `s` from the far edge into
/// the face) the band is the rectangle `[lo, hi] x [0, reach]`; it touches the face along the
/// far edge, which spans `[lo, hi]` with the face on its `s > 0` side, and is connected, so it
/// lies in the face where no other boundary edge of the face (outer or inner loop) enters it.
/// Each other edge must be a line, and is clear of the rectangle where both its ends lie past
/// one of the rectangle's sides (a segment lies on the side of a line its ends lie on): at or
/// past `lo` or `hi` within `tol`, past the contact by `band.margin`, or behind the far edge by
/// `tol`. Any other edge (not a line, or crossing the band) gives `false`: the contact is not
/// proved on the face, and no rollover is proposed.
///
/// # Errors
///
/// Those of the topology queries, the curves' recogniser and the evaluations.
fn band_within_plane_face(
    k: &Kernel,
    target: &Brep,
    section: &FarEdgeSection,
    face: FaceId,
    band: &RolledBand,
) -> Result<bool> {
    let FarEdgeSection {
        d, ends, m, tol, ..
    } = *section;
    let [a, b] = ends.map(|p| (p - m).dot(d));
    let (lo, hi) = (a.min(b), a.max(b));
    let into = |p: Point3| {
        let q = section.to2(p);
        (q.0 - band.far_point.0) * band.into.0 + (q.1 - band.far_point.1) * band.into.1
    };
    for e in face_p4::edges(target, face, None, false, None)? {
        if e == band.far_edge {
            continue;
        }
        let Some(curve) = edge::curve(target, e)?.cloned() else {
            return Ok(false);
        };
        if curve.is_line(k, 3, CURVE_TOL)?.is_none() {
            return Ok(false);
        }
        let ivl = edge::interval(target, e)?;
        let ends = [
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        ];
        let along = ends.map(|p| (p - m).dot(d));
        let across = ends.map(into);
        let clear = along.iter().all(|&v| v <= lo + tol)
            || along.iter().all(|&v| v >= hi - tol)
            || across.iter().all(|&v| v >= band.reach + band.margin)
            || across.iter().all(|&v| v <= -tol);
        if !clear {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The cylindrical counterpart of [`band_within_plane_face`]. Unrolled, the band is
/// the rectangle between the smooth far ruling and the contact ruling, over the picked
/// edge's span. The far edge's binormal fixes its angular sense. Every other boundary must
/// be in an end plane (proved on its curve's control hull), or a ruling past the contact.
/// Thus no boundary enters the connected band, which starts inside the face at the smooth
/// edge. A hole or a slanted end is not proved here and leaves the round refused as before.
#[allow(clippy::too_many_arguments)]
fn band_within_cylinder_face(
    k: &Kernel,
    target: &Brep,
    section: &FarEdgeSection,
    face: FaceId,
    profile: Profile,
    contact: (f64, f64),
    band: &RolledBand,
) -> Result<bool> {
    let Profile::Circle { c, radius, side } = profile else {
        return Ok(false);
    };
    // Profile::travel measures from its origin: move that origin onto the far ruling.
    let local = Profile::Circle {
        c: (c.0 - band.far_point.0, c.1 - band.far_point.1),
        radius,
        side,
    };
    let from_far = |q: (f64, f64)| (q.0 - band.far_point.0, q.1 - band.far_point.1);
    let Some(reach) = local.travel(band.into, from_far(contact), section.tol) else {
        return Ok(false);
    };
    if !(reach.is_finite() && reach > band.margin) {
        return Ok(false);
    }
    // The band's projection on its chord runs from 0 to the chord's length: positive travel along
    // the inward tangent makes it the minor arc, which turns by less than 90 degrees from the chord.
    let (u, v) = from_far(contact);
    let length = (u * u + v * v).sqrt();
    let chord = (length > section.tol && u * band.into.0 + v * band.into.1 > 0.0)
        .then(|| (u / length, v / length));
    let [a, b] = section.ends.map(|p| (p - section.m).dot(section.d));
    let (lo, hi) = (a.min(b), a.max(b));
    for e in face_p4::edges(target, face, None, false, None)? {
        k.check_cancelled(OP)?;
        if e == band.far_edge {
            continue;
        }
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        let ivl = edge::interval(target, e)?;
        let at = curve.evaluate_point(k, ivl.min())?;
        let along = (at - section.m).dot(section.d);
        if (along <= lo + section.tol || along >= hi - section.tol)
            && curve
                .is_on_plane(k, at, section.d, section.tol, Some(&ivl))?
                .on_plane
        {
            continue;
        }
        let Some(point) = full_span_line(
            k,
            target,
            (face, section.filleted),
            e,
            section.d,
            section.ends,
            section.m,
            section.tol,
        )?
        else {
            // a hole or a pocket beside the band, or a boundary not square to the edge
            let clear = match (chord, curve.piece_hull_points(&ivl)) {
                (Some(into), Some(hull)) => {
                    let beside = RolledBand {
                        into,
                        reach: length,
                        ..*band
                    };
                    hull_clear_of_band(section, &hull, (lo, hi), &beside)
                }
                _ => false,
            };
            if clear {
                continue;
            }
            return Ok(false);
        };
        let Some(travel) = local.travel(band.into, from_far(section.to2(point)), section.tol)
        else {
            return Ok(false);
        };
        if !(travel.is_finite() && travel > reach + band.margin) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a boundary with the control points `hull` (each with its error,
/// [`Curve::piece_hull_points`]) misses a cylinder's band, which projects onto `[lo, hi]` along the
/// edge and onto `[0, band.reach]` along the chord `band.into`: all its points, and so the curve, lie
/// past one side of that rectangle.
fn hull_clear_of_band(
    section: &FarEdgeSection,
    hull: &[(Point3, f64)],
    (lo, hi): (f64, f64),
    band: &RolledBand,
) -> bool {
    use crate::geom::certified::{gamma, next_up};
    let mut clear = [!hull.is_empty(); 4];
    for &(p, error) in hull {
        let q = section.to2(p);
        let s = (q.0 - band.far_point.0) * band.into.0 + (q.1 - band.far_point.1) * band.into.1;
        let a = (p - section.m).dot(section.d);
        // A coordinate's error moves a projection by at most sqrt(3) times as much; the rest is the
        // rounding of the differences, the dot products and the comparisons.
        let scale =
            (p - section.m).length() + band.far_point.0.abs() + band.far_point.1.abs() + band.reach;
        let slack = next_up(2.0 * error + gamma(16) * scale);
        let [below, above, before, past] = &mut clear;
        *below &= a + slack <= lo + section.tol;
        *above &= a - slack >= hi - section.tol;
        *before &= s + slack <= -band.margin;
        *past &= s - slack >= band.reach + band.margin;
    }
    clear.into_iter().any(|side| side)
}

/// The unit binormal of `face`'s edge use of `filleted` at the edge's parameter `t` (the face
/// use's normal x the edge use's tangent, into the face, `SmEdgeuse::EvaluateBinormal` on the 3D
/// curve), or `None` where the face has no edge use of it or the binormal is not found.
///
/// # Errors
///
/// [`SolidError::Unported`] and a cancellation from the evaluation; those of the topology
/// queries.
fn face_binormal(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeId,
    face: FaceId,
    t: f64,
) -> Result<Option<Vec3>> {
    for eu in edge::edgeuses(target, filleted, None, None)? {
        if crate::topology::edgeuse::p1::face(target, eu)? != Some(face) {
            continue;
        }
        let eval = crate::topology::edgeuse::p3::evaluate_binormal(
            k,
            target,
            eu,
            t,
            true,
            &crate::topology::edgeuse::p3::BinormalOptions::default(),
        );
        return match eval {
            Ok(eval) => Ok(eval.binormal.unitize().ok()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        };
    }
    Ok(None)
}

/// Whether the edge `far` of `face` runs the whole length of its edge `filleted`, both lines
/// along one direction, each given with where its start and end lie along it: at each end it
/// reaches as far (within `tol`), or one straight edge of the face joins the two ends. The face
/// is then cut off at a slant there, and past that cut there is no face for the ball to roll
/// off. The far edge has to pass the filleted edge's middle, where the section is taken. This
/// second way holds for a convex edge only: what a concave edge's round adds past such a cut has
/// no end to close it, and that round is refused for its size as before.
///
/// # Errors
///
/// Those of the topology queries and the curve's recogniser.
fn runs_alongside(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    filleted: (EdgeId, [f64; 2]),
    far: (EdgeId, [f64; 2]),
    tol: f64,
) -> Result<bool> {
    let ([a, b], [r0, r1]) = (filleted.1, far.1);
    let (low, high) = (r0.min(r1), r0.max(r1));
    if low <= a.min(b) + tol && high >= a.max(b) - tol {
        return Ok(true);
    }
    let middle = 0.5 * (a + b);
    if !(low < middle - tol && high > middle + tol) {
        return Ok(false);
    }
    // each edge's vertices, the one that lies lower along the direction first
    let ordered = |(e, [from, to]): (EdgeId, [f64; 2])| -> Result<_> {
        let (start, end) = edge::start_end_vertices(target, e)?;
        Ok(if from <= to {
            [start, end]
        } else {
            [end, start]
        })
    };
    let ([a0, a1], [f0, f1]) = (ordered(filleted)?, ordered(far)?);
    let edges = face_p4::edges(target, face, None, false, None)?;
    let joined = |p, q| -> Result<bool> {
        if p == q {
            return Ok(false);
        }
        for &e in &edges {
            let (start, end) = edge::start_end_vertices(target, e)?;
            if ((start, end) == (p, q) || (start, end) == (q, p))
                && edge::curve(target, e)?.map_or(Ok(false), |c| {
                    c.is_line(k, 3, CURVE_TOL).map(|line| line.is_some())
                })?
            {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if !(low <= a.min(b) + tol || joined(a0, f0)?) || !(high >= a.max(b) - tol || joined(a1, f1)?) {
        return Ok(false);
    }
    let convexity = edge_convexity_readonly(k, target, filleted.0)?;
    Ok(convexity == Some(EdgeConvexity::Convex))
}

/// The point of `face`'s edge `e` at the station of `m` along the unit `d` (where it meets the
/// plane square to `d` through `m`) when it is a line parallel to `d` (within [`DIR_TOL`]) that
/// runs the whole length of the edge `filleted` between the points `ends`
/// ([`runs_alongside`]), else `None`.
///
/// # Errors
///
/// Those of the topology queries, the curve's recogniser and the evaluations.
#[allow(clippy::too_many_arguments)]
fn full_span_line(
    k: &Kernel,
    target: &Brep,
    (face, filleted): (FaceId, EdgeId),
    e: EdgeId,
    d: Vec3,
    ends: [Point3; 2],
    m: Point3,
    tol: f64,
) -> Result<Option<Point3>> {
    let Some(curve) = edge::curve(target, e)?.cloned() else {
        return Ok(None);
    };
    let Some((point, vector)) = curve.is_line(k, 3, CURVE_TOL)? else {
        return Ok(None);
    };
    let Ok(fd) = vector.unitize() else {
        return Ok(None);
    };
    let skew = d.cross(fd).length();
    if skew.is_nan() || skew > DIR_TOL {
        return Ok(None);
    }
    let ivl = edge::interval(target, e)?;
    let along = |p: Point3| (p - point).dot(d);
    let r0 = along(curve.evaluate_point(k, ivl.min())?);
    let r1 = along(curve.evaluate_point(k, ivl.max())?);
    if !runs_alongside(
        k,
        target,
        face,
        (filleted, ends.map(along)),
        (e, [r0, r1]),
        tol,
    )? {
        return Ok(None);
    }
    // where the line meets the plane square to `d` through `m`, along its own direction (within
    // DIR_TOL of `d`, so the divisor is within 1e-18 of +-1)
    let across = fd.dot(d);
    if across.is_nan() || across.abs() <= 0.5 {
        return Ok(None);
    }
    Ok(Some(point + fd * ((m - point).dot(d) / across)))
}

/// The nearest point to `point` on the smooth edge a rail rolled over: where a ball of radius 0
/// rolling on the face beyond touches it, so the section of the rolled ball is searched from
/// there (the filleted edge's point lies off the face beyond, and a drop onto that face's
/// surface may land on another sheet of it, the far side of a cylinder). The edges are those
/// `from` (the face the rail rolled off) and `onto` (the face beyond) share that meet tangentially
/// within `tangency_tol_rad`; of these, the one whose nearest point is nearest `point` (two
/// half cylinders share two seams), the first of equally near ones in `onto`'s edge order.
/// `None` where they share no such edge, or the point drops onto none of them.
///
/// # Errors
///
/// Those of the topology queries, the tangency test and the drops.
pub fn rolled_edge_point(
    k: &Kernel,
    target: &mut Brep,
    from: FaceId,
    onto: FaceId,
    point: Point3,
    tangency_tol_rad: f64,
) -> Result<Option<Point3>> {
    let mut best: Option<(Point3, f64)> = None;
    for e in face_p4::edges(target, onto, None, false, None)? {
        if !edge::faces(target, e, None)?.contains(&from) {
            continue;
        }
        if !test_manifold_tangent_rollover(k, target, e, tangency_tol_rad)?.0 {
            continue;
        }
        let Some(curve) = edge::curve(target, e)?.cloned() else {
            continue;
        };
        let ivl = edge::interval(target, e)?;
        let dropped = curve.drop_point(
            k,
            &ivl,
            point,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success {
            continue;
        }
        let on = curve.evaluate_point(k, dropped.parameter)?;
        let distance = (on - point).length();
        if best.is_none_or(|(_, d)| distance < d) {
            best = Some((on, distance));
        }
    }
    Ok(best.map(|(p, _)| p))
}

/// How many times [`rolled_chord_radius`] may double the radius to pass the one it looks for, and
/// halve what is left between the two: past a double's 52 bits nothing is left to halve.
const CHORD_STEPS: u32 = 64;

/// The radius of the round `chord` wide from contact to contact along the straight concave edge
/// `filleted` between two planes, where its ball rolls over a smooth far edge of one of them, or of
/// both, onto a plane or a circular cylinder parallel to the edge ([`tangent_rollover_supports`]).
/// Between the planes themselves the contacts lie `r |n0 - n1|` apart (the outward unit normals);
/// past the far edge they draw nearer, so the ball is larger, and as the section is the same all
/// along the edge, so is its radius: the round is one of constant radius. It is halved down to
/// between the radius on the planes and one whose contacts lie further apart, or that no longer
/// fits. `None` for any other edge, where no side rolls over at the radius on the planes, and where
/// the ball found rolls onto other faces than at that radius.
///
/// # Errors
///
/// Those of the topology queries, the evaluations and [`tangent_rollover_supports`].
pub fn rolled_chord_radius(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeId,
    chord: f64,
    tangency_tol_rad: f64,
) -> Result<Option<f64>> {
    if !(chord.is_finite() && chord > 0.0) {
        return Ok(None);
    }
    let Some(u0) = edge::blend_edgeuse(k, target, filleted)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(target, u0)? else {
        return Ok(None);
    };
    if !is_concave_edge(k, target, filleted)? {
        return Ok(None);
    }
    let t = edge::interval(target, filleted)?.evaluate(0.5);
    let sides = [outward(k, target, u0, t)?, outward(k, target, u1, t)?];
    let faces = sides.map(|(face, _)| face);
    let Some(section) = planar_section(k, target, filleted, faces, [1.0, 1.0])? else {
        return Ok(None);
    };
    let PlanarSection { d, m, x, y, n2, .. } = section;
    // the ball lies outside the body: its offset from each surface, along the surface's own normal
    let mut signs = [1.0; 2];
    for ((sign, &(a, b)), (_, out)) in signs.iter_mut().zip(&n2).zip(&sides) {
        *sign = if (x * a + y * b).dot(*out) < 0.0 {
            -1.0
        } else {
            1.0
        };
    }
    let [s0, s1] = signs;
    let [(a0, b0), (a1, b1)] = n2;
    let flat = det::hypot(s0 * a0 - s1 * a1, s0 * b0 - s1 * b1);
    let least = chord / flat;
    if !least.is_finite() {
        return Ok(None);
    }
    let rolls = |k: &Kernel, target: &mut Brep, r: f64| {
        let offsets = [s0 * r, s1 * r];
        tangent_rollover_supports(k, target, filleted, faces, offsets, tangency_tol_rad)
    };
    let Some(over) = rolls(k, target, least)? else {
        return Ok(None);
    };
    if over.iter().flatten().any(|r| !r.prismatic_beyond) {
        return Ok(None);
    }
    // the section's origin on a rolled-over edge, as in [`contact_beside_rolled_rail`]
    let mut points = [None; 2];
    for ((point, rolled), &face) in points.iter_mut().zip(&over).zip(&faces) {
        if let Some(rolled) = rolled {
            *point = rolled_edge_point(k, target, face, rolled.face, m, tangency_tol_rad)?;
            if point.is_none() {
                return Ok(None);
            }
        }
    }
    let Some(origin) = points.iter().flatten().next().copied() else {
        return Ok(None);
    };
    let tol = target.tolerance();
    let mut profiles = Vec::with_capacity(2);
    for (((rolled, point), &face), sign) in over.iter().zip(&points).zip(&faces).zip(&mut signs) {
        let (on, at) = match (rolled, point) {
            (Some(rolled), Some(point)) => {
                if rolled.opposite_normals {
                    *sign = -*sign;
                }
                (rolled.face, *point)
            }
            _ => (face, m),
        };
        let Some(profile) = prismatic_profile(k, target, on, at, origin, [d, x, y], tol)? else {
            return Ok(None);
        };
        profiles.push(profile);
    }
    let Ok([p0, p1]) = <[Profile; 2]>::try_from(profiles) else {
        return Ok(None);
    };
    let [s0, s1] = signs;
    // how far apart the contacts of the ball of radius `r` lie, where it fits
    let width = |r: f64| {
        let (o0, o1) = (s0 * r, s1 * r);
        let (c, _) = offset_lines_meet(p0.offset(o0), p1.offset(o1))
            .or_else(|| offset_meet([p0, p1], [o0, o1], (0.0, 0.0), tol))?;
        let (a, b) = (p0.contact(o0, c)?, p1.contact(o1, c)?);
        Some(det::hypot(a.0 - b.0, a.1 - b.1))
    };
    let short = |r: f64| width(r).is_some_and(|w| w < chord);
    if !short(least) {
        return Ok(None);
    }
    let (mut low, mut high) = (least, 2.0 * least);
    for _ in 0..CHORD_STEPS {
        if !short(high) {
            break;
        }
        (low, high) = (high, 2.0 * high);
    }
    for _ in 0..CHORD_STEPS {
        let middle = 0.5 * (low + high);
        if short(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    // where no ball so wide fits, the last that does is still short of it
    if width(low).is_none_or(|w| (w - chord).abs() > tol) {
        return Ok(None);
    }
    Ok((rolls(k, target, low)? == Some(over)).then_some(low))
}

/// A guess of a rolling ball's section: the point dropped onto a face's surface for it, and
/// for a rail rolled over a smooth edge, the direction the ball rolls across that edge in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SectionSeed {
    /// The point dropped onto the face's surface.
    pub point: Point3,
    /// For a rolled rail, the direction from the filleted edge's point to the rolled-over
    /// edge's point: the side of a seam of the surface (a closed boss's, running up the
    /// rolled-over edge) on which the face beyond lies, as the drop's
    /// `DropPointOptions::tgt_seam_side`. `None` for every other rail, and where the two points
    /// coincide within the body's tolerance (no direction: [`seam_side_hint`]).
    pub seam_side: Option<Vec3>,
    /// Whether `point` is the rolled-over edge's point of a rolled rail (with or without a
    /// `seam_side`): the section is then solved on the surface extended past that edge.
    pub rolled: bool,
}

/// The seam-side hint of a rolled rail's seed ([`SectionSeed::seam_side`]): the direction from
/// the filleted edge's point `point` to the rolled-over edge's point `on`, `None` where the two
/// lie within `tol` of each other (a zero or near-zero vector names no side), or the distance
/// is not a number.
fn seam_side_hint(on: Point3, point: Point3, tol: f64) -> Option<Vec3> {
    let side = on - point;
    (side.length() > tol).then_some(side)
}

/// Where a ball of radius 0 touches each of `solver`'s faces at the point `point` of its
/// filleted edge, the guesses of the ball's section there: the edge point, or for a rail
/// rolled over a smooth far edge of its face (`solver.rolled_faces`) the point of that edge
/// nearest it ([`rolled_edge_point`]), on the face beyond. The edge point lies off the face
/// beyond, and dropped on its surface it may land where the section solve finds the ball
/// rolling on another sheet of that surface (the far side of a boss). The rolled-over edge's
/// point may lie on the surface's seam (a boss whose seam runs up that edge), where it has two
/// parameters: the one on the side the ball rolls onto is the guess
/// ([`SectionSeed::seam_side`]).
///
/// # Errors
///
/// Those of the topology queries and of [`rolled_edge_point`].
pub(crate) fn section_seeds(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    point: Point3,
) -> Result<[SectionSeed; 2]> {
    let mut seeds = [SectionSeed {
        point,
        seam_side: None,
        rolled: false,
    }; 2];
    let tol = target.tolerance();
    for (rail, seed) in seeds.iter_mut().enumerate() {
        let Some(onto) = solver.rolled_faces.get(rail).copied().flatten() else {
            continue;
        };
        let Some(own) = solver.edgeuse(rail)? else {
            continue;
        };
        let Some(from) = crate::topology::edgeuse::p1::face(target, own)? else {
            continue;
        };
        if let Some(p) = rolled_edge_point(k, target, from, onto, point, solver.tangency_tolerance)?
        {
            *seed = SectionSeed {
                point: p,
                seam_side: seam_side_hint(p, point, tol),
                rolled: true,
            };
        }
    }
    Ok(seeds)
}

/// Whether the offset of `face`'s surface by `offset` (along its surface normal) folds across the
/// direction square to `along` at the point of the face nearest `at`: `1 - kappa offset <= 0`, with
/// `kappa` the surface's normal curvature in that direction (`II(t, t) / I(t, t)`). A ball of that
/// signed offset cannot roll on the face there. A point the face does not take, a degenerate
/// frame, a factor `1 - kappa offset` not proved above its rounding (`gamma_16 (1 + |kappa
/// offset|)`), and a non-finite one count as folding (the rollover is then not
/// attempted).
fn offset_folds(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    at: Point3,
    along: Vec3,
    offset: f64,
) -> Result<bool> {
    let surface = crate::topology::face::p2::surface(target, face)?
        .ok_or_else(|| face_without_surface(face))?
        .clone_for_evaluation()?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped = surface.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(true);
    }
    let uv = dropped.result_uv;
    let [_, du, dv, duv, duu, dvv] = surface.evaluate_2nd_derivatives(k, uv, true, true)?;
    let n = surface.evaluate_normal(k, uv, KnotSide::Left, KnotSide::Left)?;
    let Ok(t) = n.cross(along).unitize() else {
        return Ok(true);
    };
    // t = a du + b dv, by the first fundamental form
    let (g11, g12, g22) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = g11 * g22 - g12 * g12;
    if det.is_nan() || det <= 0.0 {
        return Ok(true);
    }
    let (r1, r2) = (t.dot(du), t.dot(dv));
    let a = (g22 * r1 - g12 * r2) / det;
    let b = (g11 * r2 - g12 * r1) / det;
    let kappa = (duu * (a * a) + duv * (2.0 * a * b) + dvv * (b * b)).dot(n);
    // the factor proved positive by more than its rounding (a few operations on the
    // derivatives, relative to the larger of 1 and the product), so NaN folds too
    let product = kappa * offset;
    let margin = crate::nurbs::math::gamma(16) * (1.0 + product.abs());
    let factor = 1.0 - product;
    Ok(factor.is_nan() || margin.is_nan() || factor <= margin)
}

#[cfg(test)]
mod tests {
    use super::{
        band_within_cylinder_face, full_span_line, offset_meet, prismatic_profile, seam_side_hint,
        section_seeds, FarEdgeSection, Profile, RolledBand, SectionSeed,
    };
    use crate::blend::fillet_solver::p1::FilletSolver;
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_curves::{create_arc, create_ellipse, create_line_segment};
    use crate::sweep::api_brep::create_linear_sweep;
    use crate::topology::{edge, Brep, EdgeId, FaceId};

    /// A nearly parallel cylinder can lose the offset intersection at one end.
    /// The R4 offset of R20 has radius 16. Its midsection clearance from the
    /// offset plane x = 4 is 2e-8. Over ±100 mm a tilt of 5e-10 moves the axis
    /// by 5e-8 either way. Over ±10 mm it only moves by 5e-9.
    #[test]
    fn a_round_past_a_short_arc_needs_two_real_roots_over_the_whole_span() {
        use super::{cylinder_contact_drift, offset_meet, FarEdgeSection, PrismaticSupport};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::surface::Surface;
        let plane = PrismaticSupport {
            profile: Profile::Line {
                n: (1.0, 0.0),
                h: 0.0,
            },
            definition: Some((Point3::ZERO, Vec3::X)),
        };
        let cx = 20.0 - 2.0e-8;
        let axis = Point3::new(cx, -10.0, 0.0);
        let cylinder = PrismaticSupport {
            profile: Profile::Circle {
                c: (cx, -10.0),
                radius: 20.0,
                side: 1.0,
            },
            definition: Some((axis, Vec3::new(5.0e-10, 0.0, 1.0))),
        };
        let offsets = [4.0, -4.0];
        let (centre, _) = offset_meet(
            [plane.profile, cylinder.profile],
            offsets,
            (0.0, 0.0),
            1.0e-7,
        )
        .unwrap();
        let bound = |half: f64, wall, support| {
            let section = FarEdgeSection {
                filleted: EdgeId::from_index(0),
                d: Vec3::Z,
                ends: [Vec3::Z * -half, Vec3::Z * half],
                m: Point3::ZERO,
                x: Vec3::X,
                y: Vec3::Y,
                tol: 1.0e-7,
            };
            cylinder_contact_drift(&section, wall, support, offsets, centre)
        };
        assert!(bound(100.0, plane, cylinder).is_none());
        // At the near end of the shorter span, clearance drops from 2e-8
        // to 1.5e-8. The half-chord sqrt(h (32 - h)), scaled by 20/16 back
        // to the cylinder, changes by more than 0.000133 mm.
        assert!(bound(10.0, plane, cylinder).unwrap() > 0.000133);
        let parallel = PrismaticSupport {
            definition: Some((axis, Vec3::Z)),
            ..cylinder
        };
        assert!(bound(100.0, plane, parallel).is_some());

        // A bilinear wall x = 4e-11 yz has the same tangent plane at the
        // middle. At y = -10, z = 100 its departure of -4e-8 exceeds the
        // clearance. Classifying this as a line within tolerance must not
        // let that tangent plane stand in for the wall in the span proof.
        let mut k = Kernel::default();
        let p = |y, z| Point3::new(4.0e-11 * y * z, y, z);
        let wall = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(-20.0, -125.0),
                p(20.0, -125.0),
                p(-20.0, 125.0),
                p(20.0, 125.0),
            )
            .unwrap(),
        );
        // A cone with a radius change of 5e-12 over 1000 mm has a
        // semi-angle below EFF_ZERO degrees. Its radius still changes.
        let frame = crate::geom::axis2_placement::Axis2Placement::new(
            axis - Vec3::Z * 500.0,
            Vec3::X,
            Vec3::Y,
        );
        let cone = crate::surface::cone::Cone::create_canonical(
            &k,
            &frame,
            20.0,
            20.0 + 5.0e-12,
            1000.0,
            false,
            false,
        )
        .unwrap();
        assert!(cone.is_cylinder() && cone.semi_angle_deg() > 0.0);

        let mut support = |surface: Surface, at| {
            let mut body = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            let face = crate::blend::fillet_executive::api::create_face_from_surface(
                &mut k, &mut body, &surface,
            )
            .unwrap();
            super::prismatic_support(
                &k,
                &body,
                face,
                at,
                Point3::ZERO,
                [Vec3::Z, Vec3::X, Vec3::Y],
                1.0e-6,
            )
            .unwrap()
            .unwrap()
        };
        let fitted = support(wall, Point3::ZERO);
        assert!(matches!(fitted.profile, Profile::Line { .. }));
        assert!(bound(100.0, fitted, parallel).is_none());
        let tapered = support(Surface::from(cone), axis - Vec3::X * 20.0);
        assert!(matches!(tapered.profile, Profile::Circle { .. }));
        assert!(bound(100.0, plane, tapered).is_none());
    }

    /// Unrolling a cylinder must not let a rail run past the face's other boundary.
    /// The R4 ball touches the R20 support at 120 degrees; a face ending at 122 degrees
    /// does not hold that rail, while one ending at 119 degrees does. End arcs are proved
    /// on their planes; no sampling of the cylindrical band decides acceptance.
    #[test]
    fn round_consumes_small_arc_only_with_contact_inside_the_trimmed_cylinder() {
        let mut k = Kernel::default();
        let h = (17.0_f64 * 17.0 - 9.5 * 9.5).sqrt();
        let wall = h + (9.0_f64 - 2.5 * 2.5).sqrt();
        let join = det::atan2(h, -9.5);
        let far = Point3::new(12.0 - 20.0 * 9.5 / 17.0, 20.0 * h / 17.0, 3.0);
        let m = Point3::new(0.0, wall, 3.0);
        let centre_y = (16.0_f64 * 16.0 - 8.0 * 8.0).sqrt();
        let contact = (2.0, 20.0 * centre_y / 16.0 - wall);
        for (start, expected) in [(119.0, true), (122.0, false), (120.0, false)] {
            let arc = Curve::from(
                create_arc(Point3::new(12.0, 0.0, 0.0), 20.0, start, join.to_degrees()).unwrap(),
            );
            let b = create_linear_sweep(&mut k, &[Some(&arc)], Vec3::Z, 6.0, false).unwrap();
            let face = *b.face_list().first().unwrap();
            let ends = [m - Vec3::Z * 3.0, m + Vec3::Z * 3.0];
            let far_edge = b
                .edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    full_span_line(&k, &b, (face, e), e, Vec3::Z, ends, m, b.tolerance())
                        .unwrap()
                        .is_some_and(|p| p.distance(far) < b.tolerance())
                })
                .unwrap();
            let section = FarEdgeSection {
                filleted: far_edge,
                d: Vec3::Z,
                ends,
                m,
                x: Vec3::X,
                y: Vec3::Y,
                tol: b.tolerance(),
            };
            let far_point = section.to2(far);
            let into = (h / 17.0, 9.5 / 17.0);
            let band = RolledBand {
                far_edge,
                far_point,
                into,
                reach: (contact.0 - far_point.0) * into.0 + (contact.1 - far_point.1) * into.1,
                margin: b.tolerance(),
            };
            let profile = Profile::Circle {
                c: (12.0, -wall),
                radius: 20.0,
                side: 1.0,
            };
            assert_eq!(
                band_within_cylinder_face(&k, &b, &section, face, profile, contact, &band).unwrap(),
                expected,
                "face ending at {start} degrees"
            );
        }
    }

    #[test]
    fn round_consumes_small_arc_branch_is_selected_from_the_smooth_seam() {
        let profiles = [
            Profile::Line {
                n: (1.0, 0.0),
                h: 0.0,
            },
            Profile::Circle {
                c: (12.0, 0.0),
                radius: 20.0,
                side: 1.0,
            },
        ];
        let y = (16.0_f64 * 16.0 - 8.0 * 8.0).sqrt();
        for sense in [-1.0, 1.0] {
            let ((cx, cy), _) =
                offset_meet(profiles, [4.0, -4.0], (0.0, sense * 16.0), 1e-8).unwrap();
            assert!((cx - 4.0).abs() < 1e-12);
            assert!((cy - sense * y).abs() < 1e-12);
        }
    }

    /// The R3 arc's extrusion is the same exact cylinder as a cylinder-kind support,
    /// although arc sweeps keep their extrusion kind by default. An ellipse's extrusion
    /// and an oblique extrusion of the arc cannot supply that exact cylinder profile.
    #[test]
    fn a_circular_extrusion_has_a_certified_cylinder_profile_only_along_its_axis() {
        let mut k = Kernel::default();
        let centre = Point3::new(2.0, 5.0, 0.0);
        let arc = Curve::from(create_arc(centre, 3.0, -135.0, 45.0).unwrap());
        let ellipse = Curve::from(create_ellipse(&k, centre, 3.0, 4.0).unwrap());
        let z = Vec3::new(0.0, 0.0, 1.0);
        for (curve, direction, circular) in [
            (&arc, z, true),
            (&arc, -z, true),
            (&ellipse, z, false),
            (&arc, Vec3::new(0.1, 0.0, 1.0), false),
        ] {
            let b = create_linear_sweep(&mut k, &[Some(curve)], direction, 10.0, false).unwrap();
            let face = b.faces().ids().next().unwrap();
            assert!(matches!(
                crate::topology::face::p2::surface(&b, face)
                    .unwrap()
                    .unwrap()
                    .kind(),
                crate::surface::surface::SurfaceKind::SurfOfExtrusion(_)
            ));
            let middle = centre + direction.unitize().unwrap() * 5.0;
            let at = middle + Vec3::new(3.0, 0.0, 0.0);
            let profile = prismatic_profile(
                &k,
                &b,
                face,
                at,
                middle,
                [z, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
                b.tolerance(),
            )
            .unwrap();
            if circular {
                let Some(Profile::Circle { c, radius, side }) = profile else {
                    panic!("a parallel circular extrusion has no cylinder profile");
                };
                assert!((radius - 3.0).abs() <= 1e-12, "radius {radius}");
                assert!(c.0.abs() <= 1e-12 && c.1.abs() <= 1e-12, "centre {c:?}");
                assert_eq!(side, direction.z.signum(), "the extrusion's own normal");
            } else {
                assert!(profile.is_none(), "a noncylindrical extrusion: {profile:?}");
            }
        }
    }

    /// A line's surface of extrusion along a direction oblique to it keeps the extrusion
    /// kind but defines a plane. Its section is the same line as before circular extrusions
    /// were classified. The linear sweep makes such a wall a plane (#31191), so the face is
    /// made on the surface itself, as a file can bring one.
    #[test]
    fn a_planar_extrusion_keeps_its_line_profile() {
        use crate::geom::extent2d::Extent2d;
        use crate::surface::surf_of_extrusion::p1::SurfOfExtrusion;
        let mut k = Kernel::default();
        let line = Curve::from(
            create_line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)).unwrap(),
        );
        let direction = Vec3::new(0.1, 0.0, 1.0).unitize().unwrap();
        let along = line.natural_interval();
        let mut extrusion = SurfOfExtrusion::create_canonical(&k, line, direction).unwrap();
        extrusion
            .adjust_step_uv_domain(
                &k,
                &Extent2d::from_bounds(along.min(), 0.0, along.max(), 10.0),
            )
            .unwrap();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let face = crate::blend::fillet_executive::api::create_face_from_surface(
            &mut k,
            &mut b,
            &crate::surface::surface::Surface::from(extrusion),
        )
        .unwrap();
        assert!(matches!(
            crate::topology::face::p2::surface(&b, face)
                .unwrap()
                .unwrap()
                .kind(),
            crate::surface::surface::SurfaceKind::SurfOfExtrusion(_)
        ));
        let profile = prismatic_profile(
            &k,
            &b,
            face,
            Point3::new(2.0, 0.0, 5.0),
            Point3::new(0.0, 0.0, 5.0),
            [
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ],
            b.tolerance(),
        )
        .unwrap();
        assert!(matches!(profile, Some(Profile::Line { .. })), "{profile:?}");
    }

    /// The one edge of `b` from `p` to `q` (either way round).
    fn edge_from_to(b: &Brep, p: Point3, q: Point3) -> EdgeId {
        let at = |v: Option<crate::topology::VertexId>| b.vertex(v.unwrap()).unwrap().point;
        let found: Vec<EdgeId> = b
            .edge_list()
            .iter()
            .copied()
            .filter(|&e| {
                let (s, t) = (
                    at(edge::start_vertex(b, e).unwrap()),
                    at(edge::end_vertex(b, e).unwrap()),
                );
                (s.distance(p) < 1e-9 && t.distance(q) < 1e-9)
                    || (s.distance(q) < 1e-9 && t.distance(p) < 1e-9)
            })
            .collect();
        assert_eq!(found.len(), 1, "edges {p:?} to {q:?}: {found:?}");
        found[0]
    }

    /// A rolled rail's seed where the filleted edge's point lies on the rolled-over edge, old to
    /// new (#16354's zero seam hint). The prism 10 tall on the polygon (0, -20), (40, -20),
    /// (40, 0.1), (20, 0), (0, 0): its side faces S (y = 0) and X (on to (40, 0.1)) meet along
    /// the vertical edge T at (20, 0), smooth (a crease of atan(0.1 / 20) = 0.005 rad within
    /// the solver's tangency tolerance 0.01). The round is on S's top edge from (0, 0, 10) to
    /// T's top V = (20, 0, 10), its rail rolled from S onto X. At V itself and 0.5 tol short of
    /// it along the edge (tol the body's tolerance), the rolled-over edge's nearest point is V,
    /// within tol of the edge's point: the seed is V with no seam-side hint (before #16354 the
    /// hint was the zero or near-zero vector `V - point`), still solved on the extended surface
    /// (`rolled`). At (10, 0, 10) the hint is the direction to V, (10, 0, 0). The other rail is
    /// does not roll; its seed is the edge's point, with no hint.
    #[test]
    fn a_rolled_seed_on_the_rolled_over_edge_has_no_seam_side_hint() {
        let mut k = Kernel::default();
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let poly = [
            p(0.0, -20.0),
            p(40.0, -20.0),
            p(40.0, 0.1),
            p(20.0, 0.0),
            p(0.0, 0.0),
        ];
        let sides: Vec<Curve> = (0..poly.len())
            .map(|i| Curve::from(create_line_segment(poly[i], poly[(i + 1) % poly.len()]).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let mut b =
            create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap();
        let v = Point3::new(20.0, 0.0, 10.0);
        let filleted = edge_from_to(&b, Point3::new(0.0, 0.0, 10.0), v);
        let t = edge_from_to(&b, Point3::new(20.0, 0.0, 0.0), v);
        let t_faces = edge::faces(&b, t, None).unwrap();
        let s = *edge::faces(&b, filleted, None)
            .unwrap()
            .iter()
            .find(|f| t_faces.contains(f))
            .unwrap();
        let x: FaceId = *t_faces.iter().find(|&&f| f != s).unwrap();
        let on_s = edge::edgeuses(&b, filleted, None, None)
            .unwrap()
            .into_iter()
            .find(|&eu| crate::topology::edgeuse::p1::face(&b, eu).unwrap() == Some(s))
            .unwrap();
        let mut solver = FilletSolver::new(1e-6, 0.1, 0.01);
        solver.edgeuses = [Some(on_s), None];
        solver.rolled_faces = [Some(x), None];
        let tol = b.tolerance();
        assert!(tol > 0.0);
        let hint = Point3::new(10.0, 0.0, 10.0);
        for (point, seam_side) in [
            (v, None),
            (v - Vec3::new(0.5 * tol, 0.0, 0.0), None),
            (hint, Some(v - hint)),
        ] {
            let seeds = section_seeds(&k, &mut b, &solver, point).unwrap();
            assert!(
                seeds[0].point.distance(v) <= 1e-12,
                "{point:?}: seed {:?}",
                seeds[0].point
            );
            match (seeds[0].seam_side, seam_side) {
                (None, None) => {}
                (Some(got), Some(want)) => {
                    assert!((got - want).length() <= 1e-12, "{point:?}: hint {got:?}");
                }
                (got, want) => panic!("{point:?}: hint {got:?}, want {want:?}"),
            }
            assert!(seeds[0].rolled, "{point:?}");
            assert_eq!(
                seeds[1],
                SectionSeed {
                    point,
                    seam_side: None,
                    rolled: false,
                },
                "{point:?}"
            );
        }
    }

    /// A rolled rail's seam-side hint is the direction to the rolled-over edge's point, and no
    /// hint at all where that point is the filleted edge's own within the tolerance (the zero
    /// vector the hint was before names no side of a seam), or the distance is not a number.
    #[test]
    fn a_seam_side_hint_is_never_a_zero_vector() {
        let tol = 1e-6;
        let point = Point3::new(1.0, 2.0, 3.0);
        assert_eq!(
            seam_side_hint(Point3::new(1.0, 2.5, 3.0), point, tol),
            Some(Vec3::new(0.0, 0.5, 0.0))
        );
        assert_eq!(seam_side_hint(point, point, tol), None);
        assert_eq!(
            seam_side_hint(Point3::new(1.0, 2.0, 3.0 + 0.5 * tol), point, tol),
            None
        );
        assert_eq!(
            seam_side_hint(Point3::new(1.0, 2.0, 3.0 + 2.0 * tol), point, tol),
            Some(Vec3::new(0.0, 0.0, 3.0 + 2.0 * tol - 3.0))
        );
        let nan = Point3::new(f64::NAN, 2.0, 3.0);
        assert_eq!(seam_side_hint(nan, point, tol), None);
    }

    /// The rollover past a strip the ball cannot touch (`supports_past_unmet_strip`) is
    /// proposed only where the ball's contact on the face beyond is proved within that face
    /// as trimmed (`mitre_strip_rollover_cases`).
    #[test]
    fn a_rollover_past_a_strip_its_ball_cannot_touch_stays_on_the_face_beyond() {
        mitre_strip_rollover_cases();
    }

    /// SolidCraft #34471's tab (solidcore-ops `tangent_rollover.rs`, `mitre_strip`), its slope
    /// from B on for `slope` (the whole of it to C = (36.904746, -10.00142) with `None`, else a
    /// shorter slope and a sharp drop to y = -10), swept 10 along z: the body and the edge
    /// between the mitre and the strip.
    fn mitre_strip_tab(k: &mut Kernel, slope: Option<f64>) -> (Brep, EdgeId, Point3) {
        use std::f64::consts::PI;
        let o = (60.0, 10.0);
        let l = (0.76903f64 * 0.76903 + 0.63922 * 0.63922).sqrt();
        let n = (0.76903 / l, 0.63922 / l);
        let p0 = (51.657752, 15.514244);
        let h = n.0 * p0.0 + n.1 * p0.1;
        let a0 = det::atan2(p0.1 - o.1, p0.0 - o.0);
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let on = |a: f64| p(o.0 + 10.0 * det::cos(a), o.1 + 10.0 * det::sin(a));
        let b = on(PI * 5.0 / 6.0);
        let c_full = p(36.904746, -10.00142);
        let foot = p(70.0, -10.0);
        let mitre_foot = p(70.0, (h - n.0 * 70.0) / n.1);
        let mut pts = vec![mitre_foot, on(a0)];
        let mut curves = vec![
            Curve::from(create_line_segment(mitre_foot, on(a0)).unwrap()),
            Curve::from(create_arc(p(o.0, o.1), 10.0, a0.to_degrees(), 150.0).unwrap()),
        ];
        let c = match slope {
            None => c_full,
            Some(len) => b + (c_full - b).unitize().unwrap() * len,
        };
        pts.push(b);
        pts.push(c);
        if slope.is_some() {
            pts.push(p(c.x, -10.0));
        }
        pts.push(foot);
        pts.push(mitre_foot);
        for w in pts.windows(2).skip(2) {
            curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let body = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, true).unwrap();
        let top = Vec3::new(0.0, 0.0, 10.0);
        let filleted = edge_from_to(&body, on(a0), on(a0) + top);
        (body, filleted, b)
    }

    /// The R4 round between the mitre and the strip: the strip's offset (radius 6) does not
    /// meet the mitre's, and the ball touching the mitre touches the slope 5.13 past B. On the
    /// whole slope (28.9 long) it rolls over B onto the slope. With the slope cut to 5 long its
    /// contact would lie past the slope's end (a sharp edge, no face beyond it carries the
    /// ball): no rollover is proposed on either side, as before the closed form proposed any
    /// for this section (the blend then fails as on main, rather than tracing a rail off the
    /// slope that a lone round's closed form would not check again).
    fn mitre_strip_rollover_cases() {
        for (slope, rolls) in [(None, true), (Some(5.0), false), (Some(5.5), true)] {
            let mut k = Kernel::default();
            let (mut body, filleted, b) = mitre_strip_tab(&mut k, slope);
            let faces = edge::faces(&body, filleted, None).unwrap();
            let faces = [faces[0], faces[1]];
            let sides = super::tangent_rollover_supports(
                &k,
                &mut body,
                filleted,
                faces,
                [-4.0, -4.0],
                0.01,
            )
            .unwrap()
            .unwrap_or_else(|| panic!("{slope:?}: decided by the section"));
            let rolled: Vec<_> = sides.iter().flatten().collect();
            if !rolls {
                assert!(rolled.is_empty(), "{slope:?}: {sides:?}");
                continue;
            }
            assert_eq!(rolled.len(), 1, "{slope:?}: {sides:?}");
            let over_b = edge_from_to(&body, b, b + Vec3::new(0.0, 0.0, 10.0));
            assert_eq!(rolled[0].edge, over_b, "{slope:?}: rolls over B");
            assert!(rolled[0].prismatic_beyond && !rolled[0].onto_edge);
            assert!(edge::faces(&body, over_b, None)
                .unwrap()
                .contains(&rolled[0].face));
            assert!(
                !faces.contains(&rolled[0].face),
                "{slope:?}: onto the slope"
            );
        }
    }

    /// The side check of the cylinders' closed form: a face whose arc leaves the edge's point
    /// the other way round its circle from the contact (the shorter arc to the contact is not
    /// the face's, which may run more than half way round) is not judged from that arc. On the
    /// circle of radius 10 about (0, -10) through the origin (its top), the contact at 60 deg
    /// about the axis lies clockwise of the origin (at 90 deg): the profile leads into a face
    /// whose binormal at the origin is +x (clockwise), not into one whose binormal is -x
    /// (counterclockwise, the long way round to the contact). Likewise on a line, and a
    /// contact at the origin or opposite it names no sense.
    #[test]
    fn the_cylinder_closed_form_judges_only_a_face_on_the_contact_s_side() {
        let circle = Profile::Circle {
            c: (0.0, -10.0),
            radius: 10.0,
            side: 1.0,
        };
        let at = |deg: f64| {
            let a = deg.to_radians();
            (10.0 * det::cos(a), -10.0 + 10.0 * det::sin(a))
        };
        let tol = 1e-9;
        assert!(circle.leads_into(at(60.0), (1.0, 0.0), tol));
        assert!(!circle.leads_into(at(60.0), (-1.0, 0.0), tol));
        assert!(circle.leads_into(at(120.0), (-1.0, 0.0), tol));
        assert!(!circle.leads_into(at(120.0), (1.0, 0.0), tol));
        // the shorter arc to the contact, whichever way the face runs
        let travel = circle.travel(at(60.0), at(60.0), tol).unwrap();
        assert!(
            (travel - 10.0 * 30.0_f64.to_radians()).abs() < 1e-12,
            "{travel}"
        );
        // no sense: the contact at the origin or opposite it
        assert!(!circle.leads_into(at(90.0), (1.0, 0.0), tol));
        assert!(!circle.leads_into(at(270.0), (1.0, 0.0), tol));
        assert!(!circle.leads_into((f64::NAN, 0.0), (1.0, 0.0), tol));
        let line = Profile::Line {
            n: (0.0, 1.0),
            h: 0.0,
        };
        assert!(line.leads_into((3.0, 0.0), (1.0, 0.0), tol));
        assert!(!line.leads_into((3.0, 0.0), (-1.0, 0.0), tol));
        assert!(!line.leads_into((0.0, 0.0), (1.0, 0.0), tol));
    }
}
