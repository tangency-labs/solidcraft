//! Where a source stands so that a viewer sees it mirrored at a chosen point of a surface, and
//! where on that surface a source is seen: the law of reflection at one point and its tangent
//! plane. A flat surface is its own tangent plane, so there every answer is exact. On a curved
//! one the centre of the reflection is exact and its outline is the one of the tangent plane.

use crate::frame::{TransportRefused, transport, z_frame};
use crate::path::rotate_about;
use crate::prelude::*;
use cad_values::{Vec2, Vec3};

/// Where a surface is looked at from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Viewer {
    /// A viewer at a point: a view in perspective.
    At(Vec3),
    /// A viewer far off in this direction, the same for every point: a parallel view.
    Toward(Vec3),
}

impl Viewer {
    /// The unit direction from `point` to the viewer. `None` for a viewer at the point itself and
    /// for numbers that are not finite.
    #[must_use]
    pub fn direction_from(self, point: Vec3) -> Option<Vec3> {
        match self {
            Viewer::At(eye) => eye - point,
            Viewer::Toward(direction) => direction,
        }
        .normalized()
    }
}

/// A point of a mirroring surface with its tangent plane. The normal points to the side that
/// mirrors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPoint {
    point: Vec3,
    normal: Vec3,
}

impl MirrorPoint {
    /// The point `point` of a surface whose normal there is `normal`, of any length. `None` when
    /// the normal has no direction or a number is not finite.
    #[must_use]
    pub fn new(point: Vec3, normal: Vec3) -> Option<MirrorPoint> {
        let finite = [point.x, point.y, point.z].iter().all(|v| v.is_finite());
        let normal = normal.normalized()?;
        finite.then_some(MirrorPoint { point, normal })
    }

    /// The point on the surface.
    #[must_use]
    pub fn point(&self) -> Vec3 {
        self.point
    }

    /// The unit normal.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.normal
    }

    /// The same point, mirroring on the side `direction` points to.
    #[must_use]
    pub fn on_the_side_of(self, direction: Vec3) -> MirrorPoint {
        if self.normal.dot(direction) < 0.0 {
            return MirrorPoint {
                normal: -self.normal,
                ..self
            };
        }
        self
    }

    /// The angle of the unit direction `direction` above the tangent plane, in radians: a quarter
    /// turn along the normal, 0 along the surface, negative behind it.
    #[must_use]
    pub fn elevation(&self, direction: Vec3) -> f64 {
        crate::vector::clamped_asin(self.normal.dot(direction))
    }

    /// The unit direction the surface mirrors the unit direction `direction` into: both lie in one
    /// plane with the normal, at the same angle on either side of it. What stands that way from
    /// the point is seen there from `direction`, and the other way round.
    #[must_use]
    pub fn mirrored(&self, direction: Vec3) -> Vec3 {
        self.normal * (2.0 * self.normal.dot(direction)) - direction
    }

    /// How far `p` stands in front of the tangent plane.
    /// The ray from the point to a source `to`, begun `off` above the surface so that it does not
    /// meet the point itself: its start, its unit direction and how far along it the source is.
    #[must_use]
    pub fn way_out(&self, to: Viewer, off: f64) -> Option<(Vec3, Vec3, f64)> {
        let start = finite(self.point + self.normal * off)?;
        let room = match to {
            Viewer::At(source) => source.dist(start),
            Viewer::Toward(_) => f64::INFINITY,
        };
        Some((start, to.direction_from(start)?, room))
    }

    fn height(&self, p: Vec3) -> f64 {
        (p - self.point).dot(self.normal)
    }

    /// The point of the tangent plane where `viewer` sees the mirror image of `source`. `None`
    /// unless both stand in front of the plane.
    #[must_use]
    pub fn seen_at(&self, viewer: Viewer, source: Vec3) -> Option<Vec3> {
        let behind = self.height(source);
        let image = source - self.normal * (2.0 * behind);
        let seen = match viewer {
            Viewer::At(eye) => {
                let front = self.height(eye);
                if !(front > 0.0 && behind > 0.0) {
                    return None;
                }
                eye + (image - eye) * (front / (front + behind))
            }
            Viewer::Toward(direction) => {
                let direction = direction.normalized()?;
                let rise = self.normal.dot(direction);
                if !(rise > 0.0 && behind > 0.0) {
                    return None;
                }
                image + direction * (behind / rise)
            }
        };
        finite(seen)
    }

    /// The point of `panel`'s plane that `viewer` sees mirrored at `at`, a point of the tangent
    /// plane: the inverse of [`MirrorPoint::seen_at`] for a source in that plane. `None` where the
    /// mirrored sight line runs along the panel's plane or away from it.
    #[must_use]
    pub fn source_seen(&self, viewer: Viewer, at: Vec3, panel: &Panel) -> Option<Vec3> {
        let sight = viewer.direction_from(at)?;
        if self.normal.dot(sight) <= 0.0 {
            return None;
        }
        let way = self.mirrored(sight);
        let axis = panel.axis()?;
        let along = (panel.centre - at).dot(axis) / way.dot(axis);
        (along > 0.0).then(|| at + way * along).and_then(finite)
    }
}

