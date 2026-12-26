//! Not upstream (solidcraft#37939): the plan of a draft that uses a round up part way along the
//! two flat walls it is tangent to.
//!
//! Drafted with its walls about a neutral plane across its axis, a round of radius `r0` becomes
//! the cone of radius `r0 + h t` at the height `h` along the pull above that plane
//! ([`cone_draft`]), and stays tangent to both walls: each wall turns by the draft's angle about
//! its contact with the round on the neutral plane. Where `t` leads to zero within the walls the
//! cone ends in its apex. The apex lies on both walls, so on the edge they meet in, and past it
//! that edge is all there is. [`Cone::drafted_about_plane`] cannot give that face: it keeps the
//! round's net, whose far row would have a radius below zero.
//!
//! So the round comes off, the walls are drafted to their sharp edge, and what the cone leaves
//! of the corner goes on (a round in a concave edge, which fills it) or comes off (one on a
//! convex edge). At the distance `z` from the apex the cone's radius is `ρ = z |t|` and the
//! corner between it and the walls, whose contacts are `φ` apart about the axis, has the area
//! `ρ² (tan(φ/2) - φ/2)`: the kite of the two contacts, the axis and the edge, less the cone's
//! sector.
//!
//! That corner narrows to nothing along both contacts, so the piece joined to the body is wider:
//! the wedge between the cone and a second one with the same apex and axis that passes outside
//! the edge, turned from one contact to the other. The rest of the wedge lies behind the walls,
//! in the material (concave) or in the air (convex). Nothing else of the part may be in the
//! wedge: joining or cutting it would fill or cut that away. [`RunOut::faces_in_its_box`] gives
//! the faces that may be there, [`RunOut::is_clear_of`] says from their distance to the wedge
//! that none is, and [`RunOut::leaves_only_the_corner`] checks the volume too.
//!
//! Deviations: none. No recursion.
//!
//! [`Cone::drafted_about_plane`]: crate::surface::cone::Cone::drafted_about_plane

use super::definition::cone_draft;
use super::Draft;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::api_queries::{face_bounding_box, face_reach_tolerance};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, FaceId};
use crate::{Result, SolidError};

/// The most two unit directions may be off square or parallel by for the plan to take them as so.
const SAME_DIRECTION: f64 = 1e-9;

/// The least sine of the angle between the two contacts: walls nearer parallel meet in no edge
/// the plan can place.
const LEAST_TURN: f64 = 1e-6;

/// How far the wedge's outer cone passes outside the edge, as a multiple of the edge's own
/// distance outside the round.
const PAST_EDGE: f64 = 1.25;

/// The most the volume of the wedge behind the walls may differ from its closed form by, as a
/// share of the wedge's: the volume's own accuracy.
const VOLUME_SLACK: f64 = 1e-6;

/// A round whose drafted cone ends in its apex between its walls, and the wedge its corner is
/// made with: a triangle in the half plane of the axis and [`RunOut::radial`], turned
/// right-handed about the axis by [`RunOut::turn`].
#[derive(Debug, Clone, PartialEq)]
pub struct RunOut {
    /// The round's face.
    pub face: FaceId,
    /// The drafted cone's apex.
    pub apex: Point3,
    /// The unit axis, from the apex towards the cone's wide end.
    pub axis: Vec3,
    /// The unit direction from the axis to the wall the wedge starts at.
    pub radial: Vec3,
    /// The angle from that wall's contact to the other's, radians, below a half turn.
    pub turn: f64,
    /// The triangle, each corner `(distance from the axis, distance from the apex along it)`:
    /// the apex, the cone's radius at its wide end, the outer cone's there.
    pub section: [[f64; 2]; 3],
    /// Whether the corner is material the round adds (a concave edge), not material it takes off.
    pub adds: bool,
    /// The body's tolerance.
    pub tolerance: f64,
}

impl RunOut {
    /// The point `(distance from the axis, distance from the apex along it)` of the triangle's
    /// half plane.
    #[must_use]
    pub fn at(&self, [rho, z]: [f64; 2]) -> Point3 {
        self.apex + self.radial * rho + self.axis * z
    }

    /// A point inside the wedge's face on the drafted cone: half way between the contacts, half
    /// way from the apex to the wide end.
    #[must_use]
    pub fn cone_point(&self) -> Point3 {
        let [_, [r, z], _] = self.section;
        let half = 0.5 * self.turn;
        let out = self.radial * det::cos(half) + self.axis.cross(self.radial) * det::sin(half);
        self.apex + out * (0.5 * r) + self.axis * (0.5 * z)
    }

