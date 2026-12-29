//! Where the handles of a blend's sizes stand: on the line of a chain of edges its radius varies
//! along ([`BlendLine`]), in the section across an edge where a chamfer's angle turns
//! ([`angle_frame`]), and how far one radius of several may slide between its neighbours
//! ([`slide_range`]). Points are [`Vec3`]; on screen they are `[x, y]` in points.

use cad_values::Vec3;

use crate::chain::chain;
use crate::det::DetMath;
use crate::polyline::{polyline_point_at, total_length};
use crate::vec_geom::Vec3Geom;

/// The edges a varying radius runs along, joined end to end from the end it starts at.
#[derive(Clone, Debug, PartialEq)]
pub struct BlendLine {
    /// Each edge's points the way the line runs, with its index in the call's list and the share
    /// of the line's length where it begins and ends.
    pieces: Vec<(usize, Vec<Vec3>, [f64; 2])>,
}

impl BlendLine {
    /// The line through `edges`, each its points, that meet end to end within `reach`: it starts
    /// at the end nearest `start`. `None` where they make no one open path, or one has no length.
    #[must_use]
    pub fn new(edges: &[&[Vec3]], start: Vec3, reach: f64) -> Option<BlendLine> {
        let mut ends = Vec::with_capacity(edges.len());
        let mut lengths = Vec::with_capacity(edges.len());
        for edge in edges {
            ends.push([(*edge.first()?).into(), (*edge.last()?).into()]);
            lengths.push(total_length(edge)?);
        }
        let path = chain(&ends, &lengths, reach)?;
        let [from, to] = path.ends.map(Vec3::from);
        if edges.len() > 1 && from.dist(to) <= reach {
            return None;
        }
        let turned = start.dist(to) < start.dist(from);
        let mut order = path.order;
        if turned {
            order.reverse();
        }
        let mut walked = 0.0;
        let mut pieces = Vec::with_capacity(order.len());
        for (i, back) in order {
            let mut line = edges.get(i)?.to_vec();
            if back != turned {
                line.reverse();
            }
            let begins = walked / path.length;
            walked += lengths.get(i)?;
            pieces.push((i, line, [begins, walked / path.length]));
        }
        Some(BlendLine { pieces })
    }

    /// The point `t` of the way along the line by length (0 its start, 1 its end) and the index of
    /// the edge it lies on.
    #[must_use]
    pub fn at(&self, t: f64) -> Option<(usize, Vec3)> {
        if !t.is_finite() {
            return None;
        }
        let t = t.clamp(0.0, 1.0);
        let on = self.pieces.iter().find(|(_, _, [_, ends])| t <= *ends);
        let (i, line, [begins, ends]) = on.or_else(|| self.pieces.last())?;
        let share = if ends > begins {
            (t - begins) / (ends - begins)
        } else {
            0.0
        };
        Some((*i, polyline_point_at(line, share)?))
    }
}

/// The section across an edge a chamfer's angle is measured in ([`angle_frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleFrame {
    /// Where the chamfer meets the first face: the point the angle turns about.
    pub centre: Vec3,
    /// Along the first face back to the edge: the angle's zero.
    pub zero: Vec3,
    /// Square to `zero`, towards the second face.
    pub side: Vec3,
    /// The direction the angle turns about, from `zero` to `side`.
    pub axis: Vec3,
    /// The angle at which the chamfer runs along the second face and no longer meets it (radians).
    pub limit: f64,
}

impl AngleFrame {
    /// The point `radius` from the frame's centre at `angle` (radians).
    #[must_use]
    pub fn point(&self, radius: f64, angle: f64) -> Vec3 {
        self.centre + (self.zero * angle.det_cos() + self.side * angle.det_sin()) * radius
    }
}

/// The frame a chamfer's angle turns in at `edge`, `distance` along the first face from it: `first`
/// and `second` lead from the edge into the two faces, square to it. `None` where the faces lie in
/// one plane or an input is not finite.
#[must_use]
pub fn angle_frame(edge: Vec3, first: Vec3, second: Vec3, distance: f64) -> Option<AngleFrame> {
    let (first, second) = (first.normalized()?, second.normalized()?);
    if !edge.is_finite() || !distance.is_finite() {
        return None;
    }
    let across = second - first * second.dot(first);
    if across.len() < 1e-6 {
        return None;
    }
    let side = across.normalized()?;
    let zero = -first;
    Some(AngleFrame {
        centre: edge + first * distance,
        zero,
        side,
        axis: zero.cross(side),
        limit: second.dot(side).det_atan2(second.dot(zero)),
    })
}

