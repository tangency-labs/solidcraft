//! A box in the plane, the 2D [`crate::Aabb3`].

use serde::{Deserialize, Serialize};

use crate::prelude::*;
use cad_values::Vec2;

/// Axis-aligned box in the plane; [`Aabb2::EMPTY`] (low +∞, high −∞) holds nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aabb2 {
    /// The least corner.
    pub min: Vec2,
    /// The greatest corner.
    pub max: Vec2,
}

impl Default for Aabb2 {
    fn default() -> Self {
        Aabb2::EMPTY
    }
}

impl Aabb2 {
    /// The box that holds nothing.
    pub const EMPTY: Aabb2 = Aabb2 {
        min: Vec2::new(f64::INFINITY, f64::INFINITY),
        max: Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y)
    }
    /// Grow to hold `p`; a point that is not finite is skipped.
    pub fn add(&mut self, p: Vec2) {
        if p.is_finite() {
            self.min = Vec2::new(self.min.x.min(p.x), self.min.y.min(p.y));
            self.max = Vec2::new(self.max.x.max(p.x), self.max.y.max(p.y));
        }
    }
    /// The box that holds both.
    #[must_use]
    pub fn union(&self, o: &Aabb2) -> Aabb2 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb2 {
            min: Vec2::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: Vec2::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }
    /// Its middle; the origin for an empty box.
    pub fn center(&self) -> Vec2 {
        if self.is_empty() {
            Vec2::ZERO
        } else {
            (self.min + self.max) * 0.5
        }
    }
    /// Its sides, nothing for an empty box.
    pub fn size(&self) -> Vec2 {
        if self.is_empty() {
            Vec2::ZERO
        } else {
            self.max - self.min
        }
    }
    /// The length of its diagonal.
    pub fn diagonal(&self) -> f64 {
        self.size().len()
    }
    /// The box grown by `by` on every side; an empty box stays empty.
    #[must_use]
    pub fn inflated(&self, by: f64) -> Aabb2 {
        if self.is_empty() {
            return *self;
        }
        let d = Vec2::new(by, by);
        Aabb2 {
            min: self.min - d,
            max: self.max + d,
        }
    }
    /// Whether `p` lies in the box, its sides included (never in an empty box, never for NaN).
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.y >= self.min.y && p.x <= self.max.x && p.y <= self.max.y
    }
    /// The box both hold: empty when they do not meet.
    #[must_use]
    pub fn intersection(&self, o: &Aabb2) -> Aabb2 {
        Aabb2 {
            min: Vec2::new(self.min.x.max(o.min.x), self.min.y.max(o.min.y)),
            max: Vec2::new(self.max.x.min(o.max.x), self.max.y.min(o.max.y)),
        }
    }
    /// Whether the two boxes share a point (never when either is empty).
    pub fn meets(&self, o: &Aabb2) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
    }
    /// Whether the two boxes share some area, not only an edge or a corner (never when either is
    /// empty).
    pub fn overlaps(&self, o: &Aabb2) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }
    /// How far `p` is from the box: 0 on or in it; +∞ for an empty box or a point that is not
    /// finite.
    pub fn distance_to(&self, p: Vec2) -> f64 {
        if self.is_empty() || !p.is_finite() {
            return f64::INFINITY;
        }
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        Vec2::new(dx, dy).len()
    }

    /// The square of [`Aabb2::distance_to`], without its root.
    pub fn distance2_to(&self, p: Vec2) -> f64 {
        if self.is_empty() || !p.is_finite() {
            return f64::INFINITY;
        }
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        dx * dx + dy * dy
    }

    /// The box of `size` centred on `centre`, shrunk evenly (never grown) until it fits inside
    /// `limit`, as a picture is placed on a sheet. `None` unless `centre` is finite and `size`,
    /// `limit` and the box are finite and above zero on both axes.
    pub fn centred_within(centre: Vec2, size: Vec2, limit: Vec2) -> Option<Aabb2> {
        let positive = |v: Vec2| v.is_finite() && v.x > 0.0 && v.y > 0.0;
        if !centre.is_finite() || !positive(size) || !positive(limit) {
            return None;
        }
        let fit = (limit.x / size.x).min(limit.y / size.y).min(1.0);
        let half = size * (fit * 0.5);
        positive(half).then(|| Aabb2 {
            min: centre - half,
            max: centre + half,
        })
    }
    /// Where `p` sits in the box: (0, 0) at `min`, (1, 1) at `max`, each side taken as at least
    /// 1e-9 long so a flat box still divides.
    pub fn relative(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            (p.x - self.min.x) / (self.max.x - self.min.x).max(1e-9),
            (p.y - self.min.y) / (self.max.y - self.min.y).max(1e-9),
        )
    }
}

