//! The part of a body's box that a view shows, and the box a finer display mesh is made in for it.
//!
//! A display mesh is made to a tolerance that is a share of the whole body's size. Seen up close, a
//! long body shows a small part of itself, and only that part needs a finer mesh. [`ViewVolume`] is
//! the space a view shows, [`ViewVolume::part_of`] a box's part in it, and [`GridBox`] that part
//! with a margin, rounded outward to a grid, so that it stays the same while the view moves a little.
//! [`surface_share`] is about how much of the body that is.

use cad_values::Vec3;

use crate::det;
use crate::prelude::*;
use crate::values::Aabb3;

/// The space a view shows: a pyramid from the eye (perspective) or a box along the line of sight
/// (orthographic), between two depths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewVolume {
    /// Where depths are measured from.
    pub eye: Vec3,
    /// Unit line of sight, away from the eye.
    pub sight: Vec3,
    /// Unit direction to the right in the picture, square to the line of sight.
    pub right: Vec3,
    /// Unit direction up in the picture, square to both.
    pub up: Vec3,
    /// Half the picture's width and height (mm): at a depth of 1 mm in perspective, where they
    /// grow with the depth, and at every depth otherwise.
    pub half: [f64; 2],
    /// Whether the picture is in perspective.
    pub perspective: bool,
    /// The least and the greatest depth shown; an end that is not finite is none.
    pub depth: [f64; 2],
}

/// A box's part in a view ([`ViewVolume::part_of`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InView {
    /// The box round it.
    pub bounds: Aabb3,
    /// Its least depth: how near it comes to the eye.
    pub nearest: f64,
}

/// The points `p` with `n · p <= d`.
#[derive(Clone, Copy)]
struct Side {
    n: Vec3,
    d: f64,
}

/// Rounding allowed in the test whether a corner lies on the shown side of a plane, as a share of
/// the box's size: nothing a mesh is made to.
const ON_SIDE: f64 = 1e-9;

/// Half the width and height of a picture that, kept in the middle, holds all that one of `half`
/// shows after its lens moved it by `shift`: right and up, as shares of the picture's height. A
/// moved picture shows more to one side only.
#[must_use]
pub fn half_holding_shift(half: [f64; 2], shift: [f64; 2]) -> [f64; 2] {
    let ([w, h], [x, y]) = (half, shift);
    [w + 2.0 * x.abs() * h, h + 2.0 * y.abs() * h]
}

impl ViewVolume {
    /// The space a picture `aspect` times as wide as it is high shows from `eye`, with the unit
    /// directions to the right, up and back toward the eye. An orthographic picture gives half its
    /// height (mm) as `half_height`; one in perspective gives none, and opens by the angle `fov`
    /// (radians) from top to bottom.
    #[must_use]
    pub fn of_picture(
        eye: Vec3,
        [right, up, back]: [Vec3; 3],
        fov: f64,
        half_height: Option<f64>,
        aspect: f64,
    ) -> ViewVolume {
        let perspective = half_height.is_none();
        let half = half_height.unwrap_or_else(|| det::tan(fov * 0.5));
        // An orthographic view shows what lies behind the eye too.
        let nearest = if perspective { 0.0 } else { f64::NEG_INFINITY };
        ViewVolume {
            eye,
            sight: -back,
            right,
            up,
            half: [half * aspect, half],
            perspective,
            depth: [nearest, f64::INFINITY],
        }
    }

    /// The same view through a picture `by` times as wide and as high round the same middle.
    #[must_use]
    pub fn widened(&self, by: [f64; 2]) -> ViewVolume {
        let [w, h] = self.half;
        let [x, y] = by;
        ViewVolume {
            half: [w * x, h * y],
            ..*self
        }
    }

    /// The view round the same middle that holds this one with its picture moved by `shift`
    /// ([`half_holding_shift`]).
    #[must_use]
    pub fn holding_shift(&self, shift: [f64; 2]) -> ViewVolume {
        ViewVolume {
            half: half_holding_shift(self.half, shift),
            ..*self
        }
    }

