//! The walls that the sizes of a boss, a rest, a snap fit and a lip move, for a drag arrow on each
//! ([`SizeWall`]): where a stud or a pad whose sides lean in by a draft is as wide as its size
//! says, the sides of an arm and of the catch at its tip, and the edge a lip's width is measured
//! from. What a size may be is the application's choice; how much a draft takes off it is here.

use cad_values::{Loop2, Plane, Vec2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::profile::Seg2Geom;
use crate::size_walls::SizeWall;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// A stud or a pad on a face, sized where it meets the face. Its sides lean in toward the top by
/// its draft, or out for a draft below zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stud {
    /// The middle of its foot, on the face.
    pub foot: Vec3,
    /// Out of the face (unit).
    pub out: Vec3,
    /// How high it stands.
    pub height: f64,
    /// How far each side leans in for each unit of the height.
    lean: f64,
}

impl Stud {
    /// A stud whose sides lean by `draft` (radians). `None` for a height or a draft that makes none.
    #[must_use]
    pub fn new(foot: Vec3, out: Vec3, height: f64, draft: f64) -> Option<Self> {
        let lean = draft.det_tan();
        (height.is_finite() && height > 0.0 && lean.is_finite()).then_some(Self {
            foot,
            out,
            height,
            lean,
        })
    }

    /// The middle of its top.
    #[must_use]
    pub fn top(&self) -> Vec3 {
        self.foot + self.out * self.height
    }

    /// The side toward `dir` (unit, across the face), half way up: a pull of 1 is 2 of the width,
    /// as the stud stays about its middle.
    #[must_use]
    pub fn side(&self, dir: Vec3) -> SizeWall {
        let up = self.height * 0.5;
        SizeWall {
            base: self.foot + self.out * up - dir * (self.lean * up),
            dir,
            share: 0.5,
        }
    }

    /// The two sides of a rectangular one whose length runs `along` (unit, across the face): the
    /// length's and the width's.
    #[must_use]
    pub fn sides(&self, along: Vec3) -> [SizeWall; 2] {
        [self.side(along), self.side(self.out.cross(along))]
    }

    /// How much narrower it is than its size where it is narrowest in the `depth` below its top:
    /// at the top, or at the bottom of that depth for one that leans out. Below the face it is as
    /// wide as at the face.
    #[must_use]
    pub fn narrows(&self, depth: f64) -> f64 {
        let at = |up: f64| 2.0 * self.lean * up;
        at(self.height).max(at((self.height - depth).max(0.0)))
    }

    /// How deep below the top it is still wider than `hole`, for a stud `width` wide at the face:
    /// all the way (`None`), unless it leans out from a face where it is narrower than the hole.
    #[must_use]
    pub fn wider_down_to(&self, width: f64, hole: f64) -> Option<f64> {
        let over = hole - width;
        (self.lean < 0.0 && over >= 0.0).then(|| self.height + over / (2.0 * self.lean))
    }
}

/// A snap fit's arm on a face, with a catch at its tip. The arm's thickness lies behind the point
/// that places it, away from the catch, and its width about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arm {
    /// The point that places it, on the face.
    pub foot: Vec3,
    /// Out of the face (unit).
    pub out: Vec3,
    /// The way the catch points, across the face; what of it points out of the face is left out.
    pub hook: Vec3,
    /// How far the arm stands out of the face.
    pub length: f64,
    /// Its size against `hook`.
    pub thickness: f64,
    /// Its size across `hook`.
    pub width: f64,
    /// How far the catch reaches out from the arm.
    pub catch_depth: f64,
    /// How far down from the tip the catch begins.
    pub catch_length: f64,
}

/// The walls of an [`Arm`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArmWalls {
    /// The back, half way up, which the thickness moves.
    pub thickness: SizeWall,
    /// One side, half way up, which the width moves: a pull of 1 is 2 of it.
    pub width: SizeWall,
    /// The point of the catch.
    pub catch_depth: SizeWall,
    /// The underside of the catch, below its point and on the side away from the width's wall.
    pub catch_length: SizeWall,
}

impl Arm {
    /// Where its sizes move its walls. `None` for a catch that points nowhere across the face.
    #[must_use]
    pub fn walls(&self) -> Option<ArmWalls> {
        let hook = (self.hook - self.out * self.hook.dot(self.out)).normalized()?;
        let across = self.out.cross(hook);
        let middle = self.foot + self.out * (self.length * 0.5);
        let tip = self.foot + self.out * self.length;
        Some(ArmWalls {
            thickness: SizeWall {
                base: middle,
                dir: -hook,
                share: 1.0,
            },
            width: SizeWall {
                base: middle - hook * (self.thickness * 0.5),
                dir: across,
                share: 0.5,
            },
            catch_depth: SizeWall {
                base: tip - self.out * self.catch_length,
                dir: hook,
                share: 1.0,
            },
            catch_length: SizeWall {
                base: tip + hook * self.catch_depth - across * (self.width * 0.5),
                dir: -self.out,
                share: 1.0,
            },
        })
    }
}