/// The directions into an edge's two faces, first the one of the face that faces up most: `sides`
/// are the faces' outward normals, each with its direction. An edge whose faces face up alike (a
/// vertical one) takes them by a slight lean along Y, then X, so that they always have an order.
#[must_use]
pub fn up_first([(n1, t1), (n2, t2)]: [(Vec3, Vec3); 2]) -> (Vec3, Vec3) {
    let up = Vec3::new(1e-6, 1e-3, 1.0);
    if n2.dot(up) > n1.dot(up) {
        (t2, t1)
    } else {
        (t1, t2)
    }
}

/// The unit direction halfway between `first` and `second` (unit directions from an edge into its
/// two faces): the way the centre of a round between them goes as it grows. `None` where they are
/// opposite, or not finite.
#[must_use]
pub fn halfway(first: Vec3, second: Vec3) -> Option<Vec3> {
    let sum = first + second;
    if sum.len() < 1e-9 {
        return None;
    }
    sum.normalized().filter(|d| d.is_finite())
}

/// The unit direction from `from` to `to`; `None` where they are one point.
#[must_use]
pub fn towards(from: Vec3, to: Vec3) -> Option<Vec3> {
    (to - from).normalized().filter(|d| d.is_finite())
}

/// Whether the screen point `p` is `least` or more from each of `others`.
#[must_use]
pub fn stands_apart(p: [f32; 2], others: &[[f32; 2]], least: f32) -> bool {
    others.iter().all(|o| {
        let (dx, dy) = (p[0] - o[0], p[1] - o[1]);
        dx * dx + dy * dy >= least * least
    })
}

/// The screen point `by` behind the tail of an arrow from `tail` to `head`; below it where the
/// arrow is seen along itself, under 8 points long.
#[must_use]
pub fn behind([x, y]: [f32; 2], head: [f32; 2], by: f32) -> [f32; 2] {
    let (dx, dy) = (x - head[0], y - head[1]);
    let length = (dx * dx + dy * dy).sqrt();
    if length < 8.0 {
        return [x, y + by];
    }
    [x + dx / length * by, y + dy / length * by]
}

