//! Lining a picture up with a line in space: how the line runs in the picture ([`seen_line`]), the
//! roll that lays it level or upright ([`rolled_to`]), the sight square to an upright line
//! ([`square_sight`]), and how deep a point lies along the line of sight ([`depth_of`]), which is
//! what a lens focuses by.

use cad_values::Vec3;

use crate::det;
use crate::vec_geom::Vec3Geom;

/// A line seen along itself to within this (the sine of the angle between the two) is a point in
/// the picture.
pub const ALONG_SIGHT: f64 = 1e-5;

/// A picture's axes in space, unit vectors at right angles: its right, its up, and from the
/// picture towards the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureAxes {
    /// To the picture's right.
    pub right: Vec3,
    /// To the picture's top.
    pub up: Vec3,
    /// From the picture towards the eye.
    pub back: Vec3,
}

/// Which way a reference is to run in the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Across {
    /// Level, from side to side.
    Horizontal,
    /// Upright, from bottom to top.
    Up,
}

/// A point as the lens sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depth {
    /// From the eye along the line of sight: the focus distance that makes the point sharp.
    /// Negative behind the eye.
    pub axial: f64,
    /// Off the line of sight, at right angles to it.
    pub lateral: f64,
    /// From the eye to the point in a straight line.
    pub slant: f64,
}

/// The way the line through `point` along `direction` runs in the picture at `point`: a unit
/// vector, right and up. With an eye (perspective) a line that runs off in depth leans towards
/// where it vanishes; without one (orthographic) every parallel line looks the same. `None` when
/// the line is seen as a point, or the numbers give no direction.
#[must_use]
pub fn seen_line(
    axes: &PictureAxes,
    eye: Option<Vec3>,
    point: Vec3,
    direction: Vec3,
) -> Option<[f64; 2]> {
    let direction = direction.normalized()?;
    let (x, y) = (direction.dot(axes.right), direction.dot(axes.up));
    let (x, y) = match eye {
        None => (x, y),
        Some(eye) => {
            // The picture of a point is its offset from the eye over its depth: this is that
            // quotient's rate along the line, without the squared depth it is divided by.
            let sight = (point - eye).normalized()?;
            let depth = -sight.dot(axes.back);
            let along = -direction.dot(axes.back);
            (
                x * depth - sight.dot(axes.right) * along,
                y * depth - sight.dot(axes.up) * along,
            )
        }
    };
    let length = det::hypot(x, y);
    (length.is_finite() && length > ALONG_SIGHT).then(|| [x / length, y / length])
}

/// `axes` turned about the line of sight so that a line seen along `seen` ([`seen_line`]) runs
/// `across` the picture, by the smaller of the two turns that do it. `flip` takes the other one,
/// half a turn on.
#[must_use]
pub fn rolled_to(axes: &PictureAxes, seen: [f64; 2], across: Across, flip: bool) -> PictureAxes {
    let [x, y] = seen;
    // The turn's cosine and sine, for the line's end that the smaller turn brings there.
    let (cos, sin) = match across {
        Across::Horizontal if x < 0.0 => (-x, y),
        Across::Horizontal => (x, -y),
        Across::Up if y < 0.0 => (-y, -x),
        Across::Up => (y, x),
    };
    let (cos, sin) = if flip { (-cos, -sin) } else { (cos, sin) };
    PictureAxes {
        right: axes.right * cos - axes.up * sin,
        up: axes.right * sin + axes.up * cos,
        back: axes.back,
    }
}

/// `axes` tipped until the line of sight is square to `upright`, with the picture's up along it, so
/// that every line along `upright` stays upright and parallel in the picture. The heading about
/// `upright` stays, and so does the end of it that is up, unless `flip` asks for the other. `None`
/// when the sight runs along `upright`, which leaves no heading.
#[must_use]
pub fn square_sight(axes: &PictureAxes, upright: Vec3, flip: bool) -> Option<PictureAxes> {
    let upright = upright.normalized()?;
    let lean = axes.back.dot(upright);
    let level = axes.back - upright * lean;
    let back = (level.len() > ALONG_SIGHT).then(|| level.normalized())??;
    // Seen from above or below, the end that leads away from the viewer is at the top.
    let keeps = upright.dot(axes.up) >= 0.0;
    let up = if keeps == flip { -upright } else { upright };
    Some(PictureAxes {
        right: up.cross(back),
        up,
        back,
    })
}

/// How `point` lies from `eye` with the line of sight along `-back` (a unit vector).
#[must_use]
pub fn depth_of(eye: Vec3, back: Vec3, point: Vec3) -> Depth {
    let offset = point - eye;
    let axial = -offset.dot(back);
    Depth {
        axial,
        lateral: (offset + back * axial).len(),
        slant: offset.len(),
    }
}