/// The two edges of a rim in its face's plane, each running with the rim on its left: a lip's
/// width is measured from one of them toward the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Rim {
    /// The face's plane, its normal out of the part.
    pub plane: Plane,
    /// The edge the width starts at.
    pub edge: Loop2,
    /// The edge across the rim.
    pub other: Loop2,
}

/// A place on a [`Rim`]'s edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimPlace {
    /// The point on the edge.
    pub at: Vec3,
    /// Square to the edge into the rim (unit).
    pub into: Vec3,
    /// How wide the rim is there: how far away its other edge is.
    pub wide: f64,
}

impl Rim {
    /// The place on the edge `beside` along it from the point nearest `near`. An edge shorter than
    /// that is gone round. `None` for an edge without a length.
    #[must_use]
    pub fn place(&self, near: Vec3, beside: f64) -> Option<RimPlace> {
        let near = self.plane.to_local(near);
        let (mut from, _) = self
            .edge
            .segs
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.distance_to(near)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let long: f64 = self.edge.segs.iter().map(Seg2Geom::length).sum();
        if !(long.is_finite() && long > 0.0 && beside.is_finite()) {
            return None;
        }
        let first = self.edge.segs.get(from)?;
        let mut left = first.closest_param(near) * first.length() + beside;
        left = left.rem_euclid(long);
        // Once round at most: `left` is within the loop's length of the first piece's start.
        for _ in 0..=self.edge.segs.len() {
            let seg = self.edge.segs.get(from)?;
            let length = seg.length();
            if left <= length && length > 0.0 {
                let t = left / length;
                let at = seg.point_at(t);
                let into: Vec2 = seg.derivative(t).normalized()?.perp();
                let wide = self
                    .other
                    .segs
                    .iter()
                    .map(|s| s.distance_to(at))
                    .min_by(f64::total_cmp)?;
                let world = self.plane.to_world(at);
                return Some(RimPlace {
                    at: world,
                    into: (self.plane.to_world(at + into) - world).normalized()?,
                    wide,
                });
            }
            left -= length;
            from = (from + 1) % self.edge.segs.len();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use cad_values::Seg2;

    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-9
    }

    #[test]
    fn a_studs_side_stands_where_its_draft_puts_it() {
        let straight = Stud::new(v(5.0, 5.0, 3.0), Vec3::Z, 10.0, 0.0).expect("a stud");
        assert_eq!(straight.side(Vec3::X).at(8.0), v(9.0, 5.0, 8.0));
        assert_eq!(straight.side(Vec3::X).at(10.0), v(10.0, 5.0, 8.0));
        let [length, width] = straight.sides(Vec3::X);
        assert_eq!(length.at(20.0), v(15.0, 5.0, 8.0));
        assert_eq!(width.at(14.0), v(5.0, 12.0, 8.0));
        assert_eq!(straight.top(), v(5.0, 5.0, 13.0));
        assert_eq!(straight.narrows(4.0), 0.0);
        // Sides that lean in by 1 for each 10 of the height: half way up 0.5 on each side.
        let draft = 0.1f64.det_atan();
        let leaning = Stud::new(v(5.0, 5.0, 3.0), Vec3::Z, 10.0, draft).expect("a stud");
        assert!(near(leaning.side(Vec3::X).at(8.0), v(8.5, 5.0, 8.0)));
        assert!((leaning.narrows(4.0) - 2.0).abs() < 1e-9);
        assert_eq!(leaning.wider_down_to(8.0, 9.0), None);
        // Leaning out it is narrowest at the bottom of the hole, and never below the face.
        let flared = Stud::new(Vec3::ZERO, Vec3::Z, 10.0, -draft).expect("a stud");
        assert!((flared.narrows(4.0) + 1.2).abs() < 1e-9);
        assert_eq!(flared.narrows(12.0), 0.0);
        // 9 wide 5 up: a hole as wide ends there.
        assert!((flared.wider_down_to(8.0, 9.0).expect("a limit") - 5.0).abs() < 1e-9);
        assert_eq!(flared.wider_down_to(8.0, 7.0), None);
        for (height, draft) in [(0.0, 0.0), (f64::NAN, 0.0), (5.0, f64::NAN)] {
            assert_eq!(Stud::new(Vec3::ZERO, Vec3::Z, height, draft), None);
        }
    }

    #[test]
    fn an_arms_walls_stand_at_its_sizes_whichever_way_the_catch_points() {
        let arm = |hook: Vec3| Arm {
            foot: v(1.0, 2.0, 3.0),
            out: Vec3::Z,
            hook,
            length: 10.0,
            thickness: 1.5,
            width: 5.0,
            catch_depth: 1.0,
            catch_length: 2.0,
        };
        let walls = arm(Vec3::X).walls().expect("walls");
        assert_eq!(walls.thickness.at(1.5), v(-0.5, 2.0, 8.0));
        assert_eq!(walls.width.at(5.0), v(0.25, 4.5, 8.0));
        assert_eq!(walls.catch_depth.at(1.0), v(2.0, 2.0, 11.0));
        // Longer, the catch begins further down.
        assert_eq!(walls.catch_length.at(2.0), v(2.0, -0.5, 11.0));
        assert_eq!(walls.catch_length.at(3.0), v(2.0, -0.5, 10.0));
        // Neither its length nor what of it points out of the face counts.
        assert_eq!(arm(v(2.0, 0.0, 1.0)).walls(), Some(walls));
        assert_eq!(arm(Vec3::Z).walls(), None);
        let turned = arm(-Vec3::Y).walls().expect("walls");
        assert_eq!(turned.catch_depth.at(1.5), v(1.0, 0.5, 11.0));
        assert_eq!(turned.thickness.dir, Vec3::Y);
        assert_eq!(turned.width.dir, Vec3::X);
    }

    /// The rim of a box of 80 by 50 open at the top, its walls 2 thick, at a height of 30.
    fn rim(outside: bool) -> Rim {
        let square = |from: f64, x: f64, y: f64| {
            [(from, from), (x, from), (x, y), (from, y)].map(|(x, y)| Vec2::new(x, y))
        };
        let outer = Loop2::polygon(&square(0.0, 80.0, 50.0));
        let mut round = square(2.0, 78.0, 48.0);
        round.reverse();
        let inner = Loop2::polygon(&round);
        let plane = Plane::new(v(0.0, 0.0, 30.0), Vec3::X, Vec3::Y).expect("a plane");
        let (edge, other) = if outside {
            (outer, inner)
        } else {
            (inner, outer)
        };
        Rim { plane, edge, other }
    }

    #[test]
    fn a_lips_width_starts_at_the_chosen_edge_and_goes_into_the_rim() {
        let pick = v(1.2, 25.0, 30.0);
        let outer = rim(true).place(pick, 0.0).expect("a place");
        assert!(near(outer.at, v(0.0, 25.0, 30.0)), "{outer:?}");
        assert!(near(outer.into, Vec3::X), "{outer:?}");
        assert!((outer.wide - 2.0).abs() < 1e-9, "{outer:?}");
        let inner = rim(false).place(pick, 0.0).expect("a place");
        assert!(near(inner.at, v(2.0, 25.0, 30.0)), "{inner:?}");
        assert!(near(inner.into, -Vec3::X), "{inner:?}");
        // The outer edge runs down here, then along Y = 0; the inner one up, then along Y = 48.
        let beside = rim(true).place(pick, 10.0).expect("a place");
        assert!(near(beside.at, v(0.0, 15.0, 30.0)), "{beside:?}");
        let round = rim(true).place(pick, 35.0).expect("a place");
        assert!(near(round.at, v(10.0, 0.0, 30.0)), "{round:?}");
        assert!(near(round.into, Vec3::Y), "{round:?}");
        let inner = rim(false).place(pick, 33.0).expect("a place");
        assert!(near(inner.at, v(12.0, 48.0, 30.0)), "{inner:?}");
        // Twice round is the same place.
        let again = rim(true).place(pick, 10.0 + 520.0).expect("a place");
        assert!(near(again.at, beside.at), "{again:?}");
    }

    #[test]
    fn a_round_rim_has_its_places_on_its_circles() {
        let circle = |radius: f64, sweep: f64| Loop2 {
            segs: vec![Seg2::Arc {
                center: Vec2::ZERO,
                radius,
                start: 0.0,
                sweep: sweep * std::f64::consts::TAU,
            }],
        };
        let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).expect("a plane");
        let rim = Rim {
            plane,
            edge: circle(10.0, -1.0),
            other: circle(12.0, 1.0),
        };
        let place = rim.place(v(0.0, 11.0, 0.0), 0.0).expect("a place");
        assert!(near(place.at, v(0.0, 10.0, 0.0)), "{place:?}");
        assert!(near(place.into, Vec3::Y), "{place:?}");
        assert!((place.wide - 2.0).abs() < 1e-9, "{place:?}");
        let empty = Rim {
            edge: Loop2 { segs: Vec::new() },
            ..rim
        };
        assert_eq!(empty.place(Vec3::ZERO, 0.0), None);
    }
}
