//! The plane geometry behind seeding a line symmetry: where a line's ends go so its support
//! lies on a mirror image or a bisector. The engine command applies these to a sketch and
//! lets the solver verify every constraint.

use solidcore_record::Vec2;
use solidcraft_geom::prelude::*;

/// Where the mirrored line of a perpendicular symmetry must lie.
#[derive(Clone, Copy, Debug)]
pub struct MirrorTarget {
    /// A point the mirrored support passes through.
    pub anchor: Vec2,
    /// The unit direction of the mirrored support.
    pub direction: Vec2,
    /// How far the line `b` (`b0`..`b1`) reaches along `direction`.
    pub projection: f64,
}

/// Mirror line `a` (`a0`..`a1`) about the axis through `o` and `e`; `b0`..`b1` is the line that will
/// take the mirror's place. `None` when the axis or the mirrored line has no direction.
pub fn mirror_target(a0: Vec2, a1: Vec2, o: Vec2, e: Vec2, b0: Vec2, b1: Vec2) -> Option<MirrorTarget> {
    let axis = (e - o).normalized()?;
    let reflect = |v: Vec2| axis * (2.0 * v.dot(axis)) - v;
    let direction = reflect(a1 - a0).normalized()?;
    let projection = direction.dot(b1 - b0).abs();
    Some(MirrorTarget { anchor: o + reflect(a0 - o), direction, projection })
}

/// The supports a symmetry axis can take so lines `a` (`a0`..`a1`) and `b` (`b0`..`b1`) mirror each
/// other: an anchor point and up to two directions. `mid` is the axis midpoint, used to place the anchor on a
/// parallel midline. `None` when `a` or `b` has no direction.
pub fn axis_supports(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2, mid: Vec2) -> Option<(Vec2, [Option<Vec2>; 2])> {
    let u = (a1 - a0).normalized()?;
    let v = (b1 - b0).normalized()?;
    let cross = u.cross(v);
    Some(if cross.abs() <= solidcraft_geom::EPS {
        // Parallel supports have a parallel midline. Coincident supports also admit a
        // perpendicular axis through any point, so use the projection of the axis midpoint.
        let anchor = (a0 + b0) * 0.5;
        let perpendicular = (u.cross(b0 - a0).abs() <= solidcraft_geom::EPS).then_some(u.perp());
        (anchor + u * (mid - anchor).dot(u), [Some(u), perpendicular])
    } else {
        let intersection = a0 + u * ((b0 - a0).cross(v) / cross);
        (intersection, [(u + v).normalized(), (u - v).normalized()])
    })
}

/// How far a seeded line (ends `p`, `q`) sits from the line it replaces (ends `l0`, `l1`).
pub fn seed_distance(p: Vec2, q: Vec2, l0: Vec2, l1: Vec2) -> f64 {
    p.dist(l0).hypot(q.dist(l1))
}

/// New positions for the ends of a line (`p0`..`p1`) put on the support through `anchor` along
/// `direction`, keeping its size when both ends can move. `None` when neither end can move.
pub fn line_on_support(p0: Vec2, p1: Vec2, movable: (bool, bool), anchor: Vec2, direction: Vec2) -> Option<(Option<Vec2>, Option<Vec2>)> {
    let delta = p1 - p0;
    let step = direction * delta.len().copysign(delta.dot(direction));
    let project = |point: Vec2| anchor + direction * (point - anchor).dot(direction);
    match movable {
        (true, true) => {
            let mid = project((p0 + p1) * 0.5);
            Some((Some(mid - step * 0.5), Some(mid + step * 0.5)))
        }
        (true, false) => Some((Some(project(p1) - step), None)),
        (false, true) => Some((None, Some(project(p0) + step))),
        (false, false) => None,
    }
}