/// Where boxes stand when stacked along a slanted line through the origin: how far each is
/// shifted, so that the origin it is drawn about lies on the line, the first box where it is and
/// each next one `gap` clear of the one before it in y. The line leaves the origin the way `away`
/// points, upwards where that is level, and never flatter than 45 degrees, which would carry the
/// boxes far to the side. An empty box takes no room.
pub fn stacked(boxes: &[Aabb2], away: Vec2, gap: f64) -> Vec<Vec2> {
    let up = away.y >= 0.0;
    let lean = if away.x.abs() < away.y.abs() {
        away.x / away.y.abs()
    } else {
        1.0_f64.copysign(away.x)
    };
    let mut before: Option<(Aabb2, f64)> = None;
    let mut places = Vec::with_capacity(boxes.len());
    for b in boxes {
        let y = match before {
            None => 0.0,
            Some((_, y)) if b.is_empty() => y,
            Some((last, y)) if up => y + last.max.y - b.min.y + gap,
            Some((last, y)) => y + last.min.y - b.max.y - gap,
        };
        if !b.is_empty() {
            before = Some((*b, y));
        }
        places.push(Vec2::new(lean * y.abs(), y));
    }
    places
}

/// The box around the finite points (non-finite ones are skipped, as [`Aabb2::add`] does).
impl FromIterator<Vec2> for Aabb2 {
    fn from_iter<I: IntoIterator<Item = Vec2>>(points: I) -> Aabb2 {
        let mut b = Aabb2::EMPTY;
        b.extend(points);
        b
    }
}

