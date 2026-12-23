//! A conical chamfer at the end of a screw: the flanks and the lands end on a cone about the
//! screw's axis before, or instead of, the end plane beyond it.
//!
//! In the screw's coordinates (`u` its unit axis, `rho` the distance from it, `phi` the
//! azimuth, `h` the height), a cone about `u` of semi-angle tangent `T`, its apex at the height
//! `H` and widening along `sigma u` (`sigma = +-1`), is the graph
//!
//! ```text
//! h = H + sigma rho / T.
//! ```
//!
//! The stored axis `w` and apex `A` are off `u` by roundings: `tau >= |w - sigma u|` and
//! `kappa >= |A_perp|`. With `y = x - A`, `y_perp` its part across `w` and `N = |y_perp|`, the
//! cone is `F = N - T (y . w) = 0`. Every point of it with `rho <= R` has `|y| <= L`, where
//! `L = (R + kappa) m / (1 - tau m)` and `m = sqrt(1 + 1 / T^2)`, and with
//! `eps = kappa + L tau`:
//!
//! ```text
//! |N - rho| <= eps,            |F_h|   >= D = T (1 - tau) - tau,
//! |F_rho|   <= 1 + T tau,      |F_phi| <= (rho / (rho - eps) + T) eps,
//! ```
//!
//! so the cone stays a graph over the disk, within `(eps + T L tau) / D` of the one above, with
//! the slopes `|h_rho| <= (1 + T tau) / D` and `|h_phi| <= (rho / (rho - eps) + T) eps / D`.
//! An offset cone is the same cone with its apex moved by some `delta`, and a point of the
//! graph at fixed `rho`, `phi` rises by at most `|delta . u| + (1 + T) |delta_perp| / D`.

