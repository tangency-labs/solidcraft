//! Where a flat (a sketch's plane) is laid on a face: the numbers a wrap round a cylinder or a cone is
//! asked for with ([`FlatPlace`]; the kernel puts them on the surface), and how a place on the face
//! follows from what a design refers to: an edge that runs round the face or along it
//! ([`EdgeGives`]), and the flat's own position in space ([`FlatPose`]).
//!
//! Two of the choices have two answers that are equally right, and turn into each other as a model
//! moves: which sense of the axis is up ([`upward`]), and which of the flat's directions says what
//! side of the face it is on ([`SideBy::first`]). They are functions of their own for the caller
//! to make once and keep: worked out again, they would jump.

use crate::helix::RoundSurface;
use crate::vector::{add, cross, distance_along, dot, length, scaled, sub, unit};

/// A direction whose part along another is smaller than this has none: it is the rounding of a
/// turned one, not a lean.
const NO_LEAN: f64 = 1e-9;

/// How far (as a sine) an edge may turn away from the face's axis, or a cone's side, and still run
/// along it: more than the rounding of an imported part.
const ALONG: f64 = 1e-6;

/// A flat laid on a face, one of its points on a point of the face's surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatPlace {
    /// A point on the face, or near it: the flat's point lies on the surface's point nearest it.
    pub at: [f64; 3],
    /// A point of the face, and the face's outward direction there: the flat reads the right way
    /// round from that side.
    pub outward: ([f64; 3], [f64; 3]),
    /// The way up: at no angle the flat's y axis runs along the face, in the sense that agrees with
    /// this.
    pub up: [f64; 3],
    /// The flat's point that lies there.
    pub from: [f64; 2],
    /// The turn of the flat's x axis from the surface's parallel through the point, in radians,
    /// counter-clockwise as the flat is read.
    pub angle: f64,
    /// Whether the flat is turned over, to read right from the other side.
    pub flip: bool,
}

/// The sense of `axis` that is up: toward +Z where it has a part along Z, else toward +Y, else
/// toward +X.
#[must_use]
pub fn upward(axis: [f64; 3]) -> [f64; 3] {
    let lean = axis.into_iter().rev().find(|c| c.abs() > NO_LEAN);
    if lean.unwrap_or(1.0) > 0.0 {
        axis
    } else {
        scaled(axis, -1.0)
    }
}

/// The sense of `axis` that agrees with `up`; `None` where they are square to each other.
#[must_use]
pub fn along_up(axis: [f64; 3], up: [f64; 3]) -> Option<[f64; 3]> {
    let lean = dot(axis, up);
    (lean.abs() > NO_LEAN * length(up)).then(|| scaled(axis, lean.signum()))
}

/// Which of a flat's directions says what side of a round face it is laid on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideBy {
    /// The way it faces: it is laid where the face looks that way too.
    Front,
    /// Its x axis: it is laid where that runs to the right as the face is read.
    Right,
}

impl SideBy {
    /// The one that is clearer for a flat of this normal: the way it faces, unless that is nearer to
    /// the axis than to square to it.
    #[must_use]
    pub fn first(axis: [f64; 3], normal: [f64; 3]) -> SideBy {
        let along = dot(axis, normal);
        if 2.0 * along * along <= dot(normal, normal) {
            SideBy::Front
        } else {
            SideBy::Right
        }
    }
}

/// A flat where it stands in space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatPose {
    /// Where its origin is.
    pub origin: [f64; 3],
    /// Its x axis, unit.
    pub x: [f64; 3],
    /// Its y axis, unit and square to x.
    pub y: [f64; 3],
}

impl FlatPose {
    /// The way it faces.
    #[must_use]
    pub fn normal(&self) -> [f64; 3] {
        cross(self.x, self.y)
    }

    /// The way from the axis, square to it, to the side of a round face where this flat is laid, by
    /// the direction `by`. `up` is the axis' sense that is up; `inside`: the face looks toward its axis,
    /// as a hole's does. `None` where that direction runs along the axis, so it names no side.
    #[must_use]
    pub fn way(&self, up: [f64; 3], by: SideBy, inside: bool) -> Option<[f64; 3]> {
        // The way the face looks there.
        let looks = match by {
            SideBy::Front => square_part(self.normal(), up)?,
            SideBy::Right => square_part(cross(self.x, up), up)?,
        };
        Some(if inside { scaled(looks, -1.0) } else { looks })
    }
}