    /// The faces of `b`, the drafted body the wedge is to join or cut, whose boxes meet the box
    /// of the wedge, its walls and its flat end apart (the faces on their planes): no other face
    /// reaches into the wedge. The boxes lie along the coordinates, so which faces these are
    /// depends on how the part is turned, and a face that stands at an angle to them may be far
    /// from the wedge: [`RunOut::is_clear_of`] tells.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a face without a surface; those of the surfaces' kinds
    /// and of the faces' boxes.
    pub fn faces_in_its_box(&self, k: &Kernel, b: &Brep) -> Result<Vec<FaceId>> {
        let [_, [r, z], _] = self.section;
        let v = self.axis.cross(self.radial);
        let other = self.radial * det::cos(self.turn) + v * det::sin(self.turn);
        // the walls pass through the apex and touch the cone, the end lies across the axis
        let slope = r / z;
        let end = self.at([0.0, z]);
        let planes = [
            (self.apex, self.radial - self.axis * slope),
            (self.apex, other - self.axis * slope),
            (end, self.axis),
        ];
        let wedge = self.bounds();
        let mut met = Vec::new();
        for &f in b.face_list() {
            let surface = b.face(f)?.surface.as_ref().ok_or_else(|| {
                SolidError::invalid_input(
                    "offset::draft::run_out::faces_in_its_box",
                    "a face without a surface",
                )
            })?;
            if let SurfaceKind::Plane(plane) = surface.kind_with_nurb(k)? {
                let n = plane.position().z_axis();
                let origin = plane.position().origin();
                if planes.iter().any(|&(through, m)| {
                    n.cross(m).length() <= SAME_DIRECTION * m.length()
                        && (origin - through).dot(m).abs() <= self.tolerance * m.length()
                }) {
                    continue;
                }
            }
            let mut face = face_bounding_box(k, b, f, true)?;
            face.expand_absolute(face_reach_tolerance(b, f)?);
            if face.min.x <= wedge.max.x
                && wedge.min.x <= face.max.x
                && face.min.y <= wedge.max.y
                && wedge.min.y <= face.max.y
                && face.min.z <= wedge.max.z
                && wedge.min.z <= face.max.z
            {
                met.push(f);
            }
        }
        Ok(met)
    }