impl Extend<Vec2> for Aabb2 {
    fn extend<I: IntoIterator<Item = Vec2>>(&mut self, points: I) {
        for p in points {
            self.add(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A point's distance from a box: 0 inside and on the sides, straight across beside a side,
    /// to the corner off a corner; +∞ from an empty box or for a point that is not finite.
    #[test]
    fn a_points_distance_from_a_box_is_to_its_nearest_point() {
        let b = Aabb2 {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(4.0, 2.0),
        };
        assert_eq!(b.distance_to(Vec2::new(1.0, 1.0)), 0.0, "inside");
        assert_eq!(b.distance_to(Vec2::new(4.0, 2.0)), 0.0, "on a corner");
        assert_eq!(b.distance_to(Vec2::new(6.0, 1.0)), 2.0, "beside a side");
        assert_eq!(
            b.distance_to(Vec2::new(-1.0, 1.0)),
            1.0,
            "beside the other side"
        );
        assert_eq!(b.distance_to(Vec2::new(7.0, 6.0)), 5.0, "off a corner");
        assert_eq!(Aabb2::EMPTY.distance_to(Vec2::ZERO), f64::INFINITY);
        let inverted = Aabb2 {
            min: Vec2::new(1.0, 0.0),
            max: Vec2::new(0.0, 1.0),
        };
        assert_eq!(
            inverted.distance_to(Vec2::new(0.5, 0.5)),
            f64::INFINITY,
            "a box with its corners crossed holds nothing"
        );
        assert_eq!(b.distance_to(Vec2::new(f64::NAN, 0.0)), f64::INFINITY);
        assert_eq!(b.distance_to(Vec2::new(f64::INFINITY, 0.0)), f64::INFINITY);
    }

    /// Boxes from 1 below their line to 2 above it, 0.5 apart: 2 + 1 + 0.5 = 3.5 from one to the
    /// next, up or down, on a line no flatter than 45 degrees.
    #[test]
    fn stacked_boxes_stand_clear_of_each_other_along_a_slanted_line() {
        let b = Aabb2 {
            min: Vec2::new(0.0, -1.0),
            max: Vec2::new(5.0, 2.0),
        };
        for (away, second, third) in [
            ([1.0, 2.0], [1.75, 3.5], [3.5, 7.0]),
            ([-9.0, 1.0], [-3.5, 3.5], [-7.0, 7.0]),
            ([0.0, -1.0], [0.0, -3.5], [0.0, -7.0]),
            ([0.0, 0.0], [3.5, 3.5], [7.0, 7.0]),
        ] {
            let got = stacked(&[b, b, b], away.into(), 0.5);
            assert_eq!(
                got,
                [Vec2::ZERO, second.into(), third.into()],
                "away {away:?}"
            );
        }
        let got = stacked(&[b, Aabb2::EMPTY, b], Vec2::new(0.0, 1.0), 0.5);
        assert_eq!(got, [Vec2::ZERO, Vec2::ZERO, Vec2::new(0.0, 3.5)]);
    }

    #[test]
    fn a_box_from_points_holds_them_and_grows() {
        let b: Aabb2 = [
            Vec2::new(1.0, 2.0),
            Vec2::new(-1.0, 0.0),
            Vec2::new(f64::INFINITY, 0.0),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            (b.min, b.max),
            (Vec2::new(-1.0, 0.0), Vec2::new(1.0, 2.0)),
            "the infinite point is skipped"
        );
        assert!(
            b.contains(Vec2::new(0.0, 1.0))
                && !b.contains(Vec2::new(0.0, 3.0))
                && !b.contains(Vec2::new(f64::NAN, 1.0))
        );
        assert!(b.inflated(1.0).contains(Vec2::new(0.0, 3.0)));
        assert!(Aabb2::EMPTY.inflated(1e9).is_empty() && !Aabb2::EMPTY.contains(Vec2::ZERO));
        let far = Aabb2 {
            min: Vec2::new(2.0, 0.0),
            max: Vec2::new(3.0, 1.0),
        };
        assert!(!b.meets(&far) && b.inflated(1.0).meets(&far) && !b.meets(&Aabb2::EMPTY));
        let beside = Aabb2 {
            min: Vec2::new(1.0, 0.0),
            max: Vec2::new(2.0, 2.0),
        };
        assert!(
            b.meets(&beside) && !b.overlaps(&beside),
            "an edge shared is no overlap"
        );
        assert!(
            b.inflated(0.5).overlaps(&beside)
                && !b.overlaps(&Aabb2::EMPTY)
                && !Aabb2::EMPTY.overlaps(&b)
        );
        assert_eq!(b.union(&far).max, Vec2::new(3.0, 2.0));
        assert_eq!(b.relative(Vec2::new(0.0, 1.0)), Vec2::new(0.5, 0.5));
    }

    #[test]
    fn a_centred_box_shrinks_evenly_to_fit_and_never_grows() {
        let at = Vec2::new(10.0, 20.0);
        let small = Aabb2::centred_within(at, Vec2::new(4.0, 2.0), Vec2::new(100.0, 100.0));
        assert_eq!(
            small.map(|b| (b.min, b.max)),
            Some((Vec2::new(8.0, 19.0), Vec2::new(12.0, 21.0))),
            "a box that fits keeps its size"
        );
        let wide = Aabb2::centred_within(at, Vec2::new(400.0, 100.0), Vec2::new(200.0, 200.0));
        assert_eq!(
            wide.map(|b| (b.min, b.max)),
            Some((Vec2::new(-90.0, -5.0), Vec2::new(110.0, 45.0))),
            "the tighter side sets one scale for both"
        );
        for (size, limit) in [
            (Vec2::ZERO, Vec2::new(1.0, 1.0)),
            (Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)),
            (Vec2::new(f64::NAN, 1.0), Vec2::new(1.0, 1.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(f64::INFINITY, 1.0)),
            (Vec2::new(f64::MAX, 1.0), Vec2::new(f64::MIN_POSITIVE, 1.0)),
        ] {
            assert_eq!(
                Aabb2::centred_within(at, size, limit),
                None,
                "{size:?} in {limit:?}"
            );
        }
        assert_eq!(
            Aabb2::centred_within(
                Vec2::new(f64::NAN, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 1.0)
            ),
            None
        );
    }
}