/// The unit of `v`'s part square to the unit `axis`; `None` where `v` runs along it.
fn square_part(v: [f64; 3], axis: [f64; 3]) -> Option<[f64; 3]> {
    let part = sub(v, scaled(axis, dot(v, axis)));
    (length(part) > NO_LEAN * length(v))
        .then(|| unit(part))
        .flatten()
}

/// What an edge says of a place on a round face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeGives {
    /// It runs round the face: how far along the axis from the surface's origin.
    Height(f64),
    /// It runs along the face: the way from the axis to it, a unit vector.
    Way([f64; 3]),
}

impl EdgeGives {
    /// What a circle about `center`, square to the unit `normal`, says: its height, where it is about
    /// the surface's axis within `tol`. Its radius says nothing.
    #[must_use]
    pub fn circle(
        surface: &RoundSurface,
        center: [f64; 3],
        normal: [f64; 3],
        tol: f64,
    ) -> Option<EdgeGives> {
        let height = distance_along(center, surface.origin, surface.axis);
        let on_axis = add(surface.origin, scaled(surface.axis, height));
        (length(cross(normal, surface.axis)) <= ALONG && length(sub(center, on_axis)) <= tol)
            .then_some(EdgeGives::Height(height))
    }

    /// What the line through `point` along the unit `dir` says: the way round to it, where it is
    /// parallel to a cylinder's axis (at any distance but 0), or a straight line of a cone.
    #[must_use]
    pub fn line(
        surface: &RoundSurface,
        point: [f64; 3],
        dir: [f64; 3],
        tol: f64,
    ) -> Option<EdgeGives> {
        let axis = surface.axis;
        let rise = dot(dir, axis);
        let across = sub(dir, scaled(axis, rise));
        let way = if surface.slope == 0.0 {
            let from_origin = sub(point, surface.origin);
            let off = sub(from_origin, scaled(axis, dot(from_origin, axis)));
            (length(across) <= ALONG && length(off) > tol).then(|| unit(off))
        } else {
            // Through the tip, and as steep as the side. `rise` is above 0 on the way into the cone.
            let to_tip = scaled(axis, -surface.radius_at_origin / surface.slope);
            let from_tip = sub(point, add(surface.origin, to_tip));
            let beside = sub(from_tip, scaled(dir, dot(from_tip, dir)));
            let steep = (length(across) - surface.slope.abs() * rise.abs()).abs() <= ALONG;
            let on_cone = length(beside) <= tol && steep;
            on_cone.then(|| unit(scaled(across, rise.signum() * surface.slope.signum())))
        };
        way.flatten().map(EdgeGives::Way)
    }

    /// Whether `self` and `other` say the same, within `tol` at the distance `reach` from the axis.
    #[must_use]
    pub fn same(&self, other: &EdgeGives, tol: f64, reach: f64) -> bool {
        match (self, other) {
            (EdgeGives::Height(a), EdgeGives::Height(b)) => (a - b).abs() <= tol,
            (EdgeGives::Way(a), EdgeGives::Way(b)) => length(sub(*a, *b)) * reach <= tol,
            _ => false,
        }
    }
}

/// A straight line in space: one of those a spline face that unrolls is made of, or an edge along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StraightLine {
    /// A point of it.
    pub on: [f64; 3],
    /// Its unit direction.
    pub along: [f64; 3],
}

impl StraightLine {
    /// The line's point nearest `p`: the one level with it along the line.
    #[must_use]
    pub fn nearest(&self, p: [f64; 3]) -> [f64; 3] {
        let far = distance_along(p, self.on, self.along);
        add(self.on, scaled(self.along, far))
    }

    /// Whether `other` is this line, either way along: parallel to it, and within `tol` of it.
    #[must_use]
    pub fn same(&self, other: &StraightLine, tol: f64) -> bool {
        let beside = sub(self.nearest(other.on), other.on);
        length(cross(self.along, other.along)) <= ALONG && length(beside) <= tol
    }
}

impl StraightLine {
    /// The sense of this line of a wall that is up. `lean` is the mean direction of the wall's lines, in the
    /// sense that they all have and this one is given in; `up` agrees with it or is against it, and so
    /// with every line of the wall alike, whichever way each leans by itself. `None` where `up` is square to
    /// `lean`.
    #[must_use]
    pub fn up(&self, lean: [f64; 3], up: [f64; 3]) -> Option<[f64; 3]> {
        along_up(lean, up)?;
        Some(scaled(self.along, dot(lean, up).signum()))
    }
}

/// How far along the axis `point` is from the surface's origin.
#[must_use]
pub fn height_of(surface: &RoundSurface, point: [f64; 3]) -> f64 {
    distance_along(point, surface.origin, surface.axis)
}

