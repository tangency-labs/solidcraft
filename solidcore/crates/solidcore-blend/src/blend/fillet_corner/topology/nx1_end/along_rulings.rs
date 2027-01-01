//! An End on a cylinder or cone that meets a blended face along a ruling: the wall keeps itself.
//!
//! The cap of an End is a piece of the end face's surface continued ([`super`]), and once the
//! edge between the two is taken away the face has that surface. Continued past every side, a
//! wall that is part of a turn is also turned on round its axis. The turn is added as arcs of
//! their own, each at its own speed, and no cylinder or cone has that parametrisation: the
//! surface lies on the wall's own cylinder and can still not be labelled as one. So the wall
//! came out of the blend as a spline face (#44916).
//!
//! Often nothing lies out there. Where one blended face has an edge with the wall that is one of
//! the wall's rulings (the seam), that face's rail ends on the ruling run on past the vertex, and
//! the cap lies on the wall's side of it. If the other rail ends within the wall's own sweep too,
//! the cap lies between two rulings the wall has, and only the ends of the rulings are to be moved.
//! That keeps the arcs as they are, so the continuation is the wall's own cylinder or cone, on its
//! own axis and radius ([`AnalyticSupport::build`], which proves it).
//!
//! The blended face may run tangent into the wall at the seam ([`band_ends_along_rulings`]), or be
//! a plane that meets it there at an angle ([`band_ends_along_angled_rulings`]). In the second case
//! the wall goes on past the seam on the other side of the plane, so the way the rib goes is
//! settled too. The band lies on one side of the plane, and touches it only at its rail. The plane
//! has the seam in common with the wall, and at most one more ruling. So the rib leaves the seam to
//! the side the band lies on and does not come back to the plane: if the wall rises to that side
//! from the seam into its own sweep, the rib can only leave the sweep over the ruling on the far
//! side. Where that ruling is the other one on the plane (a groove with a round bottom, which
//! starts and ends on the top), it is on the plane as the seam is, and the rib does not come back
//! to it. Nothing of this is taken for granted ([`AngledSeam`]): where a part is not proved, the
//! wall is continued past every side as before.
//!
//! Whether the cap lies there is decided here, before the trace, for a chamfer of constant
//! offsets or a constant round: its section is known in closed form ([`Band`]), and the ruling on
//! the far side of the wall is a line, which must pass it by. The section is the same all along
//! the edge where that is straight between two planes, or a circle between a plane and a cylinder
//! or cone square to it (the rounded end wall of a slot). A wall that is a whole turn has no sides
//! round its axis and is left to the continuation past every side, which keeps it.
//!
//! Not upstream. No recursion.