    /// Whether none of the faces `faces` of `b` reaches into the wedge, `distance` the least one
    /// between them and the wedge's own faces. A face further from those than it reaches past
    /// itself crosses none of them, so it is all inside the wedge or all outside, as its
    /// vertices are. Distances and sides turn with the part, so the answer is the same however
    /// it stands. A face with no vertex to tell by is taken to reach in.
    ///
    /// # Errors
    ///
    /// Those of the faces' tolerances and vertices.
    pub fn is_clear_of(&self, b: &Brep, faces: &[FaceId], distance: f64) -> Result<bool> {
        for &f in faces {
            if distance <= self.tolerance.max(face_reach_tolerance(b, f)?) {
                return Ok(false);
            }
            let vertices = face4::vertices(b, f, None, false, None)?;
            if vertices.is_empty() {
                return Ok(false);
            }
            for v in vertices {
                if self.holds(vertex::point(b, v)?) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Whether `p` lies in the wedge: between the apex and the wide end, between the two cones,
    /// and between the two contacts about the axis.
    fn holds(&self, p: Point3) -> bool {
        let [_, [r, wide], [outer, _]] = self.section;
        let from = p - self.apex;
        let z = from.dot(self.axis);
        let out = from - self.axis * z;
        let rho = out.length();
        let v = self.axis.cross(self.radial);
        let angle = det::atan2(out.dot(v), out.dot(self.radial));
        (0.0..=wide).contains(&z)
            && (r * z..=outer * z).contains(&(rho * wide))
            && (0.0..=self.turn).contains(&angle)
    }

    /// A box that holds the wedge: its apex, and at the wide end the axis and the outer arc,
    /// whose furthest points along a coordinate are its ends or where the arc turns back.
    fn bounds(&self) -> Extent3d {
        let [_, [_, z], [outer, _]] = self.section;
        let (u, v) = (self.radial, self.axis.cross(self.radial));
        let centre = self.at([0.0, z]);
        let mut bounds = Extent3d::from_points(self.apex, centre);
        let turns_back = |along: f64, across: f64| {
            let furthest = det::atan2(across, along);
            [furthest, furthest + std::f64::consts::PI]
        };
        let [x0, x1] = turns_back(u.x, v.x);
        let [y0, y1] = turns_back(u.y, v.y);
        let [z0, z1] = turns_back(u.z, v.z);
        let angles = [0.0, self.turn, x0, x1, y0, y1, z0, z1];
        for angle in angles {
            let angle = if angle < 0.0 {
                angle + std::f64::consts::TAU
            } else {
                angle
            };
            if angle <= self.turn {
                bounds.add_point(centre + (u * det::cos(angle) + v * det::sin(angle)) * outer);
            }
        }
        bounds
    }

    /// Whether `behind`, the volume of the wedge's part behind the drafted walls (in the
    /// material where the round adds, in the air where it takes off), is the whole wedge less
    /// the corner between the walls and the cone: nothing else of the part is in the wedge's
    /// way, and it reaches through no wall.
    ///
    /// Each section of the wedge and of the corner shrinks to the apex in proportion, so a
    /// volume is its section's area at the wide end times a third of the height: `φ/2 (R² - r²)`
    /// for the wedge, `r² (tan(φ/2) - φ/2)` for the corner.
    #[must_use]
    pub fn leaves_only_the_corner(&self, behind: f64) -> bool {
        let [_, [r, z], [outer, _]] = self.section;
        let half = 0.5 * self.turn;
        let wedge = half * (outer * outer - r * r) * z / 3.0;
        let corner = (det::tan(half) - half) * r * r * z / 3.0;
        (behind - (wedge - corner)).abs() <= VOLUME_SLACK * wedge
    }
}

/// What the draft makes of one picked face.
enum Drafted {
    /// The face is no round whose cone ends within it.
    Stays,
    /// A round that runs out between its walls.
    RunsOut(RunOut),
    /// A cone that ends within the face, not as this plan has it.
    Closes,
}

/// The rounds among the faces `picked` of `b` that the draft `draft` uses up part way: each a
/// cylinder about the pull between two flat walls it is tangent to, picked too, with a flat end
/// across the axis at its wide end and four edges in all, the neutral plane across the axis.
/// `None` where no picked round runs out, or a picked cone ends within its face in another way (a
/// pin that closes on its own axis): the draft is then refused as it is.
///
/// # Errors
///
/// Those of the surfaces' kinds and of the topology queries.
pub fn plan(k: &Kernel, b: &Brep, picked: &[FaceId], draft: &Draft) -> Result<Option<Vec<RunOut>>> {
    let mut found = Vec::new();
    for &f in picked {
        match drafted(k, b, f, picked, draft)? {
            Drafted::Stays => {}
            Drafted::RunsOut(r) => found.push(r),
            Drafted::Closes => return Ok(None),
        }
    }
    Ok((!found.is_empty()).then_some(found))
}

/// What `draft` makes of the picked face `f`.
///
/// # Errors
///
/// As [`plan`].
fn drafted(k: &Kernel, b: &Brep, f: FaceId, picked: &[FaceId], draft: &Draft) -> Result<Drafted> {
    let (Some(surface), Some(outer)) = (b.face(f)?.surface.as_ref(), outer_faceuse(b, f)?) else {
        return Ok(Drafted::Closes);
    };
    let outward = b.faceuse(outer)?.orientation == OrientType::Same;
    let cone = match surface.kind_with_nurb(k)? {
        SurfaceKind::Cone(c) if c.is_cylinder() => c,
        _ => return Ok(Drafted::Stays),
    };
    let Ok(d) = cone_draft(cone, outward, draft)? else {
        return Ok(Drafted::Closes);
    };
    // no slope: a cylinder still
    if d.turned == 0.0 {
        return Ok(Drafted::Stays);
    }
    let tolerance = b.tolerance();
    let apex = d.centre - d.along * (d.r0 / d.turned);
    let axis = d.along * d.turned.signum();
    let height = |p: Point3| (p - apex).dot(axis);
    let (mut near, mut wide) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in face4::vertices(b, f, None, false, None)? {
        let h = height(vertex::point(b, v)?);
        near = near.min(h);
        wide = wide.max(h);
    }
    if near > tolerance {
        return Ok(Drafted::Stays);
    }
    if !(wide > tolerance && wide.is_finite())
        || draft.neutral_normal().cross(axis).length() > SAME_DIRECTION
    {
        return Ok(Drafted::Closes);
    }
    // the faces round it: two walls a radius from the axis, and a flat end at the wide end
    let edges = face4::edges(b, f, None, false, None)?;
    let mut contacts = Vec::new();
    let mut ended = false;
    for &e in &edges {
        let on = edge::faces(b, e, None)?;
        let across = match on.as_slice() {
            [g, h] if *g == f && *h != f => *h,
            [g, h] if *h == f && *g != f => *g,
            _ => return Ok(Drafted::Closes),
        };
        let Some(SurfaceKind::Plane(plane)) = b.face(across)?.surface.as_ref().map(Surface::kind)
        else {
            continue;
        };
        let n = plane.position().z_axis();
        let off = (plane.position().origin() - apex).dot(n);
        if n.dot(axis).abs() <= SAME_DIRECTION {
            if (off.abs() - d.r0).abs() <= tolerance && picked.contains(&across) {
                contacts.push(n * off.signum());
            }
        } else if n.cross(axis).length() <= SAME_DIRECTION {
            ended |= (height(plane.position().origin()) - wide).abs() <= tolerance;
        }
    }
    let &[one, other] = contacts.as_slice() else {
        return Ok(Drafted::Closes);
    };
    let turning = one.cross(other).dot(axis);
    if edges.len() != 4 || !ended || turning.abs() <= LEAST_TURN {
        return Ok(Drafted::Closes);
    }
    let radial = if turning > 0.0 { one } else { other };
    let turn = det::atan2(turning.abs(), one.dot(other));
    // the wide end's radius, and the edge's distance from the axis there
    let r = wide * d.turned.abs();
    let edge_at = r / det::cos(0.5 * turn);
    Ok(Drafted::RunsOut(RunOut {
        face: f,
        apex,
        axis,
        radial,
        turn,
        section: [[0.0, 0.0], [r, wide], [r + PAST_EDGE * (edge_at - r), wide]],
        // a face that looks towards its axis rounds a concave edge
        adds: d.lean < 0.0,
        tolerance,
    }))
}
