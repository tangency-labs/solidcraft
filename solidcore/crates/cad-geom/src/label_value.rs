//! Where a dimension's value can stand on its plane, alone or with boxes stacked with it (a tolerance frame, a
//! datum): in levels beyond a part for a length, further and further out along a direction for an angle or an arc.
//! Which of these places is taken is [`crate::label_layout`]'s choice.
//!
//! Boxes keep their size where they are drawn, so there are two units here: the boxes' own, and the plane's.

use cad_values::{Plane, Vec2, Vec3};

use crate::plane_geom::PlaneGeom as _;
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};
use crate::Aabb2;

/// On which side of a box others are stacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Down from it, left edges in line.
    Below,
    /// Up from it, left edges in line.
    Above,
    /// Beside it, from its upper edge down.
    Right,
    /// Beside it on the other side, from its upper edge down.
    Left,
}

/// Boxes of these `sizes` stacked on `side` of `first`, `gap` apart, in their order away from it or down its side.
pub fn stacked(first: &Aabb2, sizes: &[Vec2], side: Side, gap: f64) -> Vec<Aabb2> {
    let mut y = match side {
        Side::Below => first.min.y - gap,
        Side::Above => first.max.y + gap,
        Side::Right | Side::Left => first.max.y,
    };
    let mut boxes = Vec::new();
    for size in sizes {
        let x = match side {
            Side::Below | Side::Above => first.min.x,
            Side::Right => first.max.x + gap,
            Side::Left => first.min.x - gap - size.x,
        };
        let low = if side == Side::Above { y } else { y - size.y };
        let min = Vec2::new(x, low);
        boxes.push(Aabb2 {
            min,
            max: min + *size,
        });
        y = if side == Side::Above {
            low + size.y + gap
        } else {
            low - gap
        };
    }
    boxes
}

/// The stack `boxes` with every right edge in line with the first box's, for a stack whose right side is the one
/// towards the part.
pub fn right_aligned(boxes: &[Aabb2]) -> Vec<Aabb2> {
    let edge = boxes.first().map_or(0.0, |b| b.max.x);
    boxes
        .iter()
        .map(|b| {
            let by = Vec2::new(edge - b.max.x, 0.0);
            Aabb2 {
                min: b.min + by,
                max: b.max + by,
            }
        })
        .collect()
}

/// The box around all of `boxes`.
pub fn enclosing(boxes: &[Aabb2]) -> Aabb2 {
    boxes
        .iter()
        .flat_map(|b| [b.min, b.max])
        .fold(Aabb2::EMPTY, |mut all, p| {
            all.add(p);
            all
        })
}

/// How far `b` goes from `from` along the unit vector `n`; nothing for an empty box.
fn extent(b: &Aabb2, from: Vec2, n: Vec2) -> f64 {
    if b.is_empty() {
        return 0.0;
    }
    let far = Vec2::new(
        if n.x < 0.0 { b.min.x } else { b.max.x },
        if n.y < 0.0 { b.min.y } else { b.max.y },
    );
    (far - from).dot(n)
}

/// One place a value can have: the value's own on the plane, and how far that is from the best one, in the boxes'
/// unit. The boxes are laid around the value's place.
#[derive(Clone, Debug, PartialEq)]
pub struct ValuePlace {
    /// The middle of the value, on the plane.
    pub at: Vec2,
    /// The value's box and those stacked with it, with the value's middle at the origin.
    pub boxes: Vec<Aabb2>,
    /// The distance from the best place.
    pub reach: f64,
}

/// A value and what is stacked with it, and what it keeps clear of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value<'a> {
    /// The value's size.
    pub size: Vec2,
    /// The sizes of what is stacked with it.
    pub rest: &'a [Vec2],
    /// Between the boxes of the stack.
    pub stack_gap: f64,
    /// Between two stacks.
    pub gap: f64,
    /// From the end of a length to a value that stands past it.
    pub past_end: f64,
    /// The part's box on the plane, in the plane's unit.
    pub part: Aabb2,
    /// How many of the plane's units one of the boxes' is.
    pub per: f64,
    /// How many levels out it can stand.
    pub levels: usize,
}