use super::chord_end::{AlongChords, Chords};
use crate::blend::fillet_geom::p4::rail_crossing_nearest;
use crate::blend::fillet_geom::p5::turned_back_arc;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_tangent_rollover::{planar_section, PlanarSection};
use crate::curve::curve::Curve;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::Line;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side as KnotSide;
use crate::surface::extend::Continuity;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::side::BoxSide;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{p4::NoObject, Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// A whole turn in a cone's STEP parameters, which are degrees round its axis.
const TURN: f64 = 360.0;

/// The sine of the angle between two faces' lines in a section below which they have no crossing
/// to read a blend's centre from.
const PARALLEL: f64 = 1e-9;

/// The angle (radians) the cap's edge along an angled seam may be off the seam's own tangent, as
/// where that edge is built (`fillet_geom::p5`): two degrees.
const CAP_EDGE_ANGLE: f64 = core::f64::consts::PI / 90.0;

/// How far `point` is off the line through `low` and `high`; not a number where they are one.
fn off_line(point: Point3, [low, high]: [Point3; 2]) -> f64 {
    let along = high - low;
    (point - low).cross(along).length() / along.length()
}

/// The rulings of `own`, where it is a cylinder or cone that is part of a turn; `None` for any
/// other surface.
///
/// # Errors
/// Those of making the surface's net.
fn rulings_of(k: &Kernel, own: &Surface) -> Result<Option<Chords>> {
    let SurfaceKind::Cone(wall) = own.kind() else {
        return Ok(None);
    };
    let sweep = own.step_uv_domain_with_nurb(k)?.u_interval().length();
    if sweep.is_nan() || sweep >= TURN {
        return Ok(None);
    }
    // the rulings run along the net's v, or along u when the cone's parameters are swapped
    let along_u = wall.canonical().swap_uv;
    Ok(Some(Chords {
        along_u,
        sides: if along_u {
            &[BoxSide::UMin, BoxSide::UMax]
        } else {
            &[BoxSide::VMin, BoxSide::VMax]
        },
        face_box: own.natural_uv_domain_with_nurb(k)?,
    }))
}

/// The rulings on the two sides of the box of `own` round its axis, each by its two ends.
///
/// # Errors
/// Those of the evaluations.
fn side_rulings(k: &Kernel, own: &Surface, rulings: &Chords) -> Result<[[Point3; 2]; 2]> {
    let (low, high) = (rulings.face_box.min(), rulings.face_box.max());
    let corner = |u: f64, v: f64| own.evaluate_point(k, Point2::new(u, v));
    Ok(if rulings.along_u {
        [
            [corner(low.x, low.y)?, corner(high.x, low.y)?],
            [corner(low.x, high.y)?, corner(high.x, high.y)?],
        ]
    } else {
        [
            [corner(low.x, low.y)?, corner(low.x, high.y)?],
            [corner(high.x, low.y)?, corner(high.x, high.y)?],
        ]
    })
}

/// The vector `v` seen along the blended edge, in the frame of `section`.
fn in_section(section: &PlanarSection, v: Vec3) -> (f64, f64) {
    (v.dot(section.x), v.dot(section.y))
}

/// The section of a straight band between its rails, in the frame of a [`PlanarSection`].
struct Section {
    /// Where it leaves the two blended faces.
    contacts: [(f64, f64); 2],
    /// The centre of a round's arc; a chamfer's section is the straight line.
    centre: Option<(f64, f64)>,
}

impl Section {
    /// Whether the line through `point` along `along` meets the section, its ends included. A
    /// line that runs along the blended edge (`along` nothing) may, and so may one that is not
    /// told (a value not finite).
    fn may_meet(&self, point: (f64, f64), along: (f64, f64)) -> bool {
        let dot = |v: (f64, f64), w: (f64, f64)| v.0 * w.0 + v.1 * w.1;
        let cross = |v: (f64, f64), w: (f64, f64)| v.0 * w.1 - v.1 * w.0;
        let less = |v: (f64, f64), w: (f64, f64)| (v.0 - w.0, v.1 - w.1);
        let [first, second] = self.contacts;
        let square = dot(along, along);
        if square.is_nan() || square <= 0.0 {
            return true;
        }
        let Some(centre) = self.centre else {
            // both ends on one side of the line: it misses the straight section
            let sides = cross(along, less(first, point)) * cross(along, less(second, point));
            return sides.is_nan() || sides <= 0.0;
        };
        // the line's crossings with the whole circle, and whether one is within the arc, which
        // is less than half a turn
        let (start, end) = (less(first, centre), less(second, centre));
        let to = less(point, centre);
        let half = dot(to, along);
        let room = half * half - square * (dot(to, to) - dot(start, start));
        // what the roundings of the products can add up to: a line that close to touching may
        let slack = 16.0 * f64::EPSILON * square * (dot(to, to) + dot(start, start));
        if room.abs() <= slack {
            return true;
        }
        if room < 0.0 {
            return false;
        }
        let turn = cross(start, end);
        let root = room.sqrt();
        [-half - root, -half + root].into_iter().any(|step| {
            let far = step / square;
            let crossing = (to.0 + along.0 * far, to.1 + along.1 * far);
            let (after, before) = (cross(start, crossing) * turn, cross(crossing, end) * turn);
            after.is_nan() || before.is_nan() || (after >= 0.0 && before >= 0.0)
        })
    }
}

/// The band of a circular edge between a plane and a cylinder or cone square to it: its section
/// turned about their axis. Its points are `(r, h)`, the distance from the axis and the height
/// along it from `origin`.
struct TurnedBand {
    origin: Point3,
    axis: Vec3,
    /// The direction from the axis to the corner's vertex.
    out: Vec3,
    /// The blended edge.
    edge: (f64, f64),
    /// Where the band leaves the two blended faces.
    contacts: [(f64, f64); 2],
}

impl TurnedBand {
    /// The band of the signed offsets `offsets` from `faces` that ends at `from`, a point of the
    /// edge. `None` where the faces are no plane and cylinder or cone square to it (as far as the
    /// edge reaches, within `tol`), and where the section reaches the axis.
    ///
    /// # Errors
    /// Those of the topology queries, the drops and the evaluations.
    fn of(
        k: &Kernel,
        target: &Brep,
        faces: [FaceId; 2],
        offsets: [f64; 2],
        from: Point3,
        tol: f64,
    ) -> Result<Option<Self>> {
        let (Some(first), Some(second)) = (
            target.face(faces[0])?.surface.as_ref(),
            target.face(faces[1])?.surface.as_ref(),
        ) else {
            return Ok(None);
        };
        let implicit = |s: &Surface| AnalyticSupport::of(s).map(|support| support.implicit());
        let ((Some(Implicit::Plane { normal, .. }), Some(Implicit::Cone { origin, axis, .. }))
        | (Some(Implicit::Cone { origin, axis, .. }), Some(Implicit::Plane { normal, .. }))) =
            (implicit(first), implicit(second))
        else {
            return Ok(None);
        };
        let up = (from - origin).dot(axis);
        let across = from - origin - axis * up;
        let radius = across.length();
        let Ok(out) = across.unitize() else {
            return Ok(None);
        };
        // the plane is square to the axis: all of it the edge reaches is within `tol` of that
        let lean = normal.cross(axis).length() * radius;
        if lean.is_nan() || lean > tol {
            return Ok(None);
        }
        // each face's surface normal at the vertex, in the plane through the axis
        let mut normals = [(0.0, 0.0); 2];
        for (normal, surface) in normals.iter_mut().zip([first, second]) {
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let foot =
                surface.drop_point::<NoObject>(k, from, &domain, &DropPointOptions::default())?;
            if !foot.success {
                return Ok(None);
            }
            let n = surface.evaluate_normal(k, foot.result_uv, KnotSide::Left, KnotSide::Left)?;
            let (r, h) = (n.dot(out), n.dot(axis));
            let size = det::hypot(r, h);
            if size.is_nan() || size <= 0.0 {
                return Ok(None);
            }
            *normal = (r / size, h / size);
        }
        // the centre is off each face's line through the edge by its offset, and each contact is
        // the centre's foot on that line
        let [(a0, b0), (a1, b1)] = normals;
        let [o0, o1] = offsets;
        let sine = a0 * b1 - b0 * a1;
        if sine.is_nan() || sine.abs() <= PARALLEL {
            return Ok(None);
        }
        let centre = (
            radius + (o0 * b1 - b0 * o1) / sine,
            up + (a0 * o1 - o0 * a1) / sine,
        );
        let contacts = [
            (centre.0 - a0 * o0, centre.1 - b0 * o0),
            (centre.0 - a1 * o1, centre.1 - b1 * o1),
        ];
        let clear = contacts.iter().all(|c| c.0 > tol && c.1.is_finite());
        Ok(clear.then_some(Self {
            origin,
            axis,
            out,
            edge: (radius, up),
            contacts,
        }))
    }

    /// Whether the line through `low` and `high` may meet the band, within `tol`: whether it
    /// passes through the ring that holds the edge and both rails. The section lies in the
    /// triangle of those three points, a round's arc too, which the faces' lines touch at its
    /// ends. A value not finite may.
    fn may_meet(&self, [low, high]: [Point3; 2], tol: f64) -> bool {
        let [first, second] = self.contacts;
        let least_of = |a: f64, b: f64, c: f64| a.min(b).min(c) - tol;
        let most_of = |a: f64, b: f64, c: f64| a.max(b).max(c) + tol;
        let near_axis = least_of(first.0, second.0, self.edge.0);
        let far_out = most_of(first.0, second.0, self.edge.0);
        let bottom = least_of(first.1, second.1, self.edge.1);
        let top = most_of(first.1, second.1, self.edge.1);
        let (start, along) = (low - self.origin, high - low);
        let (up, climb) = (start.dot(self.axis), along.dot(self.axis));
        let (across, drift) = (start - self.axis * up, along - self.axis * climb);
        // the stretch of the line between the ring's two heights
        let (enter, leave) = if climb == 0.0 {
            if up < bottom || up > top {
                return false;
            }
            (f64::NEG_INFINITY, f64::INFINITY)
        } else {
            let (a, b) = ((bottom - up) / climb, (top - up) / climb);
            (a.min(b), a.max(b))
        };
        // the distance from the axis is convex along the line: least at the foot of the axis, or
        // at the end nearest it, and most at an end
        let away = |step: f64| (across + drift * step).length();
        let foot = -across.dot(drift) / drift.dot(drift);
        let nearest = away(foot.max(enter).min(leave));
        let farthest = away(enter).max(away(leave));
        let misses = nearest > far_out || farthest < near_axis;
        !misses
    }

    /// The whole circle of rail `rail`, starting across the axis from the corner's vertex.
    ///
    /// # Errors
    /// Those of making the circle.
    fn rail(&self, k: &Kernel, rail: usize) -> Result<Option<Curve>> {
        let Some(&(radius, height)) = self.contacts.get(rail) else {
            return Ok(None);
        };
        let start = self.out * -1.0;
        let circle = Ellipse::new_circle(
            k,
            self.origin + self.axis * height,
            start,
            self.axis.cross(start),
            Extent1d::from_min_max(0.0, TURN),
            radius,
            &EllipseOptions::default(),
        )?;
        Ok(Some(Curve::from(circle)))
    }
}

/// The band of a constant chamfer or round beside the corner it ends at.
enum Band {
    /// Of a straight edge between two planes, with the size of its section's offsets.
    Straight {
        planes: PlanarSection,
        offsets: [f64; 2],
        section: Section,
    },
    /// Of a circular edge between a plane and a cylinder or cone square to it.
    Turned(TurnedBand),
}

impl Band {
    /// The band of the signed offsets `offsets` from `faces` along `edge`, which ends at the
    /// corner's vertex `at`, a chamfer's (`flat`) or a round's. `None` where its section is not
    /// one of the two known.
    ///
    /// # Errors
    /// Those of the topology queries and of the sections.
    #[allow(clippy::too_many_arguments)] // the blend's edge as the solver holds it
    fn of(
        k: &Kernel,
        target: &Brep,
        edge: EdgeId,
        faces: [FaceId; 2],
        offsets: [f64; 2],
        flat: bool,
        at: VertexId,
        tol: f64,
    ) -> Result<Option<Self>> {
        // the blended edge is the one that ends at this corner
        if !edge::vertices(target, edge, None)?.contains(&Some(at)) {
            return Ok(None);
        }
        let Some(planes) = planar_section(k, target, edge, faces, offsets)? else {
            let from = vertex::point(target, at)?;
            let turned = TurnedBand::of(k, target, faces, offsets, from, tol)?;
            return Ok(turned.map(Self::Turned));
        };
        let (Some(c0), Some(c1)) = (planes.contact(0, offsets[0]), planes.contact(1, offsets[1]))
        else {
            return Ok(None);
        };
        let section = Section {
            contacts: [c0, c1].map(|c| in_section(&planes, c - planes.m)),
            centre: (!flat).then_some(planes.centre),
        };
        Ok(Some(Self::Straight {
            planes,
            offsets,
            section,
        }))
    }

    /// Whether the ruling from `low` to `high`, carried on both ways, may meet the band.
    fn may_meet(&self, [low, high]: [Point3; 2], tol: f64) -> bool {
        match self {
            Self::Straight {
                planes, section, ..
            } => section.may_meet(
                in_section(planes, low - planes.m),
                in_section(planes, high - low),
            ),
            Self::Turned(turned) => turned.may_meet([low, high], tol),
        }
    }

    /// A point where the band leaves blended face `rail`.
    fn contact_point(&self, rail: usize) -> Option<Point3> {
        match self {
            Self::Straight {
                planes, offsets, ..
            } => planes.contact(rail, *offsets.get(rail)?),
            Self::Turned(turned) => {
                let &(radius, height) = turned.contacts.get(rail)?;
                Some(turned.origin + turned.axis * height + turned.out * radius)
            }
        }
    }

    /// Where rail `rail` ends on `surface`, the wall continued by `distance`, at the corner's
    /// vertex `from`: within the edge's length and that distance of it, or the blend uses the
    /// edge up; round a circle, on the vertex's side of the axis. `None` where it does not.
    ///
    /// # Errors
    /// Those of making the rail and of its crossings.
    fn rail_end(
        &self,
        k: &Kernel,
        rail: usize,
        surface: &Surface,
        from: Point3,
        distance: f64,
        tol: f64,
    ) -> Result<Option<Point3>> {
        let curve = match self {
            Self::Straight { planes, .. } => {
                let Some(contact) = self.contact_point(rail) else {
                    return Ok(None);
                };
                let near = contact + planes.d * (from - contact).dot(planes.d);
                let [e0, e1] = planes.ends;
                let reach = e0.distance(e1) + distance;
                Curve::from(Line::create_line_segment(
                    3,
                    near - planes.d * reach,
                    near + planes.d * reach,
                    None,
                )?)
            }
            Self::Turned(turned) => match turned.rail(k, rail)? {
                Some(circle) => circle,
                None => return Ok(None),
            },
        };
        let crossing = rail_crossing_nearest(k, &curve, surface, from, tol)?;
        Ok(crossing.map(|(_, end)| end).filter(|&end| match self {
            Self::Straight { .. } => true,
            Self::Turned(turned) => (end - turned.origin).dot(turned.out) > 0.0,
        }))
    }
}

/// The seam of a wall with a blended plane that meets it at an angle, proved to be one of the
/// wall's rulings.
struct AngledSeam<'a> {
    /// The blended plane.
    plane: &'a Surface,
    /// Its unit normal.
    normal: Vec3,
    /// The ruling, by its ends on the wall's box.
    ruling: [Point3; 2],
    /// The unit direction from the corner's vertex along the seam's edge.
    leaving: Vec3,
    /// The tolerance of the seam's edge, or the corner's where that is larger.
    edge_tol: f64,
    /// The sine of the angle the wall must rise from the plane at the least.
    least_rise: f64,
}