    /// The same view of everything moved: `point` says where a point goes and `direction` where a
    /// direction does, both of one rigid map. A placed copy is looked at in its definition's own
    /// frame this way, where its box is tight however the copy is turned.
    #[must_use]
    pub fn moved(
        &self,
        point: impl Fn(Vec3) -> Vec3,
        direction: impl Fn(Vec3) -> Vec3,
    ) -> ViewVolume {
        ViewVolume {
            eye: point(self.eye),
            sight: direction(self.sight),
            right: direction(self.right),
            up: direction(self.up),
            ..*self
        }
    }

    /// The part of the box `b` this view shows, or `None` when it shows none of it. The part is
    /// convex, so the box round its corners holds all of it.
    #[must_use]
    pub fn part_of(&self, b: &Aabb3) -> Option<InView> {
        let mut part = InView {
            bounds: Aabb3::EMPTY,
            nearest: f64::INFINITY,
        };
        for p in self.corners_in(b) {
            part.bounds.add(p);
            part.nearest = part.nearest.min((p - self.eye).dot(self.sight));
        }
        (!part.bounds.is_empty()).then_some(part)
    }

    /// The corners of the convex solid common to `b` and this view, some of them more than once:
    /// the points where three of the planes round the two meet, on the inner side of the others.
    /// At most twelve planes, so 220 meetings; no edges have to be followed, and a box with no
    /// thickness (a flat body) is no special case.
    #[must_use]
    pub fn corners_in(&self, b: &Aabb3) -> Vec<Vec3> {
        if b.is_empty() || !(b.min.is_finite() && b.max.is_finite()) {
            return Vec::new();
        }
        // About the box's centre, so that a body far from the origin loses no digits.
        let middle = b.center();
        let sides = self.sides(b, middle);
        let slack = ON_SIDE * b.size().len();
        let mut corners = Vec::new();
        for (i, p) in sides.iter().enumerate() {
            for (j, q) in sides.iter().enumerate().skip(i + 1) {
                for r in sides.iter().skip(j + 1) {
                    if let Some(x) = meet(p, q, r)
                        && sides.iter().all(|s| s.n.dot(x) - s.d <= slack)
                    {
                        corners.push(middle + x);
                    }
                }
            }
        }
        corners
    }

    /// The planes round `b` and round this view, about `middle`.
    fn sides(&self, b: &Aabb3, middle: Vec3) -> Vec<Side> {
        let mut sides = Vec::new();
        let (lo, hi) = (b.min - middle, b.max - middle);
        for (axis, lo, hi) in [
            (Vec3::X, lo.x, hi.x),
            (Vec3::Y, lo.y, hi.y),
            (Vec3::Z, lo.z, hi.z),
        ] {
            sides.push(Side { n: axis, d: hi });
            sides.push(Side { n: -axis, d: -lo });
        }
        let eye = self.eye - middle;
        for (across, half) in [
            (self.right, self.half[0]),
            (-self.right, self.half[0]),
            (self.up, self.half[1]),
            (-self.up, self.half[1]),
        ] {
            let (n, d) = if self.perspective {
                (across - self.sight * half, 0.0)
            } else {
                (across, half)
            };
            sides.push(Side {
                n,
                d: d + n.dot(eye),
            });
        }
        let at = eye.dot(self.sight);
        let [near, far] = self.depth;
        if far.is_finite() {
            sides.push(Side {
                n: self.sight,
                d: at + far,
            });
        }
        if near.is_finite() {
            sides.push(Side {
                n: -self.sight,
                d: -(at + near),
            });
        }
        sides
    }
}

/// Where three planes meet; `None` for planes that do not meet in one point.
fn meet(p: &Side, q: &Side, r: &Side) -> Option<Vec3> {
    let (qr, rp, pq) = (q.n.cross(r.n), r.n.cross(p.n), p.n.cross(q.n));
    let det = p.n.dot(qr);
    let x = (qr * p.d + rp * q.d + pq * r.d) * (1.0 / det);
    (det.abs() > 1e-12 && x.is_finite()).then_some(x)
}

/// How far a [`GridBox`] reaches past the part it is made for, on every side, as a share of the
/// part's longest side.
const MARGIN: f64 = 0.5;

