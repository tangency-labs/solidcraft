//! Planar helpers ([`Planar`]): the arcs a sketch tool draws from its picks, the circle a curve
//! drawn as short lines lies on, the side of a sketch curve a region lies on, the turn between two path directions, a frame section's corners, paper
//! strokes and the runs a round-joined line is stroked in, where a board's drilled hole reaches,
//! whether a path runs through a profile's inside, a sketch loop's area terms, whether two segments meet, a regular polygon on
//! an edge, and a sketch plane's normal and points as a sketch solver holds them. Plain numbers and the
//! record's values in, plain numbers out.

use cad_values::{Loop2, Plane, Vec2, Vec3};

use crate::Backend;

/// A planar helper the kernel refuses, in its words: a direction not finite or of no length.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PlanarRefused(pub String);

/// The planar helpers of one kernel ([`crate::OpKind::Planar`]).
pub trait Planar: Backend {
    /// The unit direction from `from` to `to`; `None` where they coincide or are not finite.
    fn unit_between(&self, from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]>;
    /// The unit direction from `from` to `to` turned a quarter turn counter-clockwise; `None` where
    /// they coincide or are not finite.
    fn left_normal_between(&self, from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]>;
    /// The centre and radius of the circle through `from` and `other` that touches the unit
    /// direction `dir` at `from`; `None` where the points coincide or `dir` runs along their chord.
    fn tangent_arc_centre(&self, from: [f64; 2], other: [f64; 2], dir: [f64; 2]) -> Option<([f64; 2], f64)>;
    /// The point of the perpendicular bisector of the chord `start`-`end` nearest `p`: the centre
    /// of the arc through both ends that has it; `None` where the ends coincide.
    fn bisector_centre(&self, start: [f64; 2], end: [f64; 2], p: [f64; 2]) -> Option<[f64; 2]>;
    /// Whether the unit direction `dir` at `p` is square to the radius from `centre`, within a
    /// millionth; `false` where `p` is on `centre`.
    fn is_square_to_radius(&self, centre: [f64; 2], p: [f64; 2], dir: [f64; 2]) -> bool;
    /// Whether `p` lies on the line through `origin` along `dir`, within `tol` of it; `false`
    /// where `dir` is of no length.
    fn on_line(&self, p: [f64; 2], origin: [f64; 2], dir: [f64; 2], tol: f64) -> bool;
    /// The centre of the circle through `a`, `b` and `c`; `None` for points on one line.
    fn circumcentre(&self, a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]>;
    /// The circle the short lines `lines` (each its two ends) all lie on, as a curve drawn as its
    /// chords does, such as a spline edge on paper: its centre and radius. `None` unless there are
    /// at least three lines, every end lies on one circle within `tol` times one more than the
    /// lines' span, and no line is longer than the radius, so that a few lines meeting at corners
    /// on one circle are no arc.
    fn lines_on_circle(&self, lines: &[[[f64; 2]; 2]], tol: f64) -> Option<([f64; 2], f64)>;
    /// The circle through `s`, `e` and `t`: its centre, radius and the sweep (radians) of the arc
    /// from `s` to `e` that passes through `t`; `None` for points on one line.
    fn three_point_circle(&self, s: [f64; 2], e: [f64; 2], t: [f64; 2]) -> Option<([f64; 2], f64, f64)>;
    /// The third point of the arc from `s` to `e` for the cursor `h` with a radius or a sweep
    /// (radians; the sweep wins when both are given): on the arc of that size whose middle is
    /// nearest the cursor. `None`: no such arc.
    fn arc_third_point(&self, s: [f64; 2], e: [f64; 2], h: [f64; 2], radius: Option<f64>, sweep: Option<f64>) -> Option<[f64; 2]>;
    /// The distance between two points (an arc's radius, from its centre and an end).
    fn distance(&self, a: [f64; 2], b: [f64; 2]) -> f64;
    /// Whether the region on the left of the piece from `a` to `b` of a counter-clockwise loop
    /// lies left of the line from `p` to `q` (`Some(true)`) or right of it (`Some(false)`);
    /// `None` when the piece is not on that line, within `tol` times its size.
    fn left_side_along_line(&self, a: [f64; 2], b: [f64; 2], p: [f64; 2], q: [f64; 2], tol: f64) -> Option<bool>;
    /// Whether the region on the left of an arc piece of a counter-clockwise loop (about `centre`
    /// with `radius`, sweeping `sweep` radians) lies inside the circle about `c` of radius `r`
    /// (`Some(true)`) or outside it (`Some(false)`); `None` when the piece is not on that circle,
    /// within `tol` times its size.
    fn left_side_inside_circle(&self, centre: [f64; 2], radius: f64, sweep: f64, c: [f64; 2], r: f64, tol: f64) -> Option<bool>;
    /// The middle of the shorter piece the circle about `c` of radius `r` is cut into by a crossing `x`
    /// and its mirror image across the line from `c` towards `toward`: the piece that faces `toward`
    /// when the crossings lie within a right angle of it, else the one facing away. Where two circles
    /// cross, the piece of one inside the other faces the other's centre. `None` where `toward` is on
    /// `c`.
    fn shorter_piece_middle(&self, c: [f64; 2], r: f64, toward: [f64; 2], x: [f64; 2]) -> Option<[f64; 2]>;
    /// Twice the signed area the segment from `p` to `q` sweeps about the origin: its term of a
    /// closed loop's area sum (positive counter-clockwise).
    fn line_twice_area(&self, p: [f64; 2], q: [f64; 2]) -> f64;
    /// Twice the signed area the arc about `centre` from `start` counter-clockwise to `end` sweeps
    /// about the origin: its term of a closed loop's area sum. Run from `end` to `start` it negates.
    fn arc_twice_area(&self, centre: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64;
    /// The length of the counter-clockwise arc about `centre` from `start` to `end`.
    fn arc_length(&self, centre: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64;
    /// A step (0 to 1) of points turning about `centre`, each move its starting and ending point.
    /// Radius changes linearly and turns follow the first point's shortest turn.
    fn polar_turn_step(&self, centre: [f64; 2], moves: &[([f64; 2], [f64; 2])], t: f64) -> Vec<[f64; 2]>;
    /// Whether the segments `a`-`b` and `c`-`d` meet, within `tol`: they cross, or an end of one
    /// lies within `tol` of the other.
    fn segments_meet(&self, a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2], tol: f64) -> bool;
    /// The regular polygon of `sides` sides with the edge from `a` to `b`, on the edge's left: its
    /// centre, the radius of its corners' circle and the angle of `a` from the centre; `None` where
    /// the ends coincide.
    fn regular_polygon_on_edge(&self, a: [f64; 2], b: [f64; 2], sides: usize) -> Option<([f64; 2], f64, f64)>;
    /// Whether the unit direction from `centre` to `p` is within `tolerance` of the unit direction
    /// `dir`; `None` where `p` is on `centre`.
    fn faces_direction(&self, centre: [f64; 2], p: [f64; 2], dir: [f64; 2], tolerance: f64) -> Option<bool>;
    /// The angle in radians, in `[0, PI]`, between the planar directions `before` (the first
    /// curve's end tangent) and `after` (the next curve's start tangent): 0 where the path runs
    /// straight on, `PI` where it doubles back. The directions need not be unit.
    fn joint_turn(&self, before: [f64; 2], after: [f64; 2]) -> Result<f64, PlanarRefused>;
    /// For each segment of `outline`, whether it is an inside corner's fillet: an arc turning
    /// against the outline's winding (an angle's or a channel's root).
    fn inside_corner_arcs(&self, outline: &Loop2) -> Vec<bool>;
    /// Whether `outline` is an open section's, like an angle, a channel or a beam: some corner
    /// turns inward. A tube's or a bar's never does.
    fn is_open(&self, outline: &Loop2) -> bool;
    /// How far past `end` along `toward` any point of a member's end leaves the box round a
    /// section, `rect` its rectangle's corners in order: the farthest over `end` and the rectangles
    /// `sections` placed square to the line at `end` (mm). `None` for a zero `toward`, a degenerate
    /// `rect` or every line along the box.
    fn reach_through_box(&self, end: Vec3, toward: Vec3, sections: &[[Vec3; 4]], rect: [Vec3; 4]) -> Option<f64>;
    /// How far past `end` along `toward` a member's end is built to leave the round bars `rounds`
    /// (each its axis's ends and radius, mm) that `end` lies in: the farthest any point of its
    /// section runs on before leaving such a bar's far side, the section bounded by `sections` (each a
    /// rectangle's corners in order, placed at `end`), from 0 to `most`; `Ok(0.0)` where the end meets
    /// no bar.
    ///
    /// # Errors
    /// The kernel's refusal, in its words: a non-finite point or length, a zero `toward`, or a bad
    /// radius for a bar the end lies in.
    fn reach_through_rounds(
        &self,
        end: Vec3,
        toward: Vec3,
        sections: &[[Vec3; 4]],
        rounds: &[(Vec3, Vec3, f64)],
        most: f64,
    ) -> Result<f64, PlanarRefused>;
    /// Whether the polyline `path` runs through the inside of one of `regions` (each its outer
    /// loop and then its holes, each loop a list of corners that closes back to its first), not
    /// only along their outline or through one of its corners: a piece of it lies in a region
    /// farther than `margin` from every loop, or it crosses a profile thinner than that from one
    /// side to the other.
    fn path_runs_inside(&self, path: &[[f64; 2]], regions: &[Vec<Vec<[f64; 2]>>], margin: f64) -> bool;
    /// The three points a sketch solver holds a circle by, in the orthonormal frame `x`, `y` about
    /// `c`, at `radius` and starting `from` radians.
    fn circle_points(&self, c: Vec3, x: Vec3, y: Vec3, radius: f64, from: f64) -> [Vec3; 3];
    /// The three points a sketch solver holds a 2D arc's circle by, through its sketch `plane`:
    /// its centre `c` and the arc's start `start`, in sketch coordinates.
    fn arc_circle_points(&self, c: [f64; 2], start: [f64; 2], plane: &Plane) -> [Vec3; 3];
    /// Whether two planes lie on the same support, whichever way each faces.
    fn same_plane(&self, a: &Plane, b: &Plane) -> bool;
    /// The normal of an orthonormal plane.
    fn plane_normal(&self, plane: &Plane) -> Vec3;
    /// Sketch point `point` in space, through its orthonormal plane.
    fn plane_point(&self, plane: &Plane, point: Vec2) -> Vec3;
}