/// How far place `k` of `places` (shares of a line, 0 to 1) may slide: `gap` short of the next
/// place on each side and of the line's ends, so the places keep their order. `None` where `k` is
/// no place, or its neighbours leave it no room.
#[must_use]
pub fn slide_range(places: &[f64], k: usize, gap: f64) -> Option<(f64, f64)> {
    let at = *places.get(k)?;
    let (mut least, mut most) = (0.0, 1.0);
    for (i, place) in places.iter().enumerate() {
        // Of two at one place the earlier one stays before the other.
        if i == k || !place.is_finite() {
            continue;
        }
        if *place < at || (*place == at && i < k) {
            least = f64::max(least, *place);
        } else {
            most = f64::min(most, *place);
        }
    }
    let (least, most) = (least + gap, most - gap);
    (least <= most).then_some((least, most))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn a_line_of_one_edge_starts_at_the_end_nearest_its_start() {
        let edge = [v(0.0, 0.0, 0.0), v(40.0, 0.0, 0.0)];
        let line = BlendLine::new(&[&edge], v(0.0, 0.0, 0.0), 1e-6).unwrap();
        assert_eq!(line.at(0.25), Some((0, v(10.0, 0.0, 0.0))));
        let back = BlendLine::new(&[&edge], v(39.0, 0.0, 0.0), 1e-6).unwrap();
        assert_eq!(back.at(0.25), Some((0, v(30.0, 0.0, 0.0))));
        assert_eq!(back.at(f64::NAN), None);
    }

    /// Three edges of 10, 20 and 10 mm in a row, given out of order and one of them backwards: a
    /// share of the line is a share of the 40 mm, on the edge that holds it.
    #[test]
    fn a_line_of_a_chain_measures_along_all_its_edges() {
        let middle = [v(10.0, 0.0, 0.0), v(30.0, 0.0, 0.0)];
        let last = [v(40.0, 0.0, 0.0), v(30.0, 0.0, 0.0)];
        let first = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)];
        let edges: [&[Vec3]; 3] = [&middle, &last, &first];
        let line = BlendLine::new(&edges, v(0.0, 0.0, 0.0), 1e-6).unwrap();
        assert_eq!(line.at(0.0), Some((2, v(0.0, 0.0, 0.0))));
        assert_eq!(line.at(0.5), Some((0, v(20.0, 0.0, 0.0))));
        assert_eq!(line.at(0.875), Some((1, v(35.0, 0.0, 0.0))));
        let back = BlendLine::new(&edges, v(40.0, 0.0, 0.0), 1e-6).unwrap();
        assert_eq!(back.at(0.125), Some((1, v(35.0, 0.0, 0.0))));
        assert_eq!(back.at(1.0), Some((2, v(0.0, 0.0, 0.0))));
    }

    #[test]
    fn edges_that_make_no_open_path_have_no_line() {
        let a = [v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)];
        let apart = [v(11.0, 0.0, 0.0), v(20.0, 0.0, 0.0)];
        assert_eq!(BlendLine::new(&[&a, &apart], a[0], 1e-6), None);
        let over = [v(10.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(0.0, 0.0, 0.0)];
        assert_eq!(BlendLine::new(&[&a, &over], a[0], 1e-6), None, "closed");
        assert_eq!(BlendLine::new(&[], a[0], 1e-6), None);
        let point = [a[0], a[0]];
        assert_eq!(BlendLine::new(&[&point], a[0], 1e-6), None);
    }

    /// At a box's edge the faces are square: from the first face's point at 4 mm, 45° leads to the
    /// second face 4 mm down, and the chamfer meets that face at every angle short of 90°.
    #[test]
    fn a_chamfer_angle_turns_about_its_point_on_the_first_face() {
        let f = angle_frame(v(0.0, 0.0, 10.0), v(0.0, 2.0, 0.0), v(0.0, 0.0, -1.0), 4.0).unwrap();
        assert_eq!(f.centre, v(0.0, 4.0, 10.0));
        assert_eq!((f.zero, f.side), (v(0.0, -1.0, 0.0), v(0.0, 0.0, -1.0)));
        assert!((f.limit - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let down = f.point(32.0f64.sqrt(), std::f64::consts::FRAC_PI_4);
        assert!(down.dist(v(0.0, 0.0, 6.0)) < 1e-12, "{down:?}");
        assert!((f.zero.cross(f.side) - f.axis).len() < 1e-12);
        assert_eq!(
            angle_frame(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(-1.0, 0.0, 0.0), 1.0),
            None
        );
    }

    #[test]
    fn a_blend_grows_halfway_between_its_faces() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let (top, front) = (v(0.0, 1.0, 0.0), v(0.0, 0.0, -1.0));
        assert!(halfway(top, front).unwrap().dist(v(0.0, half, -half)) < 1e-12);
        assert_eq!(halfway(top, -top), None);
        assert_eq!(
            towards(v(1.0, 0.0, 0.0), v(4.0, 0.0, 0.0)),
            Some(v(1.0, 0.0, 0.0))
        );
        assert_eq!(towards(top, top), None);
        let (up, out) = (v(0.0, 0.0, 1.0), v(0.0, -1.0, 0.0));
        assert_eq!(up_first([(up, top), (out, front)]), (top, front));
        assert_eq!(up_first([(out, front), (up, top)]), (top, front));
    }

    #[test]
    fn screen_points_stand_apart_and_behind() {
        assert!(stands_apart([0.0, 0.0], &[[3.0, 4.0]], 5.0));
        assert!(!stands_apart([0.0, 0.0], &[[30.0, 0.0], [3.0, 4.0]], 5.1));
        assert_eq!(behind([10.0, 0.0], [30.0, 0.0], 16.0), [-6.0, 0.0]);
        assert_eq!(behind([10.0, 0.0], [11.0, 0.0], 16.0), [10.0, 16.0]);
    }

    #[test]
    fn a_place_slides_between_its_neighbours() {
        let places = [0.7, 0.2, 0.5];
        let range = |k| slide_range(&places, k, 0.01).unwrap();
        assert_eq!(range(0), (0.51, 0.99));
        assert_eq!(range(1), (0.01, 0.49));
        let (least, most) = range(2);
        assert!((least - 0.21).abs() < 1e-12 && (most - 0.69).abs() < 1e-12);
        assert_eq!(slide_range(&places, 3, 0.01), None);
        assert_eq!(slide_range(&[0.5, 0.5, 0.5], 1, 0.01), None);
    }
}
