//! A box in the plane that grows round points.

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom;

/// A box in the plane, grown round finite points; empty (its least corner above its greatest)
/// until it holds one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    /// The least corner.
    pub min: Vec2,
    /// The greatest corner.
    pub max: Vec2,
}

impl Box2 {
    /// The box that holds nothing.
    pub const EMPTY: Box2 = Box2 {
        min: Vec2::new(f64::INFINITY, f64::INFINITY),
        max: Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    /// Whether it holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y)
    }

    /// Grown to hold `p`; a point that is not finite is left out.
    pub fn add(&mut self, p: Vec2) {
        if p.is_finite() {
            self.min = Vec2::new(self.min.x.min(p.x), self.min.y.min(p.y));
            self.max = Vec2::new(self.max.x.max(p.x), self.max.y.max(p.y));
        }
    }

    /// The box that holds both.
    #[must_use]
    pub fn union(&self, o: &Box2) -> Box2 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Box2 {
            min: Vec2::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: Vec2::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }

    /// Its sides, nothing for an empty box.
    #[must_use]
    pub fn size(&self) -> Vec2 {
        if self.is_empty() {
            Vec2::ZERO
        } else {
            self.max - self.min
        }
    }

    /// The length of its diagonal.
    #[must_use]
    pub fn diagonal(&self) -> f64 {
        self.size().len()
    }

    /// Grown by `by` every way; an empty box stays empty.
    #[must_use]
    pub fn inflated(&self, by: f64) -> Box2 {
        if self.is_empty() {
            return *self;
        }
        let d = Vec2::new(by, by);
        Box2 {
            min: self.min - d,
            max: self.max + d,
        }
    }

    /// Whether the two boxes share a point.
    #[must_use]
    pub fn meets(&self, o: &Box2) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
    }
}

impl FromIterator<Vec2> for Box2 {
    fn from_iter<I: IntoIterator<Item = Vec2>>(points: I) -> Box2 {
        let mut b = Box2::EMPTY;
        for p in points {
            b.add(p);
        }
        b
    }
}