/// The two ends of a line through `point` along `direction` (a unit vector) that reaches a quarter
/// of the picture's height to either side of it when it is seen from the side; `half_height` is
/// half that height at the point's depth.
#[must_use]
pub fn line_through(point: Vec3, direction: Vec3, half_height: f64) -> [Vec3; 2] {
    let reach = direction * (half_height * 0.5);
    [point - reach, point + reach]
}

/// The eye and the back vector (one `distance` long) of rays made from the picture's half axes,
/// with the picture moved by `shift` (right and up, in the plane at `distance`): a point of the
/// picture at `offset` from its middle has the ray `offset - back * distance` in perspective, and
/// starts at `eye + offset` without one (orthographic).
#[must_use]
pub fn shifted_rays(
    axes: &PictureAxes,
    eye: Vec3,
    shift: [f64; 2],
    distance: f64,
    perspective: bool,
) -> (Vec3, Vec3) {
    let [x, y] = shift;
    let moved = axes.right * x + axes.up * y;
    if perspective {
        (eye, axes.back + moved / distance)
    } else {
        (eye - moved, axes.back)
    }
}

/// A depth this close to the focus plane is on it, as a share of the depths compared: their
/// rounding, and nothing a part is made to.
const ON_PLANE: f64 = 1e-12;