/// Where a source stands from a target it faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    target: Vec3,
    way: Vec3,
    distance: f64,
}

impl Stand {
    /// `None` when the source stands on the target.
    #[must_use]
    pub fn of(source: Vec3, target: Vec3) -> Option<Stand> {
        Some(Stand {
            target,
            way: Viewer::At(source).direction_from(target)?,
            distance: source.dist(target),
        })
    }

    /// The unit direction from the target to the source.
    #[must_use]
    pub fn way(&self) -> Vec3 {
        self.way
    }

    /// Where the source stands.
    #[must_use]
    pub fn place(&self) -> Vec3 {
        self.target + self.way * self.distance
    }

    /// The source at `distance` from the target on the same line.
    #[must_use]
    pub fn at(self, distance: f64) -> Stand {
        Stand { distance, ..self }
    }

    /// The source turned by `angle` radians about the line through the target along `axis`.
    #[must_use]
    pub fn turned(self, axis: Vec3, angle: f64) -> Option<Stand> {
        let axis = axis.normalized().filter(|_| angle.is_finite())?;
        let way = rotate_about(self.way, Vec3::ZERO, axis, angle).normalized()?;
        Some(Stand { way, ..self })
    }
}

/// `origin` moved back against the unit `direction` until every ball (its centre and radius) lies
/// in front of it. It never moves forward.
#[must_use]
pub fn before_all(origin: Vec3, direction: Vec3, balls: impl Iterator<Item = (Vec3, f64)>) -> Vec3 {
    let back = balls
        .map(|(centre, radius)| (origin - centre).dot(direction) + radius)
        .fold(0.0_f64, f64::max);
    origin - direction * back
}

fn finite(p: Vec3) -> Option<Vec3> {
    [p.x, p.y, p.z].iter().all(|v| v.is_finite()).then_some(p)
}

/// A flat rectangular source: its centre and its two full sides `[u, v]`. It shines to the side
/// `u × v` points to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    /// The middle of the rectangle.
    pub centre: Vec3,
    /// The full sides `u` and `v`.
    pub sides: [Vec3; 2],
}

impl Panel {
    /// The unit direction it shines in. `None` when its sides span no area.
    #[must_use]
    pub fn axis(&self) -> Option<Vec3> {
        let [u, v] = self.sides;
        u.normalized()?.cross(v.normalized()?).normalized()
    }

    /// Whether it shines along the unit direction `way`, but for rounding.
    #[must_use]
    pub fn shines(&self, way: Vec3) -> bool {
        self.axis().is_some_and(|axis| axis.dot(way) > 1.0 - 1e-9)
    }

