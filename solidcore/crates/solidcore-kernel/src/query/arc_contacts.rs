//! Where a circular arc drawn on a plane meets the faces of a B-rep ([`arc_face_contacts`]) or
//! other segments of the same plane ([`first_arc_segment_contact`]), as lengths along the arc.
//!
//! A path that runs on along its own circle stops at the first of these, and a wall about it a little
//! further, where both its faces are in the material ([`seated_run`]). The arc is the kernel's
//! exact circle and the meetings are its curve solves, so nothing is stepped over.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use core::f64::consts::TAU;

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::eval::Frame;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::api_intersectors::{curve_crossings, curve_face_contacts};
use crate::kernel::Kernel;
use crate::math::det;
use crate::prism::profile::{axes, curve_on_frame, to_world, Seg2};
use crate::query::face::calculate_bounding_box;
use crate::topology::Brep;

const OP: &str = "query::arc_contacts";

/// An arc of a frame's plane, moved along the frame's normal, as the kernel's curve and as the
/// numbers it is read back by.
struct PlacedArc {
    curve: Curve,
    centre: Point3,
    /// The unit direction from the centre to the arc's start, and the one a quarter turn on.
    axes: [Vec3; 2],
    radius: f64,
    turn: f64,
}

impl PlacedArc {
    fn new(k: &Kernel, frame: &Frame, level: f64, arc: &Seg2) -> Result<Self> {
        let Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } = *arc
        else {
            return Err(SolidError::invalid_input(OP, "a segment that is no arc"));
        };
        // Refuses a malformed arc and a frame whose axes are not square.
        let curve = curve_on_frame(k, frame, level, arc)?;
        let (_, x, y, _) = axes(frame);
        let ahead = if sweep < 0.0 { -1.0 } else { 1.0 };
        let (c, s) = (det::cos(start), det::sin(start));
        Ok(Self {
            curve,
            centre: to_world(frame, center, level),
            axes: [x * c + y * s, (y * c - x * s) * ahead],
            radius,
            turn: sweep.abs().min(TAU),
        })
    }

    /// The length from the arc's start to its point `p` at the curve's parameter `t`. The share of
    /// a circle's rational quadratic run through at `t` is not that of its angle, but less than a
    /// quarter turn from it, which tells the start of a nearly closed arc from its end.
    fn length_to(&self, p: Point3, t: f64) -> f64 {
        let d = p - self.centre;
        let angle = det::atan2(d.dot(self.axes[1]), d.dot(self.axes[0]));
        let range = self.curve.natural_interval();
        let near = (t - range.min()) / (range.max() - range.min()) * self.turn;
        let angle = angle + TAU * ((near - angle) / TAU).round();
        angle.clamp(0.0, self.turn) * self.radius
    }

    /// The box round the arc's whole circle.
    fn bounds(&self) -> Extent3d {
        let [x, y] = self.axes;
        let half = |a: f64, b: f64| self.radius * (a * a + b * b).sqrt();
        let r = Vec3::new(half(x.x, y.x), half(x.y, y.y), half(x.z, y.z));
        Extent3d::from_points(self.centre - r, self.centre + r)
    }
}

/// The lengths along `arc`, a [`Seg2::Arc`] on `frame` moved by `level` along its normal, where it
/// meets a face of `b` within `tolerance`, in order. A stretch along a face gives its two ends. A
/// meeting on an edge is given for each of its faces. Empty where the arc meets no face.
///
/// The solves may add UV trim curves to `b`, as a point classification does.
///
/// # Errors
///
/// `InvalidInput` for a segment that is no arc, and those of [`curve_on_frame`]; those of the face
/// boxes and of [`curve_face_contacts`].
pub fn arc_face_contacts(
    k: &Kernel,
    b: &mut Brep,
    frame: &Frame,
    level: f64,
    arc: &Seg2,
    tolerance: f64,
) -> Result<Vec<f64>> {
    let arc = PlacedArc::new(k, frame, level, arc)?;
    let near = arc.bounds();
    let mut lengths = Vec::new();
    for f in b.face_list().to_vec() {
        k.check_cancelled(OP)?;
        if near.are_disjoint(&calculate_bounding_box(k, &mut *b, f, false)?, tolerance) {
            continue;
        }
        for contact in curve_face_contacts(k, &arc.curve, b, f, tolerance)? {
            for t in contact.t {
                lengths.push(arc.length_to(arc.curve.evaluate_point(k, t)?, t));
            }
        }
    }
    lengths.sort_by(f64::total_cmp);
    lengths.dedup();
    Ok(lengths)
}