/// A box on a grid whose step is a power of two mm, a quarter to a half of the longest side of the
/// part it was made for ([`GridBox::around`]). Two parts a little apart mostly give the same box,
/// which can be told apart, and kept by, exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GridBox {
    /// The grid's step is two to this power (mm).
    step: i32,
    /// The least and the greatest corner, in steps.
    lo: [i64; 3],
    hi: [i64; 3],
}

impl GridBox {
    /// The box round `part` with a margin of half its longest side, rounded outward to the grid:
    /// at most three times that side long. `None` for an empty part, a single point, or one so far
    /// from the origin that the grid's step is lost there.
    #[must_use]
    pub fn around(part: &Aabb3) -> Option<GridBox> {
        let size = part.size();
        let longest = size.x.max(size.y).max(size.z);
        let farthest = [part.min, part.max].into_iter().fold(0.0_f64, |far, p| {
            far.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
        });
        if !(longest.is_finite() && longest > 1e-9 * farthest.max(1e-3)) {
            return None;
        }
        let step = det::log2(longest).floor() as i32 - 1;
        let (margin, steps) = (MARGIN * longest, det::exp2(-f64::from(step)));
        let down = |x: f64| ((x - margin) * steps).floor() as i64;
        let up = |x: f64| ((x + margin) * steps).ceil() as i64;
        Some(GridBox {
            step,
            lo: [down(part.min.x), down(part.min.y), down(part.min.z)],
            hi: [up(part.max.x), up(part.max.y), up(part.max.z)],
        })
    }

    /// The box itself.
    #[must_use]
    pub fn bounds(&self) -> Aabb3 {
        let step = det::exp2(f64::from(self.step));
        let at = |[x, y, z]: [i64; 3]| Vec3::new(x as f64 * step, y as f64 * step, z as f64 * step);
        Aabb3 {
            min: at(self.lo),
            max: at(self.hi),
        }
    }

    /// Whether all of `part` lies in it.
    #[must_use]
    pub fn holds(&self, part: &Aabb3) -> bool {
        let b = self.bounds();
        b.min.x <= part.min.x
            && b.min.y <= part.min.y
            && b.min.z <= part.min.z
            && part.max.x <= b.max.x
            && part.max.y <= b.max.y
            && part.max.z <= b.max.z
    }
}