use super::{boxed, dot, norm, subtract, Kernel, Result, Surface, SurfaceKind, Vec3};
use crate::surface::cone::Cone;
use crate::surface::procedural_sweep::section_order::{cap_slab, unit_screw_axis, Affine, Flank};
use crate::topology::{edge, topology_traverser::face_edges, Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::box3::{cross, scale, Box3};
use solidcore_kernel::blend::fillet_section::interval::{tan_certified, Ivl};
use std::collections::BTreeSet;

/// The radial cells the flanks' crossing with the cone is bounded on.
const CELLS: u32 = 32;

/// `[0, 1]`: the whole move.
const MOVE: Ivl = Ivl::new(0.0, 1.0);

/// The cone of a finite screw end through the operation (module docs).
struct ConeMotion {
    /// The apex's height `H`.
    apex: Affine,
    /// `sigma / T`.
    slope: Ivl,
    tangent: Ivl,
    /// `tau`.
    tilt: Ivl,
    /// `kappa`.
    shift: Ivl,
    /// `|delta_perp|`.
    transverse_travel: Ivl,
}

/// The bounds of the module docs over the disk of one radius, from one least radius out.
struct Graph {
    /// `eps`.
    off_axis: Ivl,
    /// How far the cone is from the coaxial graph, along the axis.
    height: f64,
    by_radius: Ivl,
    by_angle: Ivl,
    /// The rise of a point at fixed radius and azimuth through the whole move.
    rise: Ivl,
}

/// The unit axis along which `cone` widens, its apex and the tangent of its semi-angle.
pub(super) fn axis_and_apex(cone: &Cone) -> Option<(Box3, Box3, Ivl)> {
    let canonical = cone.canonical();
    let degrees = canonical.semi_angle_deg;
    if degrees == 0.0 || !degrees.is_finite() || degrees.abs() >= 89.0 {
        return None;
    }
    let half_turn = Ivl::checked(std::f64::consts::PI, std::f64::consts::PI);
    let tangent = tan_certified(Ivl::from(degrees.abs()) * half_turn / Ivl::from(180.0));
    if tangent.lo <= 0.0 || !tangent.is_finite() {
        return None;
    }
    let placement = canonical.origin;
    let raw = cross(
        boxed(placement.x_axis().to_array()),
        boxed(placement.y_axis().to_array()),
    );
    let length = norm(raw);
    if length.lo <= 0.0 || !length.is_finite() {
        return None;
    }
    let axis = scale(raw, Ivl::from(degrees.signum()) / length);
    let back = Ivl::from(canonical.radius) / tangent;
    let apex = subtract(boxed(placement.origin().to_array()), scale(axis, back));
    Some((axis, apex, tangent))
}

impl ConeMotion {
    /// The motion of `old` onto `new`: one cone, its apex moved. `None` for any other pair.
    fn new(old: &Cone, new: &Cone, origin: Vec3, axis: Vec3) -> Result<Option<Self>> {
        let (a, b) = (old.canonical(), new.canonical());
        if a.semi_angle_deg.to_bits() != b.semi_angle_deg.to_bits()
            || a.origin.x_axis() != b.origin.x_axis()
            || a.origin.y_axis() != b.origin.y_axis()
        {
            return Ok(None);
        }
        let (Some((widening, from, tangent)), Some((_, to, _))) =
            (axis_and_apex(old), axis_and_apex(new))
        else {
            return Ok(None);
        };
        let unit = unit_screw_axis(axis)?;
        let along = dot(widening, unit);
        let side = if along.lo > 0.0 {
            1.0
        } else if along.hi < 0.0 {
            -1.0
        } else {
            return Ok(None);
        };
        let tilt = norm(subtract(widening, scale(unit, Ivl::from(side))));
        let origin = boxed(origin.to_array());
        let (from, to) = (subtract(from, origin), subtract(to, origin));
        let (height, travel) = (dot(from, unit), subtract(to, from));
        let across = |v: Box3| norm(cross(v, unit));
        Ok(Some(Self {
            apex: Affine {
                origin: height,
                rate: dot(travel, unit),
            },
            slope: Ivl::from(side) / tangent,
            tangent,
            tilt: Ivl::from(tilt.hi),
            // the apex moves along a line: it is farthest off the axis at an end
            shift: Ivl::from(across(from).hull(across(to)).hi),
            transverse_travel: Ivl::from(across(travel).hi),
        }))
    }

    /// The cone as a graph over `radius` (module docs).
    fn graph(&self, radius: Ivl) -> Result<Graph> {
        let one = Ivl::from(1.0);
        let (t, tau) = (self.tangent, self.tilt);
        let fall = t * (one - tau) - tau;
        let m = (one + one / t.square()).sqrt();
        let room = one - tau * m;
        if fall.lo <= 0.0 || room.lo <= 0.0 {
            return Err(super::bad("conical thread end leans too far off the screw"));
        }
        let length = (Ivl::from(radius.hi) + self.shift) * m / room;
        let off_axis = Ivl::from((self.shift + length * tau).hi);
        let least = Ivl::from(radius.lo);
        let clear = least - off_axis;
        if clear.lo <= 0.0 || !off_axis.is_finite() {
            return Err(super::bad(
                "conical thread end does not surround the screw axis",
            ));
        }
        let rise = Ivl::from(self.apex.rate.mag()) + (one + t) * self.transverse_travel / fall;
        let graph = Graph {
            off_axis,
            height: ((off_axis + t * length * tau) / fall).hi,
            by_radius: Ivl::from(((one + t * tau) / fall).hi),
            by_angle: Ivl::from(((least / clear + t) * off_axis / fall).hi),
            rise: Ivl::from(rise.hi),
        };
        if [graph.by_radius, graph.by_angle, graph.rise]
            .into_iter()
            .chain([Ivl::from(graph.height)])
            .all(Ivl::is_finite)
        {
            Ok(graph)
        } else {
            Err(super::bad("conical thread end is unbounded"))
        }
    }

    /// The cone's heights over `radius` through the move.
    fn slab(&self, radius: Ivl) -> Result<Ivl> {
        let off = self.graph(radius)?.height;
        Ok(self.apex.at(MOVE) + self.slope * radius + Ivl::new(-off, off))
    }

    /// How far, along the axis and in screw angle, the crossing of `flank` with the cone moves.
    ///
    /// The crossing at the radius `rho` is at the turn where
    /// `G(rho, lambda) + p phi = h(rho, phi, lambda)`. Follow `rho` from `lower` to `upper` as
    /// a fixed share of the way between the lands: with `rho_phi <= wobble` for a land's
    /// roundings, `phi_lambda (p - |G_rho| rho_phi - |h_rho| rho_phi - |h_phi|)` is at most
    /// `|h_lambda| + |h_rho| |rho_lambda| + |G_lambda|`.
    fn crossing_travel(
        &self,
        flank: &Flank,
        [lower, upper]: [Affine; 2],
        wobble: Ivl,
        rise: Ivl,
        pad: f64,
    ) -> Result<(f64, f64)> {
        let (mut axial, mut angular) = (0.0_f64, 0.0_f64);
        for cell in 0..CELLS {
            let share =
                Ivl::new(f64::from(cell), f64::from(cell + 1)) / Ivl::from(f64::from(CELLS));
            let between = |a: Ivl, b: Ivl| a + (b - a) * share;
            let rho = Affine {
                origin: between(lower.origin, upper.origin),
                rate: between(lower.rate, upper.rate),
            };
            let graph = self.graph(rho.at(MOVE) + Ivl::new(-wobble.hi, wobble.hi))?;
            let domain = flank.domain([rho; 2], MOVE, pad)?;
            let root = flank.inverse(domain, rho, MOVE)?;
            let turning = Ivl::from(rise.mig())
                - (Ivl::from(root.height_by_radius.mag()) + graph.by_radius) * wobble
                - graph.by_angle;
            if turning.lo <= 0.0 {
                return Err(super::bad(
                    "conical thread end crossing is not proved transverse",
                ));
            }
            let outward = Ivl::from(rho.rate.mag());
            let turn = (graph.rise + graph.by_radius * outward + Ivl::from(root.height_rate.mag()))
                / turning;
            let height =
                graph.rise + graph.by_radius * (outward + wobble * turn) + graph.by_angle * turn;
            // the crossing's whole travel on the cone, which is what its support must cover
            let travel = height + outward + wobble * turn;
            if !travel.is_finite() || !turn.is_finite() {
                return Err(super::bad("conical thread end crossing is unbounded"));
            }
            axial = axial.max(travel.hi);
            angular = angular.max(turn.hi);
        }
        Ok((axial, angular))
    }

    /// How far the circle where the cone meets the end plane moves, `heights` the plane's height
    /// on the axis and `lean` its slope across it. At fixed azimuth `F` and the plane's
    /// `h = c + mu rho`, `|mu| <= lean`, give
    /// `|rho_lambda| (|F_rho| - |F_h| lean) <= |F_h| (|c_lambda| + |h_lambda|)`.
    fn rim_travel(&self, heights: Affine, lean: Ivl) -> Result<f64> {
        let height = Affine {
            origin: heights.origin - self.apex.origin,
            rate: heights.rate - self.apex.rate,
        };
        let radius = height.at(MOVE) / self.slope;
        // the circle leaves the coaxial one by the roundings `graph` bounds; twice the
        // radius holds it when they are small against it, which `least` checks
        let least = radius.lo * 0.5;
        if least <= 0.0 || !radius.is_finite() {
            return Err(super::bad("conical thread end has no rim on its end plane"));
        }
        let graph = self.graph(Ivl::new(least, radius.hi * 2.0))?;
        let slip = (Ivl::from(graph.height) + lean * Ivl::from(radius.hi * 2.0)) / self.slope;
        if slip.mag() >= least {
            return Err(super::bad("conical thread end's rim is not isolated"));
        }
        let steep = self.tangent + self.tilt;
        let least = Ivl::from(least);
        let outward = (least - graph.off_axis) / (least + graph.off_axis)
            - self.tangent * self.tilt
            - steep * lean;
        if outward.lo <= 0.0 {
            return Err(super::bad("conical thread end's rim is not transverse"));
        }
        let plane = Ivl::from(heights.rate.mag());
        let across = steep * (plane + graph.rise) / outward;
        Ok((across + plane + lean * across).hi)
    }
}

/// The conical faces of one screw end, on one cone, and the plane they run into.
pub(super) struct ConeEnd {
    pub cap: FaceId,
    pub members: BTreeSet<FaceId>,
    motions: Vec<ConeMotion>,
}

fn cone_of<'a>(k: &Kernel, surface: &'a Surface) -> Result<Option<&'a Cone>> {
    let SurfaceKind::Cone(cone) = surface.kind_with_nurb(k)? else {
        return Ok(None);
    };
    let cone: &Cone = cone;
    Ok((!cone.is_cylinder()).then_some(cone))
}