/// The length along `arc`, a [`Seg2::Arc`], to the first place it meets one of `others`, segments
/// of the same plane, within `tolerance`. `None` where it meets none of them.
///
/// # Errors
///
/// `InvalidInput` for a segment that is no arc, and those of [`curve_on_frame`] for any of the
/// segments; those of [`curve_crossings`].
pub fn first_arc_segment_contact(
    k: &Kernel,
    arc: &Seg2,
    others: &[Seg2],
    tolerance: f64,
) -> Result<Option<f64>> {
    let frame = Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let arc = PlacedArc::new(k, &frame, 0.0, arc)?;
    let along = arc.curve.natural_interval();
    let mut first: Option<f64> = None;
    for other in others {
        let other = curve_on_frame(k, &frame, 0.0, other)?;
        let range = other.natural_interval();
        for (t, _) in curve_crossings(k, &arc.curve, &along, &other, &range, None, tolerance)? {
            let length = arc.length_to(arc.curve.evaluate_point(k, t)?, t);
            first = Some(first.map_or(length, |f| f.min(length)));
        }
    }
    Ok(first)
}

/// How far a wall of `thickness` about its path runs on, from where the path first meets a
/// support at `first`, until both of the wall's faces are in the material: a support that curves
/// or leans across the thickness is met later at the faces than at the middle. `contacts` are the
/// distances at which the path and its copies on the wall's two faces meet the supports.
/// `seated` tells whether both faces are in the material at a distance. The wall goes on into the
/// material by a twentieth of the thickness for a clear overlap, at most half way to the next
/// contact, so it does not come out of a thin support. Where no contact within the thickness seats
/// both faces (a support smaller than the wall), it stops the same overlap past `first`.
///
/// # Errors
/// Propagates a failed `seated`.
pub fn seated_run<E>(
    first: f64,
    mut contacts: Vec<f64>,
    thickness: f64,
    seated: impl Fn(f64) -> core::result::Result<bool, E>,
) -> core::result::Result<f64, E> {
    contacts.retain(|d| d.is_finite() && *d >= first);
    contacts.sort_by(f64::total_cmp);
    let overlap = thickness * 0.05;
    let into = |from: f64| {
        // Contacts of the wall's three lines on one square face are one place.
        let same = 1e-6 * (1. + from.abs());
        let next = contacts.iter().copied().find(|d| *d > from + same);
        from + next.map_or(overlap, |next| overlap.min(0.5 * (next - from)))
    };
    for &at in contacts.iter().take_while(|d| **d <= first + thickness) {
        let run = into(at);
        if seated(run)? {
            return Ok(run);
        }
    }
    Ok(into(first))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Supports met at 8 in the middle and 8.3 at both faces, and left again at 9 and 9.4: the
    /// wall, 2 thick, goes on a twentieth of that past 8.3.
    #[test]
    fn seated_run_waits_for_both_faces_and_stays_in_a_thin_support() {
        let run = |contacts: &[f64], from: f64, to: f64| {
            seated_run(8.0, contacts.to_vec(), 2.0, |d| {
                Ok::<_, ()>((from..=to).contains(&d))
            })
            .unwrap()
        };
        assert!((run(&[8.0, 8.3, 8.3, 9.0, 9.4], 8.3, 9.0) - 8.4).abs() < 1e-12);
        // Half way through a sheet 0.1 thick.
        assert!((run(&[8.0, 8.0, 8.0, 8.1, 8.1, 8.1], 8.0, 8.1) - 8.05).abs() < 1e-12);
        // A support lower than the wall never holds both faces.
        assert!((run(&[8.0, 12.0], 20.0, 21.0) - 8.1).abs() < 1e-12);
        // One that holds them only past the thickness is another support.
        assert!((run(&[8.0, 10.5, 12.0], 10.5, 12.0) - 8.1).abs() < 1e-12);
    }
}
