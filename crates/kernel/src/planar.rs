//! The router's planar helpers ([`solidcraft_kernel_api::Planar`]), as `solidcraft_kernel::planar`:
//! the arcs a sketch tool draws from its picks, the circle a curve drawn as short lines lies on, the side of a sketch curve a region lies on, the turn
//! between two path directions, a frame section's corners, paper strokes and the runs a round-joined
//! line is stroked in, where a board's drilled hole reaches, whether a path runs through a
//! profile's inside, and a sketch plane's normal and points
//! as a sketch solver holds them.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Planar;
use solidcraft_kernel_api::record::{Loop2, Plane, Seg2, Vec2, Vec3};

pub use solidcraft_kernel_api::planar::PlanarRefused;

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The unit direction from `from` to `to`; `None` where they coincide or are not finite.
#[must_use]
pub fn unit_between(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.unit_between(from, to),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The unit direction from `from` to `to` turned a quarter turn counter-clockwise; `None` where
/// they coincide or are not finite.
#[must_use]
pub fn left_normal_between(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.left_normal_between(from, to),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The centre and radius of the circle through `from` and `other` that touches the unit direction
/// `dir` at `from`; `None` where the points coincide or `dir` runs along their chord.
#[must_use]
pub fn tangent_arc_centre(from: [f64; 2], other: [f64; 2], dir: [f64; 2]) -> Option<([f64; 2], f64)> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tangent_arc_centre(from, other, dir),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The point of the perpendicular bisector of the chord `start`-`end` nearest `p`: the centre of
/// the arc through both ends that has it; `None` where the ends coincide.
#[must_use]
pub fn bisector_centre(start: [f64; 2], end: [f64; 2], p: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.bisector_centre(start, end, p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the unit direction `dir` at `p` is square to the radius from `centre`, within a
/// millionth; `false` where `p` is on `centre`.
#[must_use]
pub fn is_square_to_radius(centre: [f64; 2], p: [f64; 2], dir: [f64; 2]) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.is_square_to_radius(centre, p, dir),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::is_square_to_radius", false),
    }
}

/// Whether `p` lies on the line through `origin` along `dir`, within `tol` of it; `false` where
/// `dir` is of no length.
#[must_use]
pub fn on_line(p: [f64; 2], origin: [f64; 2], dir: [f64; 2], tol: f64) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.on_line(p, origin, dir, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::on_line", false),
    }
}

/// The centre of the circle through `a`, `b` and `c`; `None` for points on one line.
#[must_use]
pub fn circumcentre(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.circumcentre(a, b, c),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The circle the short lines `lines` (each its two ends) all lie on, as a curve drawn as its
/// chords does, such as a spline edge on paper: its centre and radius. `None` unless there are
/// at least three lines, every end lies on one circle within `tol` times one more than the
/// lines' span, and no line is longer than the radius, so that a few lines meeting at corners
/// on one circle are no arc.
#[must_use]
pub fn lines_on_circle(lines: &[[[f64; 2]; 2]], tol: f64) -> Option<([f64; 2], f64)> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.lines_on_circle(lines, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The circle through `s`, `e` and `t`: its centre, radius and the sweep (radians) of the arc from
/// `s` to `e` that passes through `t`; `None` for points on one line.
#[must_use]
pub fn three_point_circle(s: [f64; 2], e: [f64; 2], t: [f64; 2]) -> Option<([f64; 2], f64, f64)> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.three_point_circle(s, e, t),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The third point of the arc from `s` to `e` for the cursor `h` with a radius or a sweep (radians;
/// the sweep wins when both are given): on the arc of that size whose middle is nearest the cursor.
/// `None`: no such arc.
#[must_use]
pub fn arc_third_point(s: [f64; 2], e: [f64; 2], h: [f64; 2], radius: Option<f64>, sweep: Option<f64>) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arc_third_point(s, e, h, radius, sweep),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The distance between two points (an arc's radius, from its centre and an end).
#[must_use]
pub fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.distance(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::distance", f64::NAN),
    }
}

/// Whether the region on the left of the piece from `a` to `b` of a counter-clockwise loop lies
/// left of the line from `p` to `q` (`Some(true)`) or right of it (`Some(false)`); `None` when the
/// piece is not on that line, within `tol` times its size.
#[must_use]
pub fn left_side_along_line(a: [f64; 2], b: [f64; 2], p: [f64; 2], q: [f64; 2], tol: f64) -> Option<bool> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.left_side_along_line(a, b, p, q, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// Whether the region on the left of an arc piece of a counter-clockwise loop (about `centre` with
/// `radius`, sweeping `sweep` radians) lies inside the circle about `c` of radius `r` (`Some(true)`)
/// or outside it (`Some(false)`); `None` when the piece is not on that circle, within `tol` times its
/// size.
#[must_use]
pub fn left_side_inside_circle(centre: [f64; 2], radius: f64, sweep: f64, c: [f64; 2], r: f64, tol: f64) -> Option<bool> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.left_side_inside_circle(centre, radius, sweep, c, r, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The middle of the shorter piece the circle about `c` of radius `r` is cut into by a crossing `x`
/// and its mirror image across the line from `c` towards `toward`: the piece that faces `toward`
/// when the crossings lie within a right angle of it, else the one facing away. Where two circles
/// cross, the piece of one inside the other faces the other's centre. `None` where `toward` is on
/// `c`.
#[must_use]
pub fn shorter_piece_middle(c: [f64; 2], r: f64, toward: [f64; 2], x: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.shorter_piece_middle(c, r, toward, x),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The angle in radians, in `[0, PI]`, between the planar directions `before` (the first curve's
/// end tangent) and `after` (the next curve's start tangent): 0 where the path runs straight on,
/// `PI` where it doubles back. The directions need not be unit.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn joint_turn(before: [f64; 2], after: [f64; 2]) -> Result<f64, PlanarRefused> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.joint_turn(before, after),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PlanarRefused(NO_KERNEL.into())),
    }
}

/// For each segment of `outline`, whether it is an inside corner's fillet: an arc turning against
/// the outline's winding (an angle's or a channel's root).
#[must_use]
pub fn inside_corner_arcs(outline: &Loop2) -> Vec<bool> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.inside_corner_arcs(outline),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::inside_corner_arcs", Vec::new()),
    }
}

/// Whether `outline` is an open section's, like an angle, a channel or a beam: some corner turns
/// inward. A tube's or a bar's never does.
#[must_use]
pub fn is_open(outline: &Loop2) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.is_open(outline),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::is_open", false),
    }
}

/// How far past `end` along `toward` any point of a member's end leaves the box round a
/// section, `rect` its rectangle's corners in order: the farthest over `end` and the rectangles
/// `sections` placed square to the line at `end` (mm). `None` for a zero `toward`, a degenerate
/// `rect` or every line along the box.
#[must_use]
pub fn reach_through_box(end: Vec3, toward: Vec3, sections: &[[Vec3; 4]], rect: [Vec3; 4]) -> Option<f64> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reach_through_box(end, toward, sections, rect),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// How far past `end` along `toward` a member's end is built to leave the round bars `rounds`
/// (each its axis's ends and radius, mm) that `end` lies in: the farthest any point of its
/// section runs on before leaving such a bar's far side, the section bounded by `sections` (each a
/// rectangle's corners in order, placed at `end`), from 0 to `most`; `Ok(0.0)` where the end meets
/// no bar.
///
/// # Errors
/// The kernel's refusal, in its words: a non-finite point or length, a zero `toward`, or a bad
/// radius for a bar the end lies in.
pub fn reach_through_rounds(end: Vec3, toward: Vec3, sections: &[[Vec3; 4]], rounds: &[(Vec3, Vec3, f64)], most: f64) -> Result<f64, PlanarRefused> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reach_through_rounds(end, toward, sections, rounds, most),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(PlanarRefused(NO_KERNEL.into())),
    }
}