/// About what share of a body's surface lies in `part`, told from the body's box `whole` alone: the
/// share of the box's own surface, each side's area shrunk to the lengths `part` covers of it. A
/// rod seen over a twentieth of its length gives about a twentieth, a plate seen over a quarter of
/// its length and of its width a sixteenth. 1 for a box with no surface.
#[must_use]
pub fn surface_share(part: &Aabb3, whole: &Aabb3) -> f64 {
    let covered = |a: f64, b: f64, lo: f64, hi: f64| (b.min(hi) - a.max(lo)).max(0.0);
    let half_surface = |x: f64, y: f64, z: f64| x * y + y * z + z * x;
    let e = whole.size();
    let all = half_surface(e.x, e.y, e.z);
    let seen = half_surface(
        covered(part.min.x, part.max.x, whole.min.x, whole.max.x),
        covered(part.min.y, part.max.y, whole.min.y, whole.max.y),
        covered(part.min.z, part.max.z, whole.min.z, whole.max.z),
    );
    if all.is_finite() && all > 0.0 {
        (seen / all).min(1.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aabb(min: [f64; 3], max: [f64; 3]) -> Aabb3 {
        let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        Aabb3 {
            min: v(min),
            max: v(max),
        }
    }

    /// Looking straight down from 100 mm above the origin.
    fn from_above(half: [f64; 2], perspective: bool) -> ViewVolume {
        ViewVolume {
            eye: Vec3::new(0.0, 0.0, 100.0),
            sight: -Vec3::Z,
            right: Vec3::X,
            up: Vec3::Y,
            half,
            perspective,
            depth: [f64::NEG_INFINITY, f64::INFINITY],
        }
    }

    /// Moved by a quarter of its height to the left and a tenth up, a picture 60 mm wide and 40 mm
    /// high shows up to 40 mm to one side and 24 mm down, at whatever depth its size is given for.
    #[test]
    fn a_wider_picture_holds_all_that_a_moved_one_shows() {
        let [w, h] = half_holding_shift([30.0, 20.0], [-0.25, 0.1]);
        assert!(
            (w - 40.0).abs() < 1e-12 && (h - 24.0).abs() < 1e-12,
            "{w} {h}"
        );
        assert_eq!(half_holding_shift([30.0, 20.0], [0.0; 2]), [30.0, 20.0]);
        let view = from_above([0.3, 0.2], true);
        let held = view.holding_shift([-0.25, 0.1]);
        assert_eq!(held.half, half_holding_shift([0.3, 0.2], [-0.25, 0.1]));
        assert_eq!(
            ViewVolume {
                half: view.half,
                ..held
            },
            view
        );
    }

    /// A picture twice as wide as it is high: one 30 mm from middle to top shows 60 mm to each side
    /// at every depth and behind the eye too, one that opens by a right angle shows as far up as it
    /// is deep.
    #[test]
    fn a_picture_shows_the_space_its_opening_says() {
        let eye = Vec3::new(0.0, 0.0, 100.0);
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let flat = ViewVolume::of_picture(eye, axes, 0.0, Some(30.0), 2.0);
        assert_eq!(
            flat,
            ViewVolume {
                ..from_above([60.0, 30.0], false)
            }
        );
        let open = ViewVolume::of_picture(eye, axes, std::f64::consts::FRAC_PI_2, None, 2.0);
        assert!(
            (open.half[0] - 2.0).abs() < 1e-12 && (open.half[1] - 1.0).abs() < 1e-12,
            "{:?}",
            open.half
        );
        assert_eq!((open.depth, open.perspective), ([0.0, f64::INFINITY], true));
    }

    fn close(a: &Aabb3, min: [f64; 3], max: [f64; 3]) {
        let b = aabb(min, max);
        assert!(
            a.min.dist(b.min) < 1e-9 && a.max.dist(b.max) < 1e-9,
            "{a:?} instead of {b:?}"
        );
    }

    /// A plate wider than the picture, seen from above: the part shown is the picture's own width
    /// in an orthographic view, and the picture's width at the plate's far side in perspective.
    /// Worked out by hand. A box beside the picture shows nothing, and one inside it all of itself.
    #[test]
    fn a_plate_seen_from_above_shows_the_pictures_width() {
        let plate = aabb([-500.0, -500.0, -10.0], [500.0, 500.0, 0.0]);
        let flat = from_above([20.0, 15.0], false).part_of(&plate).unwrap();
        close(&flat.bounds, [-20.0, -15.0, -10.0], [20.0, 15.0, 0.0]);
        assert!((flat.nearest - 100.0).abs() < 1e-9);
        // Half a picture of 0.1 of the depth: 10 mm at the top, 11 mm at the bottom.
        let deep = from_above([0.1, 0.1], true).part_of(&plate).unwrap();
        close(&deep.bounds, [-11.0, -11.0, -10.0], [11.0, 11.0, 0.0]);
        assert!((deep.nearest - 100.0).abs() < 1e-9);
        // Down to a depth of 104 mm only.
        let shallow = ViewVolume {
            depth: [1.0, 104.0],
            ..from_above([0.1, 0.1], true)
        };
        close(
            &shallow.part_of(&plate).unwrap().bounds,
            [-10.4, -10.4, -4.0],
            [10.4, 10.4, 0.0],
        );
        // A sheet with no thickness has a part of its own.
        let sheet = aabb([-500.0, -500.0, 0.0], [500.0, 500.0, 0.0]);
        close(
            &from_above([0.1, 0.1], true).part_of(&sheet).unwrap().bounds,
            [-10.0, -10.0, 0.0],
            [10.0, 10.0, 0.0],
        );
        let beside = aabb([40.0, 0.0, 0.0], [60.0, 5.0, 5.0]);
        assert_eq!(from_above([0.1, 0.1], true).part_of(&beside), None);
        assert_eq!(from_above([0.1, 0.1], true).part_of(&Aabb3::EMPTY), None);
        let small = aabb([-1.0, -2.0, 0.0], [3.0, 1.0, 4.0]);
        close(
            &from_above([0.1, 0.1], true).part_of(&small).unwrap().bounds,
            [-1.0, -2.0, 0.0],
            [3.0, 1.0, 4.0],
        );
        // The plate and the view both turned a quarter about x and moved: the same part, moved.
        let turn = |p: Vec3| Vec3::new(p.x, -p.z, p.y);
        let there =
            from_above([0.1, 0.1], true).moved(|p| turn(p) + Vec3::new(5.0, 0.0, -1.0), turn);
        let turned = aabb([-495.0, 0.0, -501.0], [505.0, 10.0, 499.0]);
        let part = there.part_of(&turned).unwrap();
        close(&part.bounds, [-6.0, 0.0, -12.0], [16.0, 10.0, 10.0]);
        assert!((part.nearest - 100.0).abs() < 1e-9);
    }

    /// Views at a slant over long, flat and compact boxes, near the origin and 100 m from it: every
    /// point of the box that the view shows lies in the part found, and every corner of the part is
    /// a point of the box that the view shows. Checked against the picture's own rule, point by
    /// point, so a plane left out or turned round is caught.
    #[test]
    fn a_slanted_view_finds_all_it_shows_and_no_more() {
        let shapes = [[10.0, 10.0, 800.0], [400.0, 300.0, 5.0], [40.0, 50.0, 60.0]];
        let mut seen = 0;
        for (case, size) in shapes.into_iter().cycle().take(36).enumerate() {
            let k = case as f64;
            let at = if case % 2 == 0 {
                Vec3::ZERO
            } else {
                Vec3::new(1e5, -1e5, 5e4)
            };
            let half = Vec3::new(size[0], size[1], size[2]) * 0.5;
            let b = Aabb3 {
                min: at - half,
                max: at + half,
            };
            let (turn, tilt) = (0.7 * k, 0.35 + 0.09 * k);
            let ((st, ct), (sp, cp)) = (det::sin_cos(turn), det::sin_cos(tilt));
            let sight = Vec3::new(ct * cp, st * cp, -sp);
            let right = Vec3::new(st, -ct, 0.0);
            let up = right.cross(sight);
            let view = ViewVolume {
                eye: at + Vec3::new(0.0, 0.0, 0.3 * size[2]) - sight * 60.0,
                sight,
                right,
                up,
                half: if case % 4 < 2 {
                    [0.3, 0.2]
                } else {
                    [18.0, 12.0]
                },
                perspective: case % 4 < 2,
                depth: [1.0, 90.0],
            };
            let shows = |p: Vec3, slack: f64| {
                let r = p - view.eye;
                let depth = r.dot(sight);
                let grow = if view.perspective { depth } else { 1.0 };
                depth >= 1.0 - slack
                    && depth <= 90.0 + slack
                    && r.dot(right).abs() <= view.half[0] * grow + slack
                    && r.dot(up).abs() <= view.half[1] * grow + slack
            };
            let corners = view.corners_in(&b);
            for c in &corners {
                assert!(shows(*c, 1e-5), "case {case}: {c:?} is not shown");
                assert!(
                    c.x >= b.min.x - 1e-5
                        && c.x <= b.max.x + 1e-5
                        && c.z >= b.min.z - 1e-5
                        && c.z <= b.max.z + 1e-5,
                    "case {case}"
                );
            }
            let part = view.part_of(&b);
            let mut nearest = f64::INFINITY;
            for i in 0..=40 {
                for j in 0..=40 {
                    for l in 0..=40 {
                        let share =
                            Vec3::new(f64::from(i), f64::from(j), f64::from(l)) * (1.0 / 40.0);
                        let s = b.size();
                        let p = b.min + Vec3::new(share.x * s.x, share.y * s.y, share.z * s.z);
                        if !shows(p, 0.0) {
                            continue;
                        }
                        seen += 1;
                        nearest = nearest.min((p - view.eye).dot(sight));
                        let part = part.unwrap_or_else(|| {
                            panic!("case {case}: {p:?} is shown, no part found")
                        });
                        let (lo, hi) = (part.bounds.min, part.bounds.max);
                        assert!(
                            lo.x <= p.x + 1e-5
                                && lo.y <= p.y + 1e-5
                                && lo.z <= p.z + 1e-5
                                && p.x <= hi.x + 1e-5
                                && p.y <= hi.y + 1e-5
                                && p.z <= hi.z + 1e-5,
                            "case {case}: {p:?} is outside {part:?}"
                        );
                    }
                }
            }
            if let Some(part) = part {
                assert!(
                    part.nearest <= nearest + 1e-5,
                    "case {case}: {} above {nearest}",
                    part.nearest
                );
            }
        }
        assert!(seen > 10_000, "only {seen} points are shown");
    }

    /// The box holds the part with its margin and is at most three times as long. A view panned
    /// along a rod by three pictures asks for a new box only now and then, not at each of its 300
    /// steps, and coming back asks for the ones it had.
    #[test]
    fn a_grid_box_stays_while_the_view_moves_a_little() {
        let shown = |z: f64| aabb([-8.0, -8.0, z], [8.0, 8.0, z + 20.0]);
        let first = GridBox::around(&shown(-410.0)).unwrap();
        let b = first.bounds();
        assert!(
            b.min.z <= -420.0 && b.max.z >= -380.0 && b.size().z <= 60.0 && b.size().x <= 60.0,
            "{b:?}"
        );
        assert!(
            first.holds(&shown(-410.0))
                && first.holds(&shown(-405.0))
                && !first.holds(&shown(-370.0))
        );
        let boxes: std::collections::HashSet<GridBox> = (0..300)
            .filter_map(|i| GridBox::around(&shown(-410.0 + 0.2 * f64::from(i))))
            .collect();
        assert!(
            (8..=16).contains(&boxes.len()),
            "{} boxes over three pictures",
            boxes.len()
        );
        let back: std::collections::HashSet<GridBox> = (0..300)
            .rev()
            .filter_map(|i| GridBox::around(&shown(-410.0 + 0.2 * f64::from(i))))
            .collect();
        assert_eq!(back, boxes);
        for (size, at) in [(1e-4, 0.0), (3.0, 1e6), (5e5, -1e6)] {
            let part = aabb([at, 0.0, 0.0], [at + size, 0.5 * size, 0.0]);
            let b = GridBox::around(&part).unwrap();
            assert!(
                b.holds(&part) && b.bounds().size().x <= 3.0 * size,
                "size {size}: {b:?}"
            );
        }
        assert_eq!(GridBox::around(&Aabb3::EMPTY), None);
        assert_eq!(
            GridBox::around(&aabb([1.0; 3], [1.0; 3])),
            None,
            "a single point"
        );
        assert_eq!(
            GridBox::around(&aabb([1e12, 0.0, 0.0], [1e12 + 1.0, 1.0, 1.0])),
            None,
            "too far off to tell its size"
        );
    }

    /// The share told from the boxes, against values worked out by hand.
    #[test]
    fn a_surface_share_follows_the_long_sides() {
        let rod = aabb([-10.0, -10.0, 0.0], [10.0, 10.0, 800.0]);
        let near = surface_share(&aabb([-30.0, -30.0, 100.0], [30.0, 30.0, 140.0]), &rod);
        // Two of three sides are 20 x 800 and seen over 40 mm, the end is seen whole.
        assert!(
            (near - (2.0 * 20.0 * 40.0 + 400.0) / (2.0 * 20.0 * 800.0 + 400.0)).abs() < 1e-12,
            "{near}"
        );
        let plate = aabb([0.0, 0.0, 0.0], [800.0, 400.0, 0.0]);
        let quarter = surface_share(&aabb([0.0, 0.0, -5.0], [200.0, 100.0, 5.0]), &plate);
        assert!((quarter - 1.0 / 16.0).abs() < 1e-12, "{quarter}");
        assert_eq!(surface_share(&aabb([-1e3; 3], [1e3; 3]), &rod), 1.0);
        assert_eq!(surface_share(&aabb([900.0; 3], [950.0; 3]), &rod), 0.0);
        assert_eq!(
            surface_share(&rod, &Aabb3::EMPTY),
            1.0,
            "nothing known: all of it"
        );
    }
}