/// The conical end `start` belongs to. A screw's groove can split the chamfer, so that a piece
/// never meets the end plane: the pieces are the faces on `start`'s own cone. `None` where the
/// face is no cone, its new surface no move of it, or the plane beside the pieces not one.
///
/// # Errors
///
/// Invalid B-rep data.
pub(super) fn conical_end(
    k: &Kernel,
    body: &Brep,
    start: FaceId,
    faces: &[FaceId],
    replacements: &[Surface],
    [origin, axis]: [Vec3; 2],
    rise: Ivl,
) -> Result<Option<ConeEnd>> {
    let Some(first) = body.face(start)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(first) = cone_of(k, first)?.map(Cone::canonical) else {
        return Ok(None);
    };
    let mut members = BTreeSet::new();
    let mut motions = Vec::new();
    for (&id, new) in faces.iter().zip(replacements) {
        k.check_cancelled("offset::screw_reach::cone_end")?;
        let Some(old) = body.face(id)?.surface.as_ref() else {
            return Ok(None);
        };
        let Some(old) = cone_of(k, old)? else {
            continue;
        };
        let canonical = old.canonical();
        if canonical.origin != first.origin
            || canonical.radius.to_bits() != first.radius.to_bits()
            || canonical.semi_angle_deg.to_bits() != first.semi_angle_deg.to_bits()
        {
            continue;
        }
        let Some(new) = cone_of(k, new)? else {
            return Ok(None);
        };
        let Some(motion) = ConeMotion::new(old, new, origin, axis)? else {
            return Err(super::bad(
                "conical thread end's new surface is not a move of its cone",
            ));
        };
        members.insert(id);
        motions.push(motion);
    }
    let mut caps = BTreeSet::new();
    for &member in &members {
        for boundary in face_edges(body, member)? {
            for beside in edge::faces(body, boundary, None)? {
                if members.contains(&beside) {
                    continue;
                }
                let Some(surface) = body.face(beside)?.surface.as_ref() else {
                    return Ok(None);
                };
                let SurfaceKind::Plane(plane) = surface.kind_with_nurb(k)? else {
                    continue;
                };
                // a plane across the screw, not a wall along it
                if cap_slab(plane.position(), origin, axis, rise, 0.0).is_ok() {
                    caps.insert(beside);
                }
            }
        }
    }
    Ok(match (caps.len(), caps.first()) {
        (1, Some(&cap)) => Some(ConeEnd {
            cap,
            members,
            motions,
        }),
        _ => None,
    })
}

