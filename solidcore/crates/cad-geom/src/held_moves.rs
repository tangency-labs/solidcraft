//! Which movements of a rigid part a set of contacts holds, and which it leaves free.
//!
//! A rigid part can move six ways: three slides and three turns. A flat contact holds the slide
//! along its normal and the two turns that would lift it. A round fit holds the two slides square to
//! its axis and the two turns that would tilt it. Together contacts hold less than their sum where
//! two of them hold the same movement, which is why their order says what each one adds.
//!
//! Each held movement is a row of six numbers, a force and its moment about a fixed centre, with
//! the moment divided by the part's size so that both have one unit. The rows are kept orthonormal.
//! What no row pushes against is free.

use crate::affine::PARALLEL_ANGLE;
use crate::vector::{cross, dot, length, length_squared, scaled, unit};

/// Below this, what is left of a unit row belongs to the rows it was compared with: contacts that
/// differ by a hundredth of a degree hold the same movements.
const NOTHING_NEW: f64 = 4.0 * PARALLEL_ANGLE;

/// What a contact is, with its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Contact {
    /// Two flat faces.
    Flat {
        /// A point of the plane.
        point: [f64; 3],
        /// Its normal, of any length, either way.
        normal: [f64; 3],
    },
    /// A cylinder in a cylinder.
    Round {
        /// A point of the axis.
        point: [f64; 3],
        /// Its direction, of any length, either way.
        axis: [f64; 3],
    },
}

/// A turn that is free: about the line through `point` along `axis`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeTurn {
    /// The direction of the line, a unit vector.
    pub axis: [f64; 3],
    /// A point of the line.
    pub point: [f64; 3],
}

/// The movements left free, as unit directions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Free {
    /// The directions the part can slide in, square to each other.
    pub slides: Vec<[f64; 3]>,
    /// The lines it can turn about.
    pub turns: Vec<FreeTurn>,
}

/// The movements held so far.
#[derive(Clone, Debug)]
pub struct HeldMoves {
    centre: [f64; 3],
    size: f64,
    rows: Vec<[f64; 6]>,
}

/// `f` of each pair of coordinates.
fn each([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3], f: impl Fn(f64, f64) -> f64) -> [f64; 3] {
    [f(ax, bx), f(ay, by), f(az, bz)]
}