    /// The panel with its centre at `centre`, shining along the unit direction `axis`. Its sides
    /// take the shortest turn there and keep their lengths, so the way it lies on its axis
    /// changes no more than it must. A panel that shines the opposite way turns over its `u`.
    #[must_use]
    pub fn shining(&self, centre: Vec3, axis: Vec3) -> Option<Panel> {
        let (from, to) = (self.axis()?, axis.normalized()?);
        let turn = |side: Vec3, over: f64| {
            let length = side.len();
            match transport(side.normalized()?.into(), from.into(), to.into()) {
                Ok(way) => Some(Vec3::from(way) * length),
                Err(TransportRefused::Reverses) => Some(side * over),
                Err(TransportRefused::LostPerpendicular) => None,
            }
        };
        let [u, v] = self.sides;
        Some(Panel {
            centre: finite(centre)?,
            sides: [turn(u, 1.0)?, turn(v, -1.0)?],
        })
    }

    /// How the panel lies on its axis, in radians from -π to π: the turn of its `u` about the
    /// direction back towards it, from the x direction that the shortest turn of +Z to that
    /// direction gives. The reference changes smoothly with the axis, except for a panel that
    /// shines straight up.
    #[must_use]
    pub fn roll(&self) -> Option<f64> {
        let [x, y, _] = z_frame((-self.axis()?).into(), None).ok()?.map(Vec3::from);
        let [u, _] = self.sides;
        Some(crate::det::atan2(u.dot(y), u.dot(x)))
    }

    /// The panel turned about its axis to the roll `roll`, in radians ([`Panel::roll`]).
    #[must_use]
    pub fn rolled(&self, roll: f64) -> Option<Panel> {
        if !roll.is_finite() {
            return None;
        }
        let by = roll - self.roll()?;
        self.turned(self.centre, -self.axis()?, by)
    }

    /// The panel turned by `angle` radians about the line through `about` along `axis`. It keeps
    /// its distance from that line and the side it turns to it.
    #[must_use]
    pub fn turned(&self, about: Vec3, axis: Vec3, angle: f64) -> Option<Panel> {
        let axis = axis.normalized()?;
        if !angle.is_finite() {
            return None;
        }
        Some(Panel {
            centre: finite(rotate_about(self.centre, about, axis, angle))?,
            sides: self
                .sides
                .map(|side| rotate_about(side, Vec3::ZERO, axis, angle)),
        })
    }

    /// The panel with sides of these lengths, in the directions they have.
    #[must_use]
    pub fn resized(&self, [width, height]: [f64; 2]) -> Option<Panel> {
        let [u, v] = self.sides;
        Some(Panel {
            sides: [u.normalized()? * width, v.normalized()? * height],
            ..*self
        })
    }

    /// The point `local` of its plane, measured from the centre along its two sides.
    #[must_use]
    pub fn point(&self, local: Vec2) -> Option<Vec3> {
        let [u, v] = self.sides;
        finite(self.centre + u.normalized()? * local.x + v.normalized()? * local.y)
    }