impl<'a> AngledSeam<'a> {
    /// The side edge `seam` at the corner's vertex `at`, between the wall `own` and the blended
    /// face `face`. `None` where that face is not a plane, or the wall's ruling at the vertex does
    /// not hold both of the edge's vertices or does not lie on the plane, within `tol`.
    /// `angle_tol` (radians) is the angle up to which two faces count as tangent.
    ///
    /// # Errors
    /// Those of the topology queries, the drop and the evaluations.
    #[allow(clippy::too_many_arguments)] // the seam, its two faces and the tolerances
    fn of(
        k: &Kernel,
        target: &'a Brep,
        seam: EdgeId,
        face: FaceId,
        at: VertexId,
        own: &Surface,
        rulings: &Chords,
        tol: f64,
        angle_tol: f64,
    ) -> Result<Option<Self>> {
        if edge::edgeuse_of_face(target, seam, Some(face))?.is_none() {
            return Ok(None);
        }
        let Some(plane) = target.face(face)?.surface.as_ref() else {
            return Ok(None);
        };
        let far = match *edge::vertices(target, seam, None)?.as_slice() {
            [Some(first), Some(second)] if first == at && second != at => second,
            [Some(first), Some(second)] if second == at && first != at => first,
            _ => return Ok(None),
        };
        let (from, far) = (vertex::point(target, at)?, vertex::point(target, far)?);
        let edge_tol = edge::tolerance(target, seam)?.max(tol);
        Self::between(
            k,
            plane,
            own,
            rulings,
            [from, far],
            tol,
            edge_tol,
            angle_tol,
        )
    }