impl ConeEnd {
    /// The heights the end takes between the lands `radii` through the move.
    pub(super) fn slab(&self, [lower, upper]: [Affine; 2]) -> Result<Ivl> {
        let radius = lower.at(MOVE).hull(upper.at(MOVE));
        let mut slab: Option<Ivl> = None;
        for motion in &self.motions {
            let next = motion.slab(radius)?;
            slab = Some(slab.map_or(next, |s| s.hull(next)));
        }
        slab.ok_or_else(|| super::bad("conical thread end has no face"))
    }

    /// The travel of the crossing with `flank`, along the cone and in screw angle.
    pub(super) fn crossing_travel(
        &self,
        flank: &Flank,
        radii: [Affine; 2],
        wobble: f64,
        rise: Ivl,
        pad: f64,
    ) -> Result<(f64, f64)> {
        let mut travel = (0.0_f64, 0.0_f64);
        for motion in &self.motions {
            let (along, turn) =
                motion.crossing_travel(flank, radii, Ivl::from(wobble), rise, pad)?;
            travel = (travel.0.max(along), travel.1.max(turn));
        }
        Ok(travel)
    }

    /// The travel of the circle on the end plane, moved from `old` to `new`.
    pub(super) fn rim_travel(
        &self,
        [old, new]: [&crate::geom::axis2_placement::Axis2Placement; 2],
        [origin, axis]: [Vec3; 2],
        rise: Ivl,
    ) -> Result<f64> {
        let normal = cross(
            boxed(new.x_axis().to_array()),
            boxed(new.y_axis().to_array()),
        );
        let unit = unit_screw_axis(axis)?;
        let along = dot(normal, unit);
        if along.mig() <= 0.0 {
            return Err(super::bad("conical thread end has no transverse plane"));
        }
        let lean = Ivl::from((norm(cross(normal, unit)) / Ivl::from(along.mig())).hi);
        let height = |plane| cap_slab(plane, origin, axis, rise, 0.0);
        let before = height(old)?;
        let heights = Affine {
            origin: before,
            rate: height(new)? - before,
        };
        let mut travel = 0.0_f64;
        for motion in &self.motions {
            travel = travel.max(motion.rim_travel(heights, lean)?);
        }
        Ok(travel)
    }

    /// How far the cone itself moves along its normal, at most.
    pub(super) fn displacement(&self) -> f64 {
        self.motions
            .iter()
            .map(|motion| (Ivl::from(motion.apex.rate.mag()) + motion.transverse_travel).hi)
            .fold(0.0, f64::max)
    }
}