    /// Where `p` lies in the panel's plane, from the centre along its two sides: the inverse of
    /// [`Panel::point`] for a rectangle.
    #[must_use]
    pub fn local(&self, p: Vec3) -> Option<Vec2> {
        let [u, v] = self.sides;
        let from = finite(p)? - self.centre;
        Some(Vec2::new(
            from.dot(u.normalized()?),
            from.dot(v.normalized()?),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_stands_off_its_target_and_turns_about_it() {
        let near = |a: Vec3, b: Vec3| assert!(a.dist(b) < 1e-9, "{a:?} is not {b:?}");
        let target = Vec3::new(10.0, 20.0, 30.0);
        assert_eq!(Stand::of(target, target), None);
        let stand = Stand::of(target + Vec3::X * 50.0, target).unwrap();
        near(stand.way(), Vec3::X);
        near(stand.place(), Vec3::new(60.0, 20.0, 30.0));
        near(stand.at(80.0).place(), Vec3::new(90.0, 20.0, 30.0));
        let quarter = std::f64::consts::FRAC_PI_2;
        near(
            stand.turned(Vec3::Z * 3.0, quarter).unwrap().place(),
            Vec3::new(10.0, 70.0, 30.0),
        );
        assert_eq!(stand.turned(Vec3::ZERO, quarter), None);
        assert_eq!(stand.turned(Vec3::Z, f64::NAN), None);
    }

    #[test]
    fn rays_start_off_the_surface_and_before_the_model() {
        let at = MirrorPoint::new(Vec3::ZERO, Vec3::Z).unwrap();
        let (start, way, room) = at
            .way_out(Viewer::At(Vec3::new(0.0, 0.0, 9.0)), 1.0)
            .unwrap();
        assert_eq!((start, way, room), (Vec3::Z, Vec3::Z, 8.0));
        let (start, way, room) = at.way_out(Viewer::Toward(Vec3::X * 2.0), 1.0).unwrap();
        assert_eq!((start, way, room), (Vec3::Z, Vec3::X, f64::INFINITY));
        assert_eq!(at.way_out(Viewer::At(Vec3::Z), 1.0), None);

        let balls = [
            (Vec3::new(-7.0, 3.0, 0.0), 2.0),
            (Vec3::new(4.0, 0.0, 0.0), 1.0),
        ];
        assert_eq!(
            before_all(Vec3::ZERO, Vec3::X, balls.into_iter()),
            Vec3::X * -9.0
        );
        assert_eq!(
            before_all(Vec3::X * -50.0, Vec3::X, balls.into_iter()),
            Vec3::X * -50.0
        );
    }

    #[test]
    fn a_panel_knows_which_way_it_shines() {
        let panel = Panel {
            centre: Vec3::ZERO,
            sides: [Vec3::X * 3.0, Vec3::Y * 2.0],
        };
        assert!(panel.shines(Vec3::Z));
        assert!(!panel.shines(-Vec3::Z));
        assert!(!panel.shines(Vec3::new(0.001, 0.0, 1.0).normalized().unwrap()));
        assert!(
            !Panel {
                sides: [Vec3::X, Vec3::X],
                ..panel
            }
            .shines(Vec3::Z)
        );
    }
    use crate::det::DetMath;

    const FLAT: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    fn near(a: Vec3, b: Vec3) {
        assert!(a.dist(b) < 1e-9, "{a:?} is not {b:?}");
    }

    fn panel() -> Panel {
        Panel {
            centre: Vec3::new(3.0, -40.0, 70.0),
            sides: [Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, -8.0, 0.0)],
        }
    }

    #[test]
    fn a_flat_surface_mirrors_the_viewer_to_the_known_place() {
        let hit = MirrorPoint::new(Vec3::new(5.0, 6.0, 7.0), FLAT * 4.0).unwrap();
        let way = hit.mirrored(Vec3::new(0.6, 0.0, 0.8));
        near(way, Vec3::new(-0.6, 0.0, 0.8));
        let placed = panel().shining(hit.point() + way * 100.0, -way).unwrap();
        near(placed.centre - hit.point(), Vec3::new(-60.0, 0.0, 80.0));
        near(placed.axis().unwrap(), Vec3::new(0.6, 0.0, -0.8));
        assert!((placed.sides[0].len() - 20.0).abs() < 1e-12);
        assert!((placed.sides[1].len() - 8.0).abs() < 1e-12);
    }

    #[test]
    fn a_ball_mirrors_a_far_viewer_at_twice_the_slope_of_the_place() {
        // A ball of radius 25 seen from +Z: where its normal leans by `a`, the source leans by 2a.
        for degrees in [0.0_f64, 12.0, 30.0, 44.0] {
            let a = degrees.to_radians();
            let out = Vec3::new(a.det_sin(), 0.0, a.det_cos());
            let hit = MirrorPoint::new(out * 25.0, out).unwrap();
            let way = hit.mirrored(Viewer::Toward(FLAT).direction_from(hit.point()).unwrap());
            near(
                way,
                Vec3::new((2.0 * a).det_sin(), 0.0, (2.0 * a).det_cos()),
            );
            assert!((hit.elevation(FLAT) - (std::f64::consts::FRAC_PI_2 - a)).abs() < 1e-12);
        }
    }

    #[test]
    fn a_source_is_seen_where_its_sight_line_is_mirrored() {
        let hit = MirrorPoint::new(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.2, -0.3, 0.9)).unwrap();
        let eye = Vec3::new(150.0, 20.0, 210.0);
        for viewer in [Viewer::At(eye), Viewer::Toward(eye)] {
            let sight = viewer.direction_from(hit.point()).unwrap();
            let way = hit.mirrored(sight);
            let placed = panel().shining(hit.point() + way * 90.0, -way).unwrap();
            near(hit.seen_at(viewer, placed.centre).unwrap(), hit.point());
            for corner in [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] {
                let local = Vec2::new(corner[0] * 10.0, corner[1] * 4.0);
                let source = placed.point(local).unwrap();
                let seen = hit.seen_at(viewer, source).unwrap();
                assert!((seen - hit.point()).dot(hit.normal()).abs() < 1e-9);
                // The angle in is the angle out, at the corner's own place.
                let out = viewer.direction_from(seen).unwrap();
                near(hit.mirrored(out), (source - seen).normalized().unwrap());
                let back = hit.source_seen(viewer, seen, &placed).unwrap();
                near(back, source);
                assert!(placed.local(back).unwrap().dist(local) < 1e-9);
            }
        }
    }

    #[test]
    fn nothing_is_seen_behind_or_along_the_surface() {
        let hit = MirrorPoint::new(Vec3::ZERO, FLAT).unwrap();
        let above = Vec3::new(0.0, 0.0, 10.0);
        assert_eq!(hit.seen_at(Viewer::At(-above), above), None);
        assert_eq!(hit.seen_at(Viewer::At(above), -above), None);
        assert_eq!(hit.seen_at(Viewer::Toward(Vec3::X), above), None);
        assert_eq!(Viewer::At(above).direction_from(above), None);
        let away = Panel {
            centre: -above,
            ..panel()
        };
        assert_eq!(hit.source_seen(Viewer::At(above), Vec3::ZERO, &away), None);
        assert_eq!(MirrorPoint::new(Vec3::ZERO, Vec3::ZERO), None);
        assert_eq!(MirrorPoint::new(Vec3::new(f64::NAN, 0.0, 0.0), FLAT), None);
        let behind = hit.on_the_side_of(-FLAT);
        near(behind.normal(), -FLAT);
        assert!(hit.elevation(-FLAT) < -1.5);
    }

    #[test]
    fn a_panel_is_rolled_turned_and_resized_about_its_own_centre() {
        let p = panel();
        for roll in [-3.0, -0.4, 0.0, 1.1, 2.9] {
            let rolled = p.rolled(roll).unwrap();
            assert!((rolled.roll().unwrap() - roll).abs() < 1e-12);
            near(rolled.axis().unwrap(), p.axis().unwrap());
            near(rolled.centre, p.centre);
        }
        // A panel overhead shining down has its `u` along X at no roll.
        near(
            p.rolled(0.0).unwrap().sides[0].normalized().unwrap(),
            Vec3::X,
        );
        let resized = p.resized([5.0, 50.0]).unwrap();
        near(resized.sides[0], Vec3::new(5.0, 0.0, 0.0));
        near(resized.sides[1], Vec3::new(0.0, -50.0, 0.0));
        // Turned about a point it faced, it is as far from it and still faces it.
        let about = p.centre + p.axis().unwrap() * 33.0;
        let turned = p.turned(about, Vec3::new(1.0, 2.0, -1.0), 0.8).unwrap();
        assert!((turned.centre.dist(about) - 33.0).abs() < 1e-9);
        near(turned.centre + turned.axis().unwrap() * 33.0, about);
        // The opposite way: over its `u`, still a rectangle of the same size.
        let over = p.shining(p.centre, -p.axis().unwrap()).unwrap();
        near(over.axis().unwrap(), -p.axis().unwrap());
        near(over.sides[0], p.sides[0]);
    }
}