fn dot6(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// `row` without what `rows` (orthonormal) already have of it, at unit length: `None` where that is
/// nothing.
fn beyond(rows: &[[f64; 6]], mut row: [f64; 6]) -> Option<[f64; 6]> {
    let whole = dot6(&row, &row).sqrt();
    if !(whole.is_finite() && whole > 0.0) {
        return None;
    }
    // Twice, so that rounding in the first pass doesn't stay.
    for _ in 0..2 {
        for held in rows {
            let along = dot6(&row, held);
            row.iter_mut().zip(held).for_each(|(r, h)| *r -= along * h);
        }
    }
    let left = dot6(&row, &row).sqrt();
    (left > NOTHING_NEW * whole).then(|| row.map(|r| r / left))
}

fn joined([a, b, c]: [f64; 3], [d, e, f]: [f64; 3]) -> [f64; 6] {
    [a, b, c, d, e, f]
}

fn split(row: &[f64; 6]) -> ([f64; 3], [f64; 3]) {
    let [a, b, c, d, e, f] = *row;
    ([a, b, c], [d, e, f])
}

impl HeldMoves {
    /// Nothing held yet, for a part about `centre` and of `size` (its greatest extent). `None` for a
    /// size that isn't positive.
    #[must_use]
    pub fn new(centre: [f64; 3], size: f64) -> Option<HeldMoves> {
        let known = centre.iter().all(|c| c.is_finite()) && size.is_finite() && size > 0.0;
        known.then(|| HeldMoves {
            centre,
            size,
            rows: Vec::new(),
        })
    }

    /// Nothing held yet, for a part that `points` lie on: about their middle, and as large as they
    /// lie apart (1 where they don't). `None` without points or with one that isn't finite.
    #[must_use]
    pub fn about(points: &[[f64; 3]]) -> Option<HeldMoves> {
        let first = *points.first()?;
        let (mut lo, mut hi) = (first, first);
        for p in points {
            lo = each(lo, *p, f64::min);
            hi = each(hi, *p, f64::max);
        }
        let across = length(each(hi, lo, |h, l| h - l));
        let centre = each(lo, hi, f64::midpoint);
        points
            .iter()
            .flatten()
            .all(|c| c.is_finite())
            .then_some(())?;
        HeldMoves::new(centre, if across > 0.0 { across } else { 1.0 })
    }

    /// Adds `contact`: how many more of the six movements are held with it. 0 for one with no
    /// direction.
    pub fn add(&mut self, contact: &Contact) -> usize {
        let (point, way) = match *contact {
            Contact::Flat { point, normal } => (point, normal),
            Contact::Round { point, axis } => (point, axis),
        };
        let Some(way) = unit(way) else { return 0 };
        let [wx, wy, wz] = way.map(f64::abs);
        let smallest = if wx <= wy.min(wz) {
            [1.0, 0.0, 0.0]
        } else if wy <= wz {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let Some(across) = unit(cross(way, smallest)) else {
            return 0;
        };
        let other = cross(way, across);
        let force = |at: [f64; 3], push: [f64; 3]| {
            let arm = each(at, self.centre, |a, c| a - c);
            let [x, y, z] = scaled(cross(arm, push), 1.0 / self.size);
            joined(push, [x, y, z])
        };
        let turn = |about: [f64; 3]| joined([0.0; 3], about);
        let pushes = match contact {
            Contact::Flat { .. } => vec![force(point, way), turn(across), turn(other)],
            Contact::Round { .. } => vec![
                force(point, across),
                force(point, other),
                turn(across),
                turn(other),
            ],
        };
        let before = self.rows.len();
        for push in pushes {
            self.rows.extend(beyond(&self.rows, push));
        }
        self.rows.len() - before
    }

    /// How many of the six movements are held.
    #[must_use]
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// The movements still free: slides along the axes where they can be, and turns, each about its
    /// own line.
    #[must_use]
    pub fn free(&self) -> Free {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        // A slide is free when no push has a part along it: what the pushes' forces leave of space.
        let mut taken: Vec<[f64; 6]> = Vec::new();
        for (force, _) in self.rows.iter().map(split) {
            if length(force) > NOTHING_NEW {
                taken.extend(beyond(&taken, joined(force, [0.0; 3])));
            }
        }
        let mut slides: Vec<[f64; 6]> = Vec::new();
        for [x, y, z] in axes {
            if let Some(slide) = beyond(&taken, [x, y, z, 0.0, 0.0, 0.0]) {
                taken.push(slide);
                slides.push(slide);
            }
        }
        // What is left beside them turns the part.
        let mut known: Vec<[f64; 6]> = self.rows.iter().chain(&slides).copied().collect();
        let mut turns = Vec::new();
        for [x, y, z] in axes {
            if known.len() == 6 {
                break;
            }
            let Some(free) = beyond(&known, [0.0, 0.0, 0.0, x, y, z]) else {
                continue;
            };
            known.push(free);
            // The part's centre moves by `moved` while it turns by `about` over its size: the line
            // that stays is off the centre by the rest.
            let (moved, about) = split(&free);
            let Some(axis) = unit(about) else { continue };
            let off = scaled(cross(about, moved), self.size / length_squared(about));
            let point = each(self.centre, off, |c, o| c + o);
            turns.push(FreeTurn { axis, point });
        }
        Free {
            slides: slides.iter().map(|s| split(s).0).collect(),
            turns,
        }
    }
}

/// Whether two flat faces, each a point and a normal, are pieces of one level: parallel, facing the
/// same way, and no further than `off` apart.
#[must_use]
pub fn one_level(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3]), off: f64) -> bool {
    let (Some(up), Some(other)) = (unit(a.1), unit(b.1)) else {
        return false;
    };
    let apart = dot(each(b.0, a.0, |b, a| b - a), up).abs();
    dot(up, other) > 0.0 && length(cross(up, other)) <= PARALLEL_ANGLE && apart <= off
}

/// A piece of a cylinder along its axis: a point of the axis, its direction, and where the piece
/// starts and ends from that point.
pub type Stretch = ([f64; 3], [f64; 3], [f64; 2]);