/// Whether the polyline `path` runs through the inside of one of `regions` (each its outer
/// loop and then its holes, each loop a list of corners that closes back to its first), not
/// only along their outline or through one of its corners: a piece of it lies in a region
/// farther than `margin` from every loop, or it crosses a profile thinner than that from one
/// side to the other.
#[must_use]
pub fn path_runs_inside(path: &[[f64; 2]], regions: &[Vec<Vec<[f64; 2]>>], margin: f64) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.path_runs_inside(path, regions, margin),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::path_runs_inside", false),
    }
}

/// The three points a sketch solver holds a circle by, in the orthonormal frame `x`, `y` about
/// `c`, at `radius` and starting `from` radians.
#[must_use]
pub fn circle_points(c: Vec3, x: Vec3, y: Vec3, radius: f64, from: f64) -> [Vec3; 3] {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.circle_points(c, x, y, radius, from),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::circle_points", [Vec3::new(f64::NAN, f64::NAN, f64::NAN); 3]),
    }
}

/// The three points a sketch solver holds a 2D arc's circle by, through its sketch `plane`: its
/// centre `c` and the arc's start `start`, in sketch coordinates.
#[must_use]
pub fn arc_circle_points(c: [f64; 2], start: [f64; 2], plane: &Plane) -> [Vec3; 3] {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arc_circle_points(c, start, plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::arc_circle_points", [Vec3::new(f64::NAN, f64::NAN, f64::NAN); 3]),
    }
}