    /// [`Self::of`] of the edge from the corner's vertex `from` to `far`, of tolerance `edge_tol`,
    /// between the surfaces `plane` and `own`.
    ///
    /// # Errors
    /// Those of the drop and the evaluations.
    #[allow(clippy::too_many_arguments)] // the seam's two surfaces, its ends and the tolerances
    fn between(
        k: &Kernel,
        plane: &'a Surface,
        own: &Surface,
        rulings: &Chords,
        [from, far]: [Point3; 2],
        tol: f64,
        edge_tol: f64,
        angle_tol: f64,
    ) -> Result<Option<Self>> {
        let Some(Implicit::Plane { origin, normal }) =
            AnalyticSupport::of(plane).map(|support| support.implicit())
        else {
            return Ok(None);
        };
        let foot =
            own.drop_point::<NoObject>(k, from, &rulings.face_box, &DropPointOptions::default())?;
        if !foot.success || from.distance(far) <= tol {
            return Ok(None);
        }
        let Ok(leaving) = (far - from).unitize() else {
            return Ok(None);
        };
        let (low, high) = (rulings.face_box.min(), rulings.face_box.max());
        let station = foot.result_uv;
        let (first, second) = if rulings.along_u {
            (
                Point2::new(low.x, station.y),
                Point2::new(high.x, station.y),
            )
        } else {
            (
                Point2::new(station.x, low.y),
                Point2::new(station.x, high.y),
            )
        };
        let ruling = [
            own.evaluate_point(k, first)?,
            own.evaluate_point(k, second)?,
        ];
        let on_ruling = [from, far].iter().all(|&p| off_line(p, ruling) <= tol);
        let on_plane = ruling
            .iter()
            .chain(&[from, far])
            .all(|&p| (p - origin).dot(normal).abs() <= tol);
        Ok((on_ruling && on_plane).then_some(Self {
            plane,
            normal,
            ruling,
            leaving,
            edge_tol,
            least_rise: det::sin(angle_tol),
        }))
    }