/// Where the plane square to the line of sight at depth `axial` cuts the box from `min` to `max`:
/// its corners in order round the cut, none when the plane passes the box.
#[must_use]
pub fn focus_outline(axes: &PictureAxes, eye: Vec3, axial: f64, min: Vec3, max: Vec3) -> Vec<Vec3> {
    let corner = |x: bool, y: bool, z: bool| {
        Vec3::new(
            if x { max.x } else { min.x },
            if y { max.y } else { min.y },
            if z { max.z } else { min.z },
        )
    };
    let size = [eye, min, max].map(Vec3Geom::len).into_iter().sum::<f64>() + axial.abs();
    if !size.is_finite() {
        return Vec::new();
    }
    let off = |p: Vec3| {
        let off = depth_of(eye, axes.back, p).axial - axial;
        if off.abs() <= size * ON_PLANE {
            0.0
        } else {
            off
        }
    };
    let mut cut: Vec<Vec3> = Vec::new();
    let mut add = |p: Vec3| {
        if !cut.contains(&p) {
            cut.push(p);
        }
    };
    let mut edge = |a: Vec3, b: Vec3| {
        let (da, db) = (off(a), off(b));
        if !(da.is_finite() && db.is_finite()) {
            return;
        }
        // An end on the plane is a corner of the cut, which its other edges give as well.
        if da == 0.0 {
            add(a);
        }
        if db == 0.0 {
            add(b);
        }
        if da * db < 0.0 {
            add(a.lerp(b, da / (da - db)));
        }
    };
    for (i, j) in [(false, false), (false, true), (true, false), (true, true)] {
        edge(corner(false, i, j), corner(true, i, j));
        edge(corner(i, false, j), corner(i, true, j));
        edge(corner(i, j, false), corner(i, j, true));
    }
    if cut.len() < 3 {
        return Vec::new();
    }
    let middle = Vec3::from(crate::vector::mean_point(cut.iter().map(|p| (*p).into())));
    let turn = |p: &Vec3| {
        let from = *p - middle;
        det::atan2(from.dot(axes.up), from.dot(axes.right))
    };
    cut.sort_by(|a, b| turn(a).total_cmp(&turn(b)));
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture looking along `-back`, its right level.
    fn axes(back: Vec3) -> PictureAxes {
        let back = back.normalized().unwrap();
        let right = Vec3::Z.cross(back).normalized().unwrap();
        PictureAxes {
            right,
            up: back.cross(right),
            back,
        }
    }

    /// Where `p` is in the picture of a lens at `eye`, right and up, for a unit focal length.
    fn picture(axes: &PictureAxes, eye: Vec3, p: Vec3) -> [f64; 2] {
        let offset = p - eye;
        let depth = -offset.dot(axes.back);
        [offset.dot(axes.right) / depth, offset.dot(axes.up) / depth]
    }

    #[test]
    fn a_line_runs_in_the_picture_as_its_two_ends_say() {
        let eye = Vec3::new(140.0, -210.0, 95.0);
        let axes = axes(eye);
        let (a, b) = (Vec3::new(-40.0, -24.0, 0.0), Vec3::new(40.0, -24.0, 9.0));
        let (pa, pb) = (picture(&axes, eye, a), picture(&axes, eye, b));
        let length = det::hypot(pb[0] - pa[0], pb[1] - pa[1]);
        for at in [a, b, a.lerp(b, 0.3)] {
            let [x, y] = seen_line(&axes, Some(eye), at, b - a).unwrap();
            assert!((x - (pb[0] - pa[0]) / length).abs() < 1e-12, "{x}");
            assert!((y - (pb[1] - pa[1]) / length).abs() < 1e-12, "{y}");
        }
        // Without an eye the line's depth doesn't count.
        let [x, y] = seen_line(&axes, None, a, b - a).unwrap();
        let flat = [(b - a).dot(axes.right), (b - a).dot(axes.up)];
        assert!((x * flat[1] - y * flat[0]).abs() < 1e-9 && x * flat[0] > 0.0);
    }

    #[test]
    fn a_line_seen_as_a_point_gives_no_direction() {
        let eye = Vec3::new(0.0, -120.0, 0.0);
        let axes = axes(eye);
        let p = Vec3::new(50.0, 0.0, 0.0);
        assert_eq!(seen_line(&axes, Some(eye), p, p - eye), None);
        // Along the line of sight, but off it: it runs towards the middle of the picture.
        let [x, y] = seen_line(&axes, Some(eye), p, Vec3::Y).unwrap();
        assert!((x + 1.0).abs() < 1e-12 && y.abs() < 1e-12);
        assert_eq!(seen_line(&axes, None, p, Vec3::Y), None);
        for bad in [
            Vec3::ZERO,
            Vec3::new(f64::NAN, 0.0, 1.0),
            Vec3::new(f64::INFINITY, 0.0, 0.0),
        ] {
            assert_eq!(seen_line(&axes, Some(eye), p, bad), None);
            assert_eq!(seen_line(&axes, None, p, bad), None);
        }
        assert_eq!(seen_line(&axes, Some(eye), eye, Vec3::X), None);
    }

    #[test]
    fn a_roll_lays_the_line_level_or_upright_by_the_smaller_turn() {
        let eye = Vec3::new(140.0, -210.0, 95.0);
        let axes = axes(eye);
        let (a, b) = (Vec3::new(-40.0, -24.0, 0.0), Vec3::new(40.0, -24.0, 9.0));
        let seen = seen_line(&axes, Some(eye), a, b - a).unwrap();
        for (across, same) in [(Across::Horizontal, 1), (Across::Up, 0)] {
            let level = rolled_to(&axes, seen, across, false);
            let (pa, pb) = (picture(&level, eye, a), picture(&level, eye, b));
            assert!(
                (pa[same] - pb[same]).abs() < 1e-12,
                "{across:?}: {pa:?} {pb:?}"
            );
            // A line has two ends, so at most a quarter turn is needed.
            assert!(level.up.dot(axes.up) >= 0.0, "{across:?}");
            assert!((level.up.cross(level.back) - level.right).len() < 1e-12);
            let over = rolled_to(&axes, seen, across, true);
            assert!((over.up + level.up).len() < 1e-12 && (over.right + level.right).len() < 1e-12);
            // Asked again, nothing turns.
            let again = seen_line(&level, Some(eye), a, b - a).unwrap();
            assert!((rolled_to(&level, again, across, false).up - level.up).len() < 1e-12);
        }
    }

    #[test]
    fn a_sight_square_to_the_uprights_keeps_them_parallel() {
        let axes = axes(Vec3::new(140.0, -210.0, 95.0));
        for (upright, flip) in [(Vec3::Z, false), (-Vec3::Z, false), (Vec3::Z, true)] {
            let square = square_sight(&axes, upright, flip).unwrap();
            assert!(square.back.dot(Vec3::Z).abs() < 1e-14);
            assert!((square.up - if flip { -Vec3::Z } else { Vec3::Z }).len() < 1e-14);
            // The heading about the upright is the one there was.
            assert!(square.back.cross(Vec3::new(140.0, -210.0, 0.0)).len() < 1e-10);
            assert!((square.up.cross(square.back) - square.right).len() < 1e-14);
            let eye = square.back * 400.0;
            for (x, y) in [(-40.0, -24.0), (40.0, -24.0), (40.0, 24.0)] {
                let (low, high) = (Vec3::new(x, y, 0.0), Vec3::new(x, y, 30.0));
                let (low, high) = (picture(&square, eye, low), picture(&square, eye, high));
                assert!((low[0] - high[0]).abs() < 1e-14, "{low:?} {high:?}");
            }
        }
        assert_eq!(square_sight(&axes, axes.back, false), None);
        assert_eq!(square_sight(&axes, Vec3::ZERO, false), None);
        assert_eq!(
            square_sight(&axes, Vec3::new(f64::NAN, 0.0, 0.0), false),
            None
        );
    }

    #[test]
    fn focus_goes_by_the_depth_along_the_sight_not_the_slant() {
        let axes = axes(Vec3::new(3.0, -4.0, 2.0));
        let eye = Vec3::new(1000.0, 250.0, -70.0);
        let on_axis = eye - axes.back * 120.0;
        for (p, lateral, slant) in [
            (on_axis, 0.0, 120.0),
            (on_axis + axes.right * 50.0, 50.0, 130.0),
        ] {
            let depth = depth_of(eye, axes.back, p);
            assert!((depth.axial - 120.0).abs() < 1e-9, "{depth:?}");
            assert!((depth.lateral - lateral).abs() < 1e-9, "{depth:?}");
            assert!((depth.slant - slant).abs() < 1e-9, "{depth:?}");
        }
        assert!(depth_of(eye, axes.back, eye + axes.back).axial < 0.0);
    }

    #[test]
    fn a_reference_is_drawn_to_a_quarter_of_the_picture_either_way() {
        let (p, along) = (Vec3::new(3.0, -4.0, 2.0), Vec3::new(0.6, 0.0, 0.8));
        let [from, to] = line_through(p, along, 50.0);
        assert!((from - (p - along * 25.0)).len() < 1e-12);
        assert!((to - (p + along * 25.0)).len() < 1e-12);
    }

    #[test]
    fn shifted_rays_show_the_target_where_the_picture_was_moved() {
        let axes = axes(Vec3::new(3.0, -4.0, 2.0));
        let (target, distance, shift) = (Vec3::new(10.0, 20.0, 30.0), 200.0, [12.0, -7.0]);
        let eye = target + axes.back * distance;
        // The picture's point that shows the target lies `shift` from its middle.
        let offset = axes.right * shift[0] + axes.up * shift[1];
        let (from, back) = shifted_rays(&axes, eye, shift, distance, true);
        assert_eq!(from, eye);
        assert!((from + offset - back * distance - target).len() < 1e-9);
        let (from, back) = shifted_rays(&axes, eye, shift, distance, false);
        assert_eq!(back, axes.back);
        assert!((from + offset - back * distance - target).len() < 1e-9);
    }

    #[test]
    fn the_focus_plane_cuts_the_box_in_an_ordered_outline() {
        let (min, max) = (Vec3::new(-40.0, -24.0, 0.0), Vec3::new(40.0, 24.0, 30.0));
        let square = axes(-Vec3::Y);
        let eye = Vec3::new(0.0, -144.0, 15.0);
        let front = focus_outline(&square, eye, 150.0, min, max);
        assert_eq!(front.len(), 4);
        assert!(front.iter().all(|p| (p.y - 6.0).abs() < 1e-12));
        // On the near face, on the far one and just past either.
        for (depth, y, corners) in [
            (120.0, -24.0, 4),
            (168.0, 24.0, 4),
            (119.9, 0.0, 0),
            (168.1, 0.0, 0),
        ] {
            let cut = focus_outline(&square, eye, depth, min, max);
            assert_eq!(cut.len(), corners, "{depth}: {cut:?}");
            assert!(cut.iter().all(|p| p.y == y), "{depth}: {cut:?}");
            for p in &cut {
                assert_eq!(cut.iter().filter(|q| *q == p).count(), 1, "{cut:?}");
            }
        }
        // The same where the depths are rounded.
        let (min, max) = (Vec3::new(-0.7, 0.2, 0.1), Vec3::new(0.3, 0.7, 1.3));
        for (depth, y) in [(0.1 + 0.2, 0.2), (0.1 + 0.7, 0.7)] {
            for depth in [depth, depth - 2e-16, depth + 2e-16] {
                let cut = focus_outline(&square, Vec3::new(0.0, -0.1, 0.4), depth, min, max);
                assert_eq!(cut.len(), 4, "{depth}: {cut:?}");
                assert!(cut.iter().all(|p| p.y == y), "{depth}: {cut:?}");
            }
        }
        // Cut off a corner, and through the middle of a box seen over its corner.
        let corner = axes(Vec3::new(1.0, -1.0, 1.0));
        let far = corner.back * 500.0;
        assert_eq!(
            focus_outline(
                &corner,
                far,
                500.0 - 50.0,
                Vec3::ZERO,
                Vec3::new(40.0, -40.0, 40.0)
            )
            .len(),
            3
        );
        let six = focus_outline(
            &corner,
            far,
            500.0,
            Vec3::new(-20.0, -20.0, -20.0),
            Vec3::new(20.0, 20.0, 20.0),
        );
        assert_eq!(six.len(), 6);
        // Each side of the outline has the rest of it on one side: the corners are in order.
        let flat: Vec<[f64; 2]> = six
            .iter()
            .map(|p| [p.dot(corner.right), p.dot(corner.up)])
            .collect();
        for i in 0..6 {
            let (a, b, c) = (flat[i], flat[(i + 1) % 6], flat[(i + 2) % 6]);
            assert!((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 1.0);
        }
        for miss in [10.0, 1e9, -5.0, f64::NAN, f64::INFINITY] {
            assert!(
                focus_outline(&square, eye, miss, min, max).is_empty(),
                "{miss}"
            );
        }
    }
}