/// Whether two planes lie on the same support, whichever way each faces.
#[must_use]
pub fn same_plane(a: &Plane, b: &Plane) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.same_plane(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::same_plane", false),
    }
}

/// The normal of an orthonormal plane.
#[must_use]
pub fn plane_normal(plane: &Plane) -> Vec3 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_normal(plane),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::plane_normal", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// Sketch point `point` in space, through its orthonormal plane.
#[must_use]
pub fn plane_point(plane: &Plane, point: Vec2) -> Vec3 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_point(plane, point),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::plane_point", Vec3::new(f64::NAN, f64::NAN, f64::NAN)),
    }
}

/// `point` moved by `fraction` of `displacement`.
#[must_use]
pub fn translate_point(point: Vec2, displacement: Vec2, fraction: f64) -> Vec2 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.translate_point(point, displacement, fraction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::translate_point", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// The directed displacement from `a` to `b` and its length.
#[must_use]
pub fn chord(a: Vec2, b: Vec2) -> (Vec2, f64) {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chord(a, b),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::chord", (Vec2::new(f64::NAN, f64::NAN), f64::NAN)),
    }
}

/// The point at `fraction` (unrestricted) along the chord from `a` to `b`.
#[must_use]
pub fn chord_point(a: Vec2, b: Vec2, fraction: f64) -> Vec2 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.chord_point(a, b, fraction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::chord_point", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// The chord's left unit normal; `None` for a chord too short or not finite.
#[must_use]
pub fn left_unit_normal(a: Vec2, b: Vec2, minimum_length: f64) -> Option<Vec2> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.left_unit_normal(a, b, minimum_length),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A tangent guide's tip from `at` along `tangent`, or at the first fallback length that fits.
#[must_use]
pub fn tangent_guide_tip(at: Vec2, tangent: Vec2, min_length: f64, angle_tolerance: f64, fallback_lengths: &[f64], coord_limit: f64) -> Option<Vec2> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tangent_guide_tip(at, tangent, min_length, angle_tolerance, fallback_lengths, coord_limit),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// `direction` lengthened to `min_length` when it is shorter.
#[must_use]
pub fn lengthen_direction(direction: Vec2, min_length: f64) -> Vec2 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.lengthen_direction(direction, min_length),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::lengthen_direction", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// The stored circular arc from its centre and ends, clockwise when `reversed`.
#[must_use]
pub fn stored_arc(center: Vec2, start: Vec2, end: Vec2, reversed: bool) -> Seg2 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.stored_arc(center, start, end, reversed),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            unanswered("planar::stored_arc", Seg2::Arc { center: Vec2::new(f64::NAN, f64::NAN), radius: f64::NAN, start: f64::NAN, sweep: f64::NAN })
        }
    }
}

/// Whether `stored` keeps the signed sweep and end tangents of `expected`.
#[must_use]
pub fn arc_contacts_match(expected: &Seg2, stored: &Seg2, angle_tolerance: f64) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.arc_contacts_match(expected, stored, angle_tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::arc_contacts_match", false),
    }
}

/// Whether `actual` is `expected` within an absolute and a coordinate-scale allowance.
#[must_use]
pub fn points_agree(actual: Vec2, expected: Vec2, absolute_tolerance: f64) -> bool {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.points_agree(actual, expected, absolute_tolerance),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::points_agree", false),
    }
}

/// The curvature vector at a circular contact, pointing towards `center`.
#[must_use]
pub fn circle_curvature(center: Vec2, point: Vec2, radius: f64) -> Vec2 {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.circle_curvature(center, point, radius),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("planar::circle_curvature", Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// Where the ray's line meets `plane`, as a fraction along the chord between `endpoints`.
#[must_use]
pub fn ray_chord_parameter(plane: &Plane, origin: Vec3, direction: Vec3, endpoints: [Vec2; 2]) -> Option<f64> {
    match which(OpKind::Planar) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ray_chord_parameter(plane, origin, direction, endpoints),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}
