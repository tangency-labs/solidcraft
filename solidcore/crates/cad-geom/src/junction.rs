//! Where two bends of a sheet's split edge meet, laid out flat: the line their zones end on, how
//! far flanges and material reach along it, and the strip that tries a cut with no width.

use crate::profile::Loop2Geom as _;
use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::vec_geom::{EPS, Vec2Geom as _};

/// A point a signed distance along a unit direction from an origin.
#[must_use]
pub fn point_along(origin: Vec2, axis: Vec2, distance: f64) -> Vec2 {
    origin + axis * distance
}

/// The endpoints of a junction slit, extended inboard by `depth`.
#[must_use]
pub fn junction_slit(origin: Vec2, axis: Vec2, reach: f64, depth: f64) -> [Vec2; 2] {
    [
        point_along(origin, axis, -depth),
        point_along(origin, axis, reach),
    ]
}

/// The unit direction of a junction line, from `near` (on a bend's tangent line, beside the
/// panel the bends stand on) toward `far` (beside the flange). `None` where the two coincide.
#[must_use]
pub fn junction_axis(near: Vec2, far: Vec2) -> Option<Vec2> {
    (far - near).normalized()
}

/// How far along `axis` a flange reaches on the line through `corner` that runs square to `dir`:
/// the farthest of those points of `outline` on that line, each moved by `place` first. `None`
/// where no point lies on the line.
#[must_use]
pub fn flange_reach(
    outline: impl IntoIterator<Item = Vec2>,
    corner: Vec2,
    dir: Vec2,
    place: impl Fn(Vec2) -> Vec2,
    axis: Vec2,
) -> Option<f64> {
    outline
        .into_iter()
        .filter(|v| (*v - corner).dot(dir).abs() <= EPS)
        .map(|v| place(v).dot(axis))
        .reduce(f64::max)
}

/// The junction line along the unit `axis`, from the two bends' near points `near` and how far
/// their flanges reach along it (`far`, from [`flange_reach`]): the point of the line on the
/// deeper of the two tangent lines, and how far out from it the nearer far edge lies.
#[must_use]
pub fn junction_line(near: [Vec2; 2], far: [f64; 2], axis: Vec2) -> (Vec2, f64) {
    let [near_x, near_y] = near;
    let (start, end) = (near_x.dot(axis).min(near_y.dot(axis)), far[0].min(far[1]));
    let along = near_x.dot(axis);
    (near_x + axis * (start - along), end - start)
}

/// How far the `outline` runs behind `origin`, against the unit `axis`: the most negative
/// distance of its points along the axis, with its sign turned. `outline` is not empty.
#[must_use]
pub fn room_behind(outline: &[Vec2], origin: Vec2, axis: Vec2) -> f64 {
    -outline
        .iter()
        .map(|q| (*q - origin).dot(axis))
        .fold(f64::MAX, f64::min)
}

/// The corners of the strip `width` wide about the segment from `a` to `b`, reaching `width`
/// past `b`. `None` where the two ends coincide.
#[must_use]
pub fn slit_strip(a: Vec2, b: Vec2, width: f64) -> Option<[Vec2; 4]> {
    let unit = (b - a).normalized()?;
    let side = unit.perp() * (width / 2.0);
    let tip = b + unit * width;
    Some([a + side, tip + side, tip - side, a - side])
}

/// The notch of a junction relief, in the flat: `width` across the junction line, centred on it,
/// from `depth` before its origin (the deeper bend line) out to the nearer far edge. An obround
/// closes its inner end in a half round of half the width.
pub fn notch(
    origin: Vec2,
    axis: Vec2,
    reach: f64,
    width: f64,
    depth: f64,
    obround: bool,
) -> Region2 {
    let m = Vec2::new(-axis.y, axis.x);
    let p = |across: f64, along: f64| origin + m * across + axis * along;
    let (u, v0, v1) = (width / 2.0, -depth, reach);
    let outer = if obround {
        // The sides and the outer end, closed on the inner end by a half round about its middle.
        let mid = v0 + u;
        Loop2 {
            segs: vec![
                Seg2::Line {
                    a: p(-u, v1),
                    b: p(u, v1),
                },
                Seg2::Line {
                    a: p(u, v1),
                    b: p(u, mid),
                },
                Seg2::Arc {
                    center: p(0.0, mid),
                    radius: u,
                    start: m.angle(),
                    sweep: std::f64::consts::PI,
                },
                Seg2::Line {
                    a: p(-u, mid),
                    b: p(-u, v1),
                },
            ],
        }
    } else {
        Loop2::polygon(&[p(-u, v0), p(u, v0), p(u, v1), p(-u, v1)])
    };
    Region2 {
        outer: outer.ccw(),
        holes: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_junction_line_starts_at_the_deeper_tangent_line_and_ends_at_the_nearer_far_edge() {
        let axis = junction_axis(Vec2::new(0.0, 1.0), Vec2::new(0.0, 4.0)).unwrap();
        assert_eq!(axis, Vec2::new(0.0, 1.0));
        assert_eq!(junction_axis(Vec2::ZERO, Vec2::ZERO), None);
        let near = [Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)];
        let (origin, reach) = junction_line(near, [10.0, 6.0], axis);
        assert_eq!((origin, reach), (Vec2::new(0.0, -1.0), 7.0));
    }

    #[test]
    fn a_flange_reaches_as_far_as_its_corners_on_the_line() {
        let outline = [
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 5.0),
            Vec2::new(3.0, 9.0),
        ];
        let (x, y) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        let shift = |v: Vec2| v + Vec2::new(0.0, 1.0);
        let corner = Vec2::new(2.0, 0.0);
        assert_eq!(flange_reach(outline, corner, x, shift, y), Some(6.0));
        assert_eq!(flange_reach(outline, Vec2::ZERO, x, shift, y), None);
    }

    #[test]
    fn the_room_behind_an_origin_is_its_deepest_point() {
        let outline = [Vec2::new(0.0, -4.0), Vec2::new(1.0, 2.0)];
        let axis = Vec2::new(0.0, 1.0);
        assert_eq!(room_behind(&outline, Vec2::new(0.0, -1.0), axis), 3.0);
    }

    #[test]
    fn a_slit_strip_runs_a_width_past_its_far_end() {
        let corners = slit_strip(Vec2::ZERO, Vec2::new(2.0, 0.0), 0.5).unwrap();
        assert_eq!(
            corners,
            [
                Vec2::new(0.0, 0.25),
                Vec2::new(2.5, 0.25),
                Vec2::new(2.5, -0.25),
                Vec2::new(0.0, -0.25),
            ]
        );
        assert_eq!(slit_strip(Vec2::ZERO, Vec2::ZERO, 0.5), None);
    }

    #[test]
    fn junction_slit_extends_in_both_directions() {
        // Along +Y from (2, 3), depth 2 ends at y=1 and reach 4 ends at y=7.
        assert_eq!(
            junction_slit(Vec2::new(2.0, 3.0), Vec2::new(0.0, 1.0), 4.0, 2.0),
            [Vec2::new(2.0, 1.0), Vec2::new(2.0, 7.0)]
        );
    }
}