/// Whether a face of `surface` whose outward direction at its point `on` is `outward` looks toward the
/// axis, as a hole's does.
#[must_use]
pub fn looks_inward(surface: &RoundSurface, on: [f64; 3], outward: [f64; 3]) -> bool {
    let height = height_of(surface, on);
    let on_axis = add(surface.origin, scaled(surface.axis, height));
    dot(sub(on, on_axis), outward) < 0.0
}

/// The point of `surface` at `height` along its axis, on the side `way` (a unit vector square to the
/// axis). `None` at a cone's tip or past it.
#[must_use]
pub fn on_side(surface: &RoundSurface, height: f64, way: [f64; 3]) -> Option<[f64; 3]> {
    let radius = surface.radius_at(height);
    (radius > 0.0).then(|| {
        let on_axis = add(surface.origin, scaled(surface.axis, height));
        add(on_axis, scaled(way, radius))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];
    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

    /// Two lines of one wall that lean to either side of level have one sense of up, and turned about, the
    /// other one.
    #[test]
    fn the_lines_of_a_wall_go_up_together() {
        let line = |along: [f64; 3]| StraightLine { on: X, along };
        let (rises, falls) = (line([0.8, 0.0, 0.6]), line([0.8, 0.0, -0.6]));
        for (up, sense) in [(X, 1.0), ([-1.0, 0.0, 9.0], -1.0)] {
            assert_eq!(rises.up(X, up), Some([0.8 * sense, 0.0, 0.6 * sense]));
            assert_eq!(falls.up(X, up), Some([0.8 * sense, 0.0, -0.6 * sense]));
        }
        assert_eq!(rises.up(X, Z), None);
    }

    fn close(a: [f64; 3], b: [f64; 3]) {
        assert!(length(sub(a, b)) < 1e-12, "{a:?}, not {b:?}");
    }

    fn pose(x: [f64; 3], y: [f64; 3]) -> FlatPose {
        FlatPose {
            origin: [0.0; 3],
            x,
            y,
        }
    }

    #[test]
    fn up_is_z_then_y_then_x_and_is_kept_past_level() {
        assert_eq!(upward(DOWN), Z);
        assert_eq!(upward([0.6, -0.8, 0.0]), [-0.6, 0.8, 0.0]);
        assert_eq!(upward([-1.0, 0.0, 1e-12]), [1.0, 0.0, -1e-12]);
        // A lying axis tilted a hair either way: worked out again, up would turn over.
        for lean in [1e-3, -1e-3] {
            let axis = [1.0, 0.0, lean];
            assert!(along_up(axis, X).unwrap()[0] > 0.0);
        }
        assert!(upward([1.0, 0.0, -1e-3])[0] < 0.0);
        assert_eq!(along_up(X, Z), None);
    }

    /// An upright cylinder: the named planes, by hand.
    #[test]
    fn a_flat_is_laid_on_the_side_it_faces() {
        let (xy, xz, yz) = (pose(X, Y), pose(X, DOWN), pose(Y, Z));
        for (flat, by, way) in [
            (yz, SideBy::Front, X),
            (xz, SideBy::Front, Y),
            (xy, SideBy::Right, [0.0, -1.0, 0.0]),
        ] {
            assert_eq!(SideBy::first(Z, flat.normal()), by);
            close(flat.way(Z, by, false).unwrap(), way);
            // In a hole the same flat is read from the same side, so it is across the axis.
            close(flat.way(Z, by, true).unwrap(), scaled(way, -1.0));
        }
        assert_eq!(xy.way(Z, SideBy::Front, false), None);
        assert_eq!(pose(Z, X).way(Z, SideBy::Right, false), None);
    }

    /// Tilted about its y axis from upright to flat, a sketch keeps its side with the first choice,
    /// where the choice made again would change it at 45 degrees.
    #[test]
    fn the_side_does_not_jump_as_the_flat_tilts() {
        let tilted = |degrees: f64| {
            let (s, c) = degrees.to_radians().det_sin_cos();
            pose([-s, 0.0, -c], [0.0, 1.0, 0.0])
        };
        let mut jumps = 0;
        let mut last = SideBy::Front;
        for degrees in 0..90 {
            let flat = tilted(f64::from(degrees));
            let way = flat.way(Z, SideBy::Front, false).unwrap();
            close(way, X);
            let again = SideBy::first(Z, flat.normal());
            jumps += usize::from(again != last);
            last = again;
        }
        assert_eq!(jumps, 1);
        assert_eq!(tilted(90.0).way(Z, SideBy::Front, false), None);
    }

    #[test]
    fn a_line_is_the_same_whichever_way_it_runs() {
        let on = |on, along| StraightLine { on, along };
        let line = on([3.0, 4.0, 5.0], Z);
        close(line.nearest([30.0, 0.0, 50.0]), [3.0, 4.0, 50.0]);
        assert!(line.same(&on([3.0, 4.0, 90.0], DOWN), 1e-6));
        assert!(!line.same(&on([3.0, 4.1, 5.0], Z), 1e-6));
        assert!(!line.same(&on([3.0, 4.0, 5.0], X), 1e-6));
    }

    #[test]
    fn edges_give_a_height_or_a_way_round() {
        let bar = RoundSurface::cylinder([0.0, 0.0, 5.0], Z, 10.0);
        let rim = EdgeGives::circle(&bar, [0.0, 0.0, 40.0], DOWN, 1e-6);
        assert_eq!(rim, Some(EdgeGives::Height(35.0)));
        assert_eq!(EdgeGives::circle(&bar, [1.0, 0.0, 40.0], Z, 1e-6), None);
        assert_eq!(EdgeGives::circle(&bar, [0.0, 0.0, 40.0], X, 1e-6), None);
        let side = EdgeGives::line(&bar, [0.0, 30.0, 7.0], DOWN, 1e-6);
        assert_eq!(side, Some(EdgeGives::Way(Y)));
        assert_eq!(EdgeGives::line(&bar, [0.0, 0.0, 7.0], Z, 1e-6), None);
        assert_eq!(EdgeGives::line(&bar, [0.0, 30.0, 7.0], X, 1e-6), None);

        // A cone of half angle 45 degrees, its tip at z = 50, opening downward.
        let cone = RoundSurface {
            origin: [0.0, 0.0, 50.0],
            axis: DOWN,
            radius_at_origin: 0.0,
            slope: 1.0,
        };
        let r = crate::det::sqrt(0.5);
        for dir in [[r, 0.0, -r], [-r, 0.0, r]] {
            let Some(EdgeGives::Way(way)) = EdgeGives::line(&cone, [20.0, 0.0, 30.0], dir, 1e-6)
            else {
                panic!("a line of the cone")
            };
            close(way, X);
        }
        assert_eq!(EdgeGives::line(&cone, [20.0, 0.0, 30.0], Z, 1e-6), None);
        assert_eq!(
            EdgeGives::line(&cone, [21.0, 0.0, 30.0], [r, 0.0, -r], 1e-6),
            None
        );
        // The same cone from its point on the axis at z = 40, where its radius is 10; and one of radius 10
        // at z = 0 that widens upward, its tip at z = -10.
        let lower = RoundSurface {
            origin: [0.0, 0.0, 40.0],
            radius_at_origin: 10.0,
            ..cone
        };
        let rising = RoundSurface {
            origin: [0.0; 3],
            axis: Z,
            radius_at_origin: 10.0,
            slope: 1.0,
        };
        for (cone, point, dir) in [
            (lower, [20.0, 0.0, 30.0], [r, 0.0, -r]),
            (rising, [10.0, 0.0, 0.0], [r, 0.0, r]),
        ] {
            let Some(EdgeGives::Way(way)) = EdgeGives::line(&cone, point, dir, 1e-6) else {
                panic!("a line of the cone")
            };
            close(way, X);
            let beside = [point[0] + 1.0, point[1], point[2]];
            assert_eq!(EdgeGives::line(&cone, beside, dir, 1e-6), None);
        }
        close(on_side(&cone, 20.0, Y).unwrap(), [0.0, 20.0, 30.0]);
        assert_eq!(on_side(&cone, 0.0, Y), None);
        assert_eq!(on_side(&cone, -1.0, Y), None);
        close(on_side(&bar, 1.0, Y).unwrap(), [0.0, 10.0, 6.0]);
        assert!(!looks_inward(&bar, [0.0, 10.0, 6.0], Y));
        assert!(looks_inward(&bar, [0.0, -10.0, 6.0], Y));

        let (a, b) = (EdgeGives::Height(1.0), EdgeGives::Height(1.1));
        assert!(a.same(&a, 1e-6, 10.0) && !a.same(&b, 1e-6, 10.0));
        assert!(!a.same(&EdgeGives::Way(X), 1e-6, 10.0));
        assert!(!EdgeGives::Way(X).same(&EdgeGives::Way(Y), 1e-6, 10.0));
    }
}