    /// Whether the line through the two points `line` lies on the plane, within `tol`. A value
    /// not finite does not.
    fn plane_holds(&self, line: [Point3; 2], tol: f64) -> bool {
        let [on_plane, _] = self.ruling;
        line.iter()
            .all(|&p| (p - on_plane).dot(self.normal).abs() <= tol)
    }

    /// Whether the wall `own` rises from the plane at an angle, to the side `to` lies on, where it
    /// goes into its sweep from the ruling on the side `side` of its box (0 the low one, 1 the
    /// high one), which the seam is on. `to` is a point of the band off the plane by more than
    /// `tol`, or it does not.
    ///
    /// # Errors
    /// Those of the evaluation.
    fn rises_into_the_sweep(
        &self,
        k: &Kernel,
        own: &Surface,
        rulings: &Chords,
        side: usize,
        to: Point3,
        tol: f64,
    ) -> Result<bool> {
        let [on_plane, _] = self.ruling;
        let height = (to - on_plane).dot(self.normal);
        if height.is_nan() || height.abs() <= tol {
            return Ok(false);
        }
        let (low, high) = (rulings.face_box.min(), rulings.face_box.max());
        let (at, knot_side, inward) = if side == 0 {
            (low, KnotSide::Left, 1.0)
        } else {
            (high, KnotSide::Right, -1.0)
        };
        let uv = if rulings.along_u {
            Point2::new(0.5 * (low.x + high.x), at.y)
        } else {
            Point2::new(at.x, 0.5 * (low.y + high.y))
        };
        let flags = EvaluateFlags {
            u_side: knot_side,
            v_side: knot_side,
            only_upper_half: false,
            non_zero_tangents: false,
        };
        let ders = own.evaluate(k, uv, 1, 1, flags)?;
        // across the rulings
        let (i, j) = if rulings.along_u { (0, 1) } else { (1, 0) };
        let Some(&across) = ders.get(i).and_then(|row| row.get(j)) else {
            return Ok(false);
        };
        let rise = across.dot(self.normal) * inward * height.signum();
        Ok(rise > self.least_rise * across.length())
    }

    /// Whether the cap's edge along the seam, from the corner's vertex `from` to the rail's end
    /// `end`, is found on the plane and the continued wall `wall`. It runs along the wall's
    /// boundary there, so it is asked for here as it is when the cap is built.
    ///
    /// # Errors
    /// Those of the plane's continuation and of the intersection.
    fn cap_edge_is_found(
        &self,
        k: &Kernel,
        wall: &Surface,
        from: Point3,
        end: Point3,
    ) -> Result<bool> {
        let plane = self
            .plane
            .extended_sides(
                k,
                &BoxSide::ALL,
                Continuity::Natural,
                2.0 * from.distance(end),
            )?
            .surface;
        let found = turned_back_arc(
            k,
            [from, end],
            true,
            self.leaving,
            [&plane, wall],
            self.edge_tol,
            CAP_EDGE_ANGLE,
            true,
        )?;
        Ok(found.is_some())
    }
}

/// `grown`, the wall `own` continued by its own net, as the wall's own cylinder or cone where
/// that is proved, else as it came.
///
/// # Errors
/// Only a cancelled or unported step: without the label the End is built as before.
pub(super) fn on_own_label(k: &Kernel, own: &Surface, grown: Surface) -> Result<Surface> {
    let Some(label) = AnalyticSupport::of(own) else {
        return Ok(grown);
    };
    let built = match grown.kind() {
        SurfaceKind::BSpline(form) => label.build(k, form.clone()),
        _ => return Ok(grown),
    };
    match built {
        Ok(wall) => Ok(wall),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(grown),
    }
}

/// The end face's surface `own` continued by `distance` along its rulings only, where the band of
/// the constant chamfer or round `solver` ends between two of them at the corner's vertex `at`
/// (module docs). The blended face there runs tangent into the end face;
/// `other` is the side edge on the other blended face, which that face's rail ends on. `None`
/// where `own` is not part of a turn of a cylinder or cone, the blend is another one, or the rail
/// ends past the wall's sweep: the end face is then continued past every side.
///
/// # Errors
/// Those of the topology queries, of the blend's section, of the continuation along the rulings
/// ([`Surface::extended_sides`], which the continuation past every side asks for as well), and
/// of the rail's crossing with it. None of them means `None`.
#[allow(clippy::too_many_arguments)] // the End as `finish_nx1_end` holds it
pub(super) fn band_ends_along_rulings(
    k: &Kernel,
    target: &Brep,
    solver: &FilletSolver,
    own: &Surface,
    how: Continuity,
    distance: f64,
    at: VertexId,
    other: EdgeId,
    tol: f64,
) -> Result<Option<AlongChords>> {
    ends_along_rulings(k, target, solver, own, how, distance, at, None, other, tol)
}

/// [`band_ends_along_rulings`] where the blended face is a plane that meets the end face at an
/// angle along the side edge `seam`, one of the wall's rulings ([`AngledSeam`]). `angle_tol`
/// (radians) is the angle up to which two faces count as tangent. `None` also where any of that,
/// or the wall's own label on the continuation, is not proved.
///
/// # Errors
/// Only a cancelled step: this is evidence for the shorter continuation, not a new refusal, so
/// without it the end face is continued past every side as before.
#[allow(clippy::too_many_arguments)] // the End as `finish_nx1_end` holds it
pub(super) fn band_ends_along_angled_rulings(
    k: &Kernel,
    target: &Brep,
    solver: &FilletSolver,
    own: &Surface,
    how: Continuity,
    distance: f64,
    at: VertexId,
    [seam, other]: [EdgeId; 2],
    tol: f64,
    angle_tol: f64,
) -> Result<Option<AlongChords>> {
    let seam = Some((seam, angle_tol));
    match ends_along_rulings(k, target, solver, own, how, distance, at, seam, other, tol) {
        Err(e) if !e.is_cancelled() => Ok(None),
        answer => answer,
    }
}