/// Whether two pieces of one cylinder lie over the same length of its axis by more than `tol`, as
/// the halves of a slotted bore do and two seats on one shaft don't. The axes may point against
/// each other and start anywhere on their line.
#[must_use]
pub fn side_by_side(a: Stretch, b: Stretch, tol: f64) -> bool {
    let (Some(way), Some(other)) = (unit(a.1), unit(b.1)) else {
        return false;
    };
    let from = dot(each(b.0, a.0, |b, a| b - a), way);
    let turned = dot(way, other).signum();
    let ends = b.2.map(|t| from + turned * t);
    let (low, high) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
    high.min(a.2[0].max(a.2[1])) - low.max(a.2[0].min(a.2[1])) > tol
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_of_a_bore_are_side_by_side_and_seats_along_a_shaft_are_not() {
        let half = ([0.0, 0.0, 0.0], Z, [0.0, 10.0]);
        // The other half, its axis the other way round and from another point.
        let turned = ([0.0, 0.0, 12.0], [0.0, 0.0, -2.0], [2.0, 12.0]);
        assert!(side_by_side(half, turned, 1e-6) && side_by_side(turned, half, 1e-6));
        let seat = ([0.0, 0.0, 40.0], Z, [0.0, 10.0]);
        assert!(!side_by_side(half, seat, 1e-6));
        // End to end is not side by side, and a direction that is none says no.
        assert!(!side_by_side(half, ([0.0, 0.0, 10.0], Z, [0.0, 5.0]), 1e-6));
        assert!(!side_by_side(half, ([0.0; 3], [0.0; 3], [0.0, 10.0]), 1e-6));
    }

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn plate() -> HeldMoves {
        HeldMoves::new([40.0, 25.0, 5.0], 80.0).unwrap()
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    /// A plate on its bottom face, centred by one bore and kept from turning by a second one.
    #[test]
    fn a_plate_on_a_face_and_two_bores_is_held_three_two_one() {
        let mut held = plate();
        assert_eq!(
            held.add(&Contact::Flat {
                point: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, -1.0]
            }),
            3
        );
        assert_eq!(held.free().slides.len(), 2);
        assert_eq!(held.free().turns.len(), 1);
        assert_eq!(
            held.add(&Contact::Round {
                point: [20.0, 25.0, 7.0],
                axis: Z
            }),
            2
        );
        // Only the turn about the first bore's own axis is left.
        let free = held.free();
        assert!(free.slides.is_empty(), "{free:?}");
        let [turn] = free.turns.as_slice() else {
            panic!("{free:?}")
        };
        assert!(near(turn.axis, Z), "{turn:?}");
        assert!(
            (turn.point[0] - 20.0).abs() < 1e-9 && (turn.point[1] - 25.0).abs() < 1e-9,
            "{turn:?}"
        );
        assert_eq!(
            held.add(&Contact::Round {
                point: [60.0, 25.0, 0.0],
                axis: Z
            }),
            1
        );
        assert_eq!((held.count(), held.free()), (6, Free::default()));
        // Nothing is left for another one to hold.
        assert_eq!(
            held.add(&Contact::Round {
                point: [60.0, 5.0, 0.0],
                axis: Z
            }),
            0
        );
    }

    /// Three flat faces square to each other: 3, 2 and 1, in any order.
    #[test]
    fn three_square_faces_hold_three_two_one_in_any_order() {
        let faces =
            [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]].map(|normal| Contact::Flat {
                point: [0.0; 3],
                normal,
            });
        for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
            let mut held = plate();
            assert_eq!(order.map(|i| held.add(&faces[i])), [3, 2, 1], "{order:?}");
        }
        // A face opposite the first adds nothing.
        let mut held = plate();
        held.add(&faces[0]);
        assert_eq!(
            held.add(&Contact::Flat {
                point: [0.0, 0.0, 10.0],
                normal: [0.0, 0.0, -1.0]
            }),
            0
        );
    }

    /// Two bearing seats on one axis hold four movements together, no more than one. A shoulder
    /// square to it stops the slide, and the shaft still turns about its axis.
    #[test]
    fn a_shaft_in_two_bearings_still_slides_and_turns_until_a_shoulder_stops_it() {
        let x = [1.0, 0.0, 0.0];
        let mut held = HeldMoves::new([60.0, 0.0, 0.0], 120.0).unwrap();
        assert_eq!(
            held.add(&Contact::Round {
                point: [10.0, 0.0, 0.0],
                axis: x
            }),
            4
        );
        assert_eq!(
            held.add(&Contact::Round {
                point: [100.0, 0.0, 0.0],
                axis: [-1.0, 0.0, 0.0]
            }),
            0
        );
        let free = held.free();
        assert_eq!((free.slides.len(), free.turns.len()), (1, 1));
        assert!(near(free.slides[0], x), "{free:?}");
        assert_eq!(
            held.add(&Contact::Flat {
                point: [30.0, 0.0, 0.0],
                normal: x
            }),
            1
        );
        let free = held.free();
        assert!(
            free.slides.is_empty() && near(free.turns[0].axis, x),
            "{free:?}"
        );
        assert!(
            free.turns[0].point[1].abs() < 1e-9 && free.turns[0].point[2].abs() < 1e-9,
            "{free:?}"
        );
    }

    /// A leaning face holds what a square one does: the count doesn't depend on right angles.
    #[test]
    fn a_leaning_face_and_a_leaning_bore_count_as_square_ones() {
        let lean = [0.6, 0.0, 0.8];
        let mut held = plate();
        assert_eq!(
            held.add(&Contact::Flat {
                point: [3.0, 4.0, 5.0],
                normal: lean
            }),
            3
        );
        assert_eq!(
            held.add(&Contact::Round {
                point: [20.0, 10.0, 0.0],
                axis: lean
            }),
            2
        );
        assert!(near(held.free().turns[0].axis, lean), "{:?}", held.free());
        // A bore that leans to the face holds more: tilting is held both ways, and one slide more.
        let mut held = plate();
        held.add(&Contact::Flat {
            point: [0.0; 3],
            normal: Z,
        });
        assert_eq!(
            held.add(&Contact::Round {
                point: [20.0, 10.0, 0.0],
                axis: lean
            }),
            3
        );
    }

    #[test]
    fn hostile_numbers_hold_nothing() {
        for (centre, size) in [
            ([f64::NAN, 0.0, 0.0], 1.0),
            ([0.0; 3], 0.0),
            ([0.0; 3], f64::INFINITY),
        ] {
            assert!(HeldMoves::new(centre, size).is_none());
        }
        let mut held = plate();
        for bad in [[0.0; 3], [f64::NAN; 3], [f64::INFINITY, 0.0, 0.0]] {
            assert_eq!(
                held.add(&Contact::Flat {
                    point: [0.0; 3],
                    normal: bad
                }),
                0,
                "{bad:?}"
            );
            assert_eq!(
                held.add(&Contact::Round {
                    point: [0.0; 3],
                    axis: bad
                }),
                0,
                "{bad:?}"
            );
        }
        assert_eq!(plate().free().slides.len() + plate().free().turns.len(), 6);
    }

    #[test]
    fn a_part_is_as_large_as_its_points_lie_apart() {
        let part =
            HeldMoves::about(&[[0.0, 0.0, 0.0], [30.0, 40.0, 0.0], [10.0, 10.0, 0.0]]).unwrap();
        assert_eq!((part.centre, part.size), ([15.0, 20.0, 0.0], 50.0));
        assert_eq!(HeldMoves::about(&[[7.0; 3]]).unwrap().size, 1.0);
        assert!(HeldMoves::about(&[]).is_none() && HeldMoves::about(&[[f64::NAN; 3]]).is_none());
    }

    #[test]
    fn two_pads_on_one_level_are_one_support_and_a_step_is_not() {
        let top = ([0.0; 3], Z);
        assert!(one_level(top, ([50.0, 20.0, 0.0], [0.0, 0.0, 3.0]), 1e-6));
        for other in [
            ([50.0, 20.0, 1.0], Z),
            ([50.0, 20.0, 0.0], [0.0, 0.0, -1.0]),
            ([0.0; 3], [0.0, 1.0, 0.0]),
            ([0.0; 3], [0.0; 3]),
        ] {
            assert!(!one_level(top, other, 1e-6), "{other:?}");
        }
    }
}