impl Value<'_> {
    /// The value's box about the origin, then those stacked on `side` of it.
    pub fn boxes(&self, side: Side) -> Vec<Aabb2> {
        let value = Aabb2 {
            min: self.size * -0.5,
            max: self.size * 0.5,
        };
        let mut boxes = vec![value];
        boxes.extend(stacked(&value, self.rest, side, self.stack_gap));
        boxes
    }

    /// The places for a length from `from` to `to`, measured along the unit vector `dir`: its line in levels beyond
    /// the part on either side, the value in the middle of the line, off the middle, or past an end.
    pub fn beside_length(&self, [from, to]: [Vec2; 2], dir: Vec2) -> Vec<ValuePlace> {
        let (mid, length) = ((from + to) * 0.5, (to - from).dot(dir).abs());
        let mut out = Vec::new();
        for n in [dir.perp(), -dir.perp()] {
            // Under the value where its line runs level, else on the side away from the part: its line runs up
            // and down through the value.
            let side = if dir.x.abs() >= dir.y.abs() {
                Side::Below
            } else if n.x >= 0.0 {
                Side::Right
            } else {
                Side::Left
            };
            let boxes = self.boxes(side);
            let whole = enclosing(&boxes);
            let reaches = |n: Vec2| extent(&whole, Vec2::ZERO, n);
            let thick = reaches(n) + reaches(-n) + self.gap;
            let first =
                extent(&self.part, mid, n).max(0.0) + (2.0 * self.gap + reaches(-n)) * self.per;
            let past = length * 0.5 + (self.past_end + self.gap) * self.per;
            let ends = [
                past + reaches(-dir) * self.per,
                -(past + reaches(dir) * self.per),
            ];
            let along = [0.0, length * 0.25, -length * 0.25, ends[0], ends[1]];
            for level in 0..self.levels {
                // Half a level more is offered too: a row of plain values is lower than one of stacks.
                for half in [0.0, 0.5] {
                    let across = first + (level as f64 + half) * thick * self.per;
                    out.extend(along.iter().map(|a| ValuePlace {
                        at: mid + n * across + dir * *a,
                        boxes: boxes.clone(),
                        reach: (across + a.abs()) / self.per,
                    }));
                }
            }
        }
        out
    }

    /// The places out from `from` at `angle` (radians): from `near` on, and from beyond the part on.
    pub fn along_direction(&self, from: Vec2, angle: f64, near: f64) -> Vec<ValuePlace> {
        let n = Vec2::from_angle(angle);
        let boxes = self.boxes(if n.y < 0.0 { Side::Below } else { Side::Above });
        let whole = enclosing(&boxes);
        let reaches = |n: Vec2| extent(&whole, Vec2::ZERO, n);
        let step = (reaches(n) + reaches(-n) + self.gap) * self.per;
        let past = extent(&self.part, from, n).max(0.0) + (2.0 * self.gap + reaches(-n)) * self.per;
        let mut out = Vec::new();
        for level in 0..self.levels {
            for start in [near, past.max(near)] {
                let far = start + step * level as f64;
                out.push(ValuePlace {
                    at: from + n * far,
                    boxes: boxes.clone(),
                    reach: (far - near) / self.per,
                });
            }
        }
        out
    }
}

/// How large a part whose box is `part` is drawn in a window of size `window` that `sizes` are laid out in too, as
/// the boxes' unit to one of the part's: fitted to `share` of the window, and smaller the more of the window the
/// boxes fill when they can be packed to `packed` of it, down to a third. The widest box finds room on either side
/// of the part, as far as that leaves the part a quarter of the window's width.
pub fn fitted_scale(
    part: Vec2,
    window: Vec2,
    share: f64,
    sizes: impl Iterator<Item = Vec2>,
    gap: f64,
    packed: f64,
) -> f64 {
    let fitted = share * (window.y / part.y.max(1e-3)).min(window.x / part.x.max(1e-3));
    let (filled, widest) = sizes.fold((0.0, None), |(filled, widest), size| {
        let area = (size.x + gap) * (size.y + gap);
        (filled + area, Some(size.x.max(widest.unwrap_or(0.0))))
    });
    let beside = widest.map_or(0.0, |wide: f64| wide + 4.0 * gap);
    let between = (window.x - 2.0 * beside).max(window.x * 0.25) / part.x.max(1e-3);
    let left = (1.0 - filled / (window.x * window.y * packed))
        .max(1.0 / 9.0)
        .sqrt();
    (fitted * left).min(between).clamp(1e-6, 1e6)
}

/// The scale to draw a part at instead of `scale`, so that what is laid out around it goes into `window` too:
/// `whole` is the size of all of it at `scale`. The boxes keep their size, so it is the part that gives way, to no
/// less than `least` of `scale` at a time. `None` when all of it goes in, or when a smaller part doesn't help.
pub fn smaller_scale(part: Vec2, whole: Vec2, window: Vec2, scale: f64, least: f64) -> Option<f64> {
    let to_fit = |part: f64, whole: f64, window: f64| {
        let boxes = whole - part * scale;
        (whole > window && part > 0.0).then(|| ((window - boxes) / part).max(scale * least))
    };
    let (across, up) = (
        to_fit(part.x, whole.x, window.x),
        to_fit(part.y, whole.y, window.y),
    );
    let smaller = across
        .unwrap_or(f64::INFINITY)
        .min(up.unwrap_or(f64::INFINITY));
    (smaller < scale).then_some(smaller)
}

/// The sine of the angle between the unit vector `along` and `plane`: 0 when the plane is seen from its edge.
pub fn sine_to_plane(plane: &Plane, along: Vec3) -> f64 {
    along.dot(plane.normal()).abs()
}

/// Where the line through `from` along `along` meets `plane`, on the plane; `None` when it runs along it.
pub fn line_on_plane(plane: &Plane, from: Vec3, along: Vec3) -> Option<Vec2> {
    let across = along.dot(plane.normal());
    let t = (plane.origin - from).dot(plane.normal()) / across;
    let at = plane.to_local(from + along * t);
    (across.abs() > 1e-9 && at.is_finite()).then_some(at)
}

#[cfg(test)]
#[path = "label_value_tests.rs"]
mod tests;