/// [`band_ends_along_rulings`], or with an angled `seam` (and the angle up to which two faces
/// count as tangent) [`band_ends_along_angled_rulings`].
///
/// # Errors
/// Those of [`band_ends_along_rulings`], and of [`AngledSeam::of`].
#[allow(clippy::too_many_arguments)] // the End as `finish_nx1_end` holds it
fn ends_along_rulings(
    k: &Kernel,
    target: &Brep,
    solver: &FilletSolver,
    own: &Surface,
    how: Continuity,
    distance: f64,
    at: VertexId,
    seam: Option<(EdgeId, f64)>,
    other: EdgeId,
    tol: f64,
) -> Result<Option<AlongChords>> {
    let flat = match solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
    {
        Some(FilletSurfaceGeneratorType::Linear) => true,
        Some(FilletSurfaceGeneratorType::Circular) => false,
        _ => return Ok(None),
    };
    let Some(rulings) = rulings_of(k, own)? else {
        return Ok(None);
    };
    let [Some(u0), Some(u1)] = solver.edgeuses else {
        return Ok(None);
    };
    let (Some(edge), Some(f0), Some(f1)) = (
        eu1::edge(target, u0)?,
        eu1::face(target, u0)?,
        eu1::face(target, u1)?,
    ) else {
        return Ok(None);
    };
    let (Some(s0), Some(s1)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let offsets = [s0.surface.offset_distance(), s1.surface.offset_distance()];
    let Some(band) = Band::of(k, target, edge, [f0, f1], offsets, flat, at, tol)? else {
        return Ok(None);
    };
    // the rail on the blended face across from the seam's one: the side edge `other` is that
    // face's edge with the wall
    let on_first = edge::edgeuse_of_face(target, other, Some(f0))?.is_some();
    let on_second = edge::edgeuse_of_face(target, other, Some(f1))?.is_some();
    let (rail, across) = match (on_first, on_second) {
        (true, false) => (0, f1),
        (false, true) => (1, f0),
        _ => return Ok(None),
    };
    let seam = match seam {
        None => None,
        Some((edge, angle_tol)) => {
            match AngledSeam::of(k, target, edge, across, at, own, &rulings, tol, angle_tol)? {
                Some(proved) => Some(proved),
                None => return Ok(None),
            }
        }
    };
    let from = vertex::point(target, at)?;
    between_rulings(
        k,
        &band,
        rail,
        own,
        &rulings,
        how,
        distance,
        from,
        seam.as_ref(),
        tol,
    )
}

/// `own` continued by `distance` along its `rulings` only, where the band's end at the corner's
/// vertex `from` lies between two of them. `rail` is the band's rail across from the seam;
/// `seam` is the seam where the blended face there meets the wall at an angle, and `None` where
/// it runs tangent into it.
///
/// # Errors
/// Those of the evaluations, of the continuation, of the rails' crossings with it and of the
/// cap's edge along an angled seam.
#[allow(clippy::too_many_arguments)] // the band, the wall and the End's measures
fn between_rulings(
    k: &Kernel,
    band: &Band,
    rail: usize,
    own: &Surface,
    rulings: &Chords,
    how: Continuity,
    distance: f64,
    from: Point3,
    seam: Option<&AngledSeam<'_>>,
    tol: f64,
) -> Result<Option<AlongChords>> {
    // The end rib starts on the seam and never comes back to it: past its start it lies under
    // the tangent face, which has only the seam in common with the wall, or on the band's side of
    // the plane, which the wall rises to from the seam (module docs). So it stays on the wall if
    // it does not pass the ruling on the wall's far side, and every ruling is a line.
    for (side, [low, high]) in side_rulings(k, own, rulings)?.into_iter().enumerate() {
        let along = high - low;
        if (from - low).cross(along).length() <= tol * along.length() {
            // the seam
            if let Some(seam) = seam {
                let Some(to) = band.contact_point(rail) else {
                    return Ok(None);
                };
                if !seam.rises_into_the_sweep(k, own, rulings, side, to, tol)? {
                    return Ok(None);
                }
            }
            continue;
        }
        // the wall's other ruling on the blended plane, which the rib does not come back to
        if seam.is_some_and(|seam| seam.plane_holds([low, high], tol)) {
            continue;
        }
        if band.may_meet([low, high], tol) {
            return Ok(None);
        }
    }
    let surface = own.extended_sides(k, rulings.sides, how, distance)?.surface;
    if band
        .rail_end(k, rail, &surface, from, distance, tol)?
        .is_none()
    {
        return Ok(None);
    }
    let surface = on_own_label(k, own, surface)?;
    if let Some(seam) = seam {
        // the label is what the shorter continuation is for
        if !matches!(surface.kind(), SurfaceKind::Cone(_)) {
            return Ok(None);
        }
        // the plane's rail and the cap's edge end on the wall's boundary: both must be found
        let end = band.rail_end(k, 1 - rail, &surface, from, distance, tol)?;
        let Some(end) =
            end.filter(|&end| off_line(end, seam.ruling) <= tol && from.distance(end) > tol)
        else {
            return Ok(None);
        };
        if !seam.cap_edge_is_found(k, &surface, from, end)? {
            return Ok(None);
        }
    }
    Ok(Some(AlongChords {
        surface,
        sides: rulings.sides,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::surface::cone::Cone;
    use crate::surface::plane::Plane;

    /// The line through `low` and `high` against the band of an edge at radius 50 and height 12
    /// about z, cut back 1 along the top and 1 down the wall: the ring from 50 to 51 and from 11
    /// to 12.
    fn meets(low: [f64; 3], high: [f64; 3]) -> bool {
        let band = TurnedBand {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            out: Vec3::new(0.0, -1.0, 0.0),
            edge: (50.0, 12.0),
            contacts: [(51.0, 12.0), (50.0, 11.0)],
        };
        band.may_meet([low, high].map(Vec3::from_array), 1e-9)
    }

    /// Level lines pass under, over, inside of and across the ring; a line along the axis stands
    /// inside, in, or outside of it; a sloped one goes through its heights at one place only.
    #[test]
    fn a_line_meets_a_turned_band_only_through_its_ring() {
        // a pocket's far ruling, at the floor, and one at the band's own height
        assert!(!meets([10.0, -50.0, 8.0], [10.0, -30.0, 8.0]));
        assert!(!meets([10.0, -50.0, 12.5], [10.0, -30.0, 12.5]));
        assert!(meets([10.0, -50.0, 11.5], [10.0, -30.0, 11.5]));
        // past the ring's outside
        assert!(!meets([51.5, 0.0, 11.5], [51.5, 1.0, 11.5]));
        // along the axis
        assert!(!meets([0.0, 49.0, 0.0], [0.0, 49.0, 1.0]));
        assert!(meets([0.0, 50.5, 0.0], [0.0, 50.5, 1.0]));
        assert!(!meets([0.0, 52.0, 0.0], [0.0, 52.0, 1.0]));
        // out by 1 for each 1 up: at the radii 50 to 51 between the heights 11 and 12, or 40 to 41
        assert!(meets([39.0, 0.0, 0.0], [40.0, 0.0, 1.0]));
        assert!(!meets([29.0, 0.0, 0.0], [30.0, 0.0, 1.0]));
        // not a number: it may
        assert!(meets([f64::NAN, 0.0, 11.5], [1.0, 0.0, 11.5]));
    }

    /// The straight section from (0, 0) to (3, 4), and the quarter round about (0, 0) from (5, 0)
    /// to (0, 5): a line meets the section, not its chord carried on or the rest of the circle.
    #[test]
    fn a_line_meets_a_straight_band_only_between_its_rails() {
        let flat = Section {
            contacts: [(0.0, 0.0), (3.0, 4.0)],
            centre: None,
        };
        assert!(flat.may_meet((1.0, 0.0), (0.0, 1.0)));
        assert!(!flat.may_meet((3.5, 0.0), (0.0, 1.0)));
        let round = Section {
            contacts: [(5.0, 0.0), (0.0, 5.0)],
            centre: Some((0.0, 0.0)),
        };
        assert!(round.may_meet((4.0, 0.0), (0.0, 1.0)));
        assert!(!round.may_meet((-4.0, 0.0), (0.0, 1.0)));
        assert!(!round.may_meet((6.0, 0.0), (0.0, 1.0)));
        // one that touches it halfway round, told from a point far along it: the products round
        let touch = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
        for far in [0.0, 7.3, 1.1e3, 1e6, -1e6, 1.234_567_8e7] {
            let point = (touch - far, touch + far);
            assert!(round.may_meet(point, (-1.0, 1.0)), "{far}");
            assert!(round.may_meet(point, (0.3, -0.3)), "{far}");
        }
        assert!(!round.may_meet((touch + 0.01, touch + 0.01), (-1.0, 1.0)));
        // along the blended edge: not told
        assert!(round.may_meet((9.0, 9.0), (0.0, 0.0)));
    }

    /// A pocket's round side wall kept to its rulings, or `None`: of radius 4 about the line
    /// x = 14, z = 9, along y from 0 to 20, from its ruling at z = 12 down to the angle `down`
    /// (degrees below the middle). The edge between the top, a plane at z = `top`, and the pocket's
    /// end wall y = 20 is cut by a 1 x 1 chamfer or a round of radius 1, from y = 21 on the top to
    /// z = 11 on the end wall.
    fn beside_the_end_wall(down: f64, flat: bool, top: f64) -> Option<Surface> {
        let k = Kernel::default();
        let tol = 1e-6;
        // the wall's angle on the top, from the middle: its height over the axis is 3 of 4
        let up = det::asin(0.75).to_degrees();
        let x = 14.0 + 7.0_f64.sqrt();
        // turned from the top ruling downwards
        let start = Vec3::new(7.0_f64.sqrt() / 4.0, 0.0, 0.75);
        let own = Surface::from(Cone::new_cylinder_bounded(
            Vec3::new(14.0, 0.0, 9.0),
            start,
            Vec3::Y.cross(start),
            4.0,
            0.0,
            up + down,
            20.0,
            false,
            false,
            false,
        ));
        let plane = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, top),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 40.0, 40.0),
        ));
        let from = Vec3::new(x, 20.0, 12.0);
        let far = Vec3::new(x, 0.0, 12.0);
        let rulings = rulings_of(&k, &own).unwrap().unwrap();
        let seam = AngledSeam::between(
            &k,
            &plane,
            &own,
            &rulings,
            [from, far],
            tol,
            tol,
            1.0_f64.to_radians(),
        )
        .unwrap()?;
        // the section across the edge, seen along x: its first face the plane, its second the wall
        let m = Vec3::new(5.0, 20.0, 12.0);
        let planes = PlanarSection {
            d: Vec3::X,
            ends: [Vec3::new(-5.0, 20.0, 12.0), from],
            m,
            x: Vec3::Z,
            y: Vec3::new(0.0, -1.0, 0.0),
            n2: [(1.0, 0.0), (0.0, 1.0)],
            centre: (-1.0, -1.0),
        };
        let offsets = [-1.0, -1.0];
        let [c0, c1] = [0, 1].map(|i| planes.contact(i, offsets[i]).unwrap() - m);
        let section = Section {
            contacts: [c0, c1].map(|c| in_section(&planes, c)),
            centre: (!flat).then_some(planes.centre),
        };
        let band = Band::Straight {
            planes,
            offsets,
            section,
        };
        between_rulings(
            &k,
            &band,
            1,
            &own,
            &rulings,
            Continuity::Natural,
            7.5,
            from,
            Some(&seam),
            tol,
        )
        .unwrap()
        .map(|held| held.surface)
    }

    /// A round wall that meets the blended plane at an angle stays its own cylinder where the
    /// band ends within its sweep. The plane's rail ends on the wall's top ruling run on to
    /// y = 21, the end wall's rail at z = 11, 2 over the axis (30 degrees up) and the wall goes on
    /// below that, to the middle or under it.
    #[test]
    fn a_wall_at_an_angle_to_the_plane_keeps_its_cylinder() {
        for flat in [true, false] {
            for down in [0.0, 60.0] {
                let held = beside_the_end_wall(down, flat, 12.0).unwrap();
                let SurfaceKind::Cone(wall) = held.kind() else {
                    panic!("flat {flat} down to {down}: no cylinder");
                };
                assert!(wall.is_cylinder());
                assert!((wall.base_radius() - 4.0).abs() < 1e-9);
            }
        }
    }

    /// A wall that ends at z = 9 + 4 sin 40 = 11.571, over the end wall's rail at z = 11: the band
    /// goes past its lower ruling, so the wall is not kept to its rulings.
    #[test]
    fn a_wall_the_band_runs_past_is_not_kept_to_its_rulings() {
        for flat in [true, false] {
            assert!(beside_the_end_wall(-40.0, flat, 12.0).is_none());
        }
    }

    /// A wall that goes on round the bottom and up the other side to z = 9 + 4 * 0.625 = 11.5: the
    /// end wall's rail ends on it, but its far ruling lies at the band's height.
    #[test]
    fn a_wall_whose_far_ruling_may_meet_the_band_is_not_kept_to_its_rulings() {
        let down = 180.0 + det::asin(0.625).to_degrees();
        for flat in [true, false] {
            assert!(beside_the_end_wall(down, flat, 12.0).is_none());
        }
    }

    /// A wall that goes on round the bottom and up the other side to the plane itself, at z = 12,
    /// 277 degrees in all: its far ruling is level with the plane's rail, but on the plane, which
    /// the band leaves at that rail and does not come back to. The wall stays its own cylinder.
    #[test]
    fn a_wall_that_ends_on_the_plane_again_keeps_its_cylinder() {
        let down = 180.0 + det::asin(0.75).to_degrees();
        for flat in [true, false] {
            let held = beside_the_end_wall(down, flat, 12.0).unwrap();
            let SurfaceKind::Cone(wall) = held.kind() else {
                panic!("flat {flat}: no cylinder");
            };
            assert!(wall.is_cylinder());
            assert!((wall.base_radius() - 4.0).abs() < 1e-9);
        }
    }

    /// A plane 0.01 over the edge's vertices does not hold the wall's ruling: not an angled seam.
    #[test]
    fn a_plane_off_the_ruling_is_no_angled_seam() {
        assert!(beside_the_end_wall(0.0, true, 12.01).is_none());
    }

    /// A quarter of a cylinder rises from its first ruling, at (2, 0), to the side y > 0: to a band
    /// there from the plane y = 0, not to one on the other side or on the plane, and not at all
    /// from the plane x = 2, which it is tangent to.
    #[test]
    fn an_angled_wall_rises_to_the_band_s_side_only() {
        let k = Kernel::default();
        let own = Surface::from(Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            2.0,
            0.0,
            90.0,
            5.0,
            false,
            false,
            false,
        ));
        let rulings = rulings_of(&k, &own).unwrap().unwrap();
        // the side of the box the seam, at y = 0, is on
        let side = side_rulings(&k, &own, &rulings)
            .unwrap()
            .iter()
            .position(|[low, _]| low.y.abs() < 1e-9)
            .unwrap();
        let rises = |x_axis: Vec3, to: [f64; 3]| {
            let plane = Surface::from(Plane::new(
                Vec3::new(2.0, 0.0, 0.0),
                x_axis,
                Vec3::Z,
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
            ));
            let ends = [Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 5.0)];
            AngledSeam::between(&k, &plane, &own, &rulings, ends, 1e-6, 1e-6, 0.01)
                .unwrap()
                .unwrap()
                .rises_into_the_sweep(&k, &own, &rulings, side, Vec3::from_array(to), 1e-6)
                .unwrap()
        };
        assert!(rises(Vec3::X, [3.0, 1.0, 1.0]));
        assert!(!rises(Vec3::X, [3.0, -1.0, 1.0]));
        assert!(!rises(Vec3::X, [3.0, 1e-7, 1.0]));
        assert!(!rises(Vec3::Y, [1.0, 1.0, 1.0]));
        assert!(!rises(Vec3::Y, [3.0, 1.0, 1.0]));
    }
}
