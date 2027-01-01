//! Cables as centrelines with a radius: how long one is along its straights and rounded corners
//! ([`laid_length`]), and where two that leave one split part ([`junction_box`]) and come near
//! each other again ([`departure`]).

use cad_values::Vec3;

use crate::Aabb3;
use crate::polyline::{polyline_fraction_at, polyline_point_at};
use crate::vec_geom::Vec3Geom;

/// How far along each cable from a split, in sums of the two radii, the cables may still touch
/// and be one junction: a branch leaving at about 7° or more parts from its trunk within this.
/// Past the touching, cables that part more slowly than one in this many run beside each other.
const JUNCTION_LENGTH: f64 = 8.0;

/// The steps a cable is walked in, in sums of the two radii.
const JUNCTION_STEP: f64 = 0.125;

/// The most steps a cable is walked in; a longer one is walked in longer steps.
const MOST_STEPS: f64 = 20_000.0;

/// One piece of a cable's path: a point it runs straight to, or a rounded corner it runs straight
/// to the start of and leaves at the end of.
#[derive(Clone, Copy, Debug)]
pub enum Laid {
    /// Runs straight to this point.
    Point(Vec3),
    /// Runs straight to `from`, then `length` round the corner to `to`.
    Corner {
        /// Where the corner starts.
        from: Vec3,
        /// Where it ends.
        to: Vec3,
        /// Its own length.
        length: f64,
    },
}

/// The length of a path through `pieces` in order, from the first one's start.
#[must_use]
pub fn laid_length(pieces: impl IntoIterator<Item = Laid>) -> f64 {
    let (mut length, mut at) = (0.0, None);
    for piece in pieces {
        let (from, to, turned) = match piece {
            Laid::Point(p) => (p, p, 0.0),
            Laid::Corner { from, to, length } => (from, to, length),
        };
        length += at.map_or(0.0, |p: Vec3| from.dist(p)) + turned;
        at = Some(to);
    }
    length
}

/// The radius of the round cable that holds a flat one `width` by `thickness`, however it is
/// turned about its centreline.
#[must_use]
pub fn ribbon_radius(width: f64, thickness: f64) -> f64 {
    0.5 * crate::vector::length([width, thickness, 0.0])
}

/// The box that holds all of the overlap two round cables along `a` and `b` (centrelines, with
/// radii `ra` and `rb`) have where they part at `split`: along each, the unbroken stretch through
/// the split that lies within both radii of the other cable, widened by the cable's own radius.
/// An overlap that reaches past it is the two meeting again somewhere else.
///
/// `None` where they do not touch at the split, or do not part there: they still touch eight sums
/// of their radii along, or up to an end of one more than twice both radii away (a branch laid
/// back inside its trunk).
#[must_use]
pub fn junction_box(a: &[Vec3], b: &[Vec3], ra: f64, rb: f64, split: Vec3) -> Option<Aabb3> {
    let apart = ra + rb;
    if !(ra >= 0.0 && rb >= 0.0 && apart > 0.0 && apart.is_finite())
        || a.iter().chain(b).any(|p| !p.is_finite())
    {
        return None;
    }
    let along_a = parting_stretch(a, b, apart, split)?.inflated(ra);
    let along_b = parting_stretch(b, a, apart, split)?.inflated(rb);
    Some(Aabb3 {
        min: along_a.min.max(along_b.min),
        max: along_a.max.min(along_b.max),
    })
}

/// A centreline walked by length from the point on it nearest a split.
struct Walk<'a> {
    line: &'a [Vec3],
    other: &'a [Vec3],
    total: f64,
    start: f64,
}

impl<'a> Walk<'a> {
    fn new(line: &'a [Vec3], other: &'a [Vec3], split: Vec3) -> Option<Self> {
        let total = laid_length(line.iter().map(|&p| Laid::Point(p)));
        let start = polyline_fraction_at(line, split)? * total;
        Some(Self {
            line,
            other,
            total,
            start,
        })
    }

    /// The two ways along the line from the split, each with the length there is that way.
    fn ways(&self) -> [(f64, f64); 2] {
        [(-1.0, self.start), (1.0, self.total - self.start)]
    }

    /// The point `along` the line, and how far it lies from the other line.
    fn at(&self, along: f64) -> Option<(Vec3, f64)> {
        let p = polyline_point_at(self.line, along / self.total)?;
        let near = polyline_point_at(self.other, polyline_fraction_at(self.other, p)?)?;
        Some((p, p.dist(near)))
    }
}

/// The bounds of the stretch of `line` through `split` that lies within `apart` of `other`
/// ([`junction_box`]), out to the first step past it.
fn parting_stretch(line: &[Vec3], other: &[Vec3], apart: f64, split: Vec3) -> Option<Aabb3> {
    let walk = Walk::new(line, other, split)?;
    let (first, off) = walk.at(walk.start)?;
    if off > apart {
        return None;
    }
    let (mut min, mut max) = (first, first);
    let steps = (JUNCTION_LENGTH / JUNCTION_STEP) as usize;
    for (way, room) in walk.ways() {
        let mut parted = false;
        for k in 1..=steps {
            let step = k as f64 * JUNCTION_STEP * apart;
            let (p, off) = walk.at(walk.start + way * step.min(room))?;
            (min, max) = (min.min(p), max.max(p));
            if off > apart {
                parted = true;
                break;
            }
            if step >= room {
                parted = room <= 2.0 * apart;
                break;
            }
        }
        if !parted {
            return None;
        }
    }
    Some(Aabb3 { min, max })
}

/// How a cable leaves another at the split they share ([`departure`]).
#[derive(Clone, Debug)]
pub struct Departure {
    /// Holds all of the cable, its radius included, on its way from the split out to where it is
    /// clear of the other.
    pub leaving: Aabb3,
    /// The points of its centreline past there that may be nearer the other cable than the gap:
    /// where the two come near each other again, or run beside each other without parting.
    pub again: Vec<Vec3>,
    /// The length along the centreline from one of those points to the next.
    pub step: f64,
}

/// How the cable along `line` of radius `radius` leaves the one along `other` of radius
/// `other_radius` at `split`, until their surfaces are `gap` apart. Every point where they are
/// nearer than that is in `leaving` or in `again`, which may also hold a few that are not: the
/// cables' ends are taken as round, and `slack` more is allowed for the lines' own error.
///
/// `None` for lines and sizes that measure nothing.
#[must_use]
pub fn departure(
    line: &[Vec3],
    other: &[Vec3],
    (radius, other_radius): (f64, f64),
    (gap, slack): (f64, f64),
    split: Vec3,
) -> Option<Departure> {
    let touching = radius + other_radius + slack;
    let sizes = [radius, other_radius, gap, slack];
    if sizes.iter().any(|v| !(v.is_finite() && *v >= 0.0))
        || touching <= 0.0
        || line.iter().chain(other).any(|p| !p.is_finite())
    {
        return None;
    }
    let walk = Walk::new(line, other, split)?;
    let step = (JUNCTION_STEP * touching).max(walk.total / MOST_STEPS);
    // The nearest point may lie between two steps, half of one from either.
    let reach = touching + gap + 0.5 * step;
    let (first, off) = walk.at(walk.start)?;
    let (mut min, mut max) = (first, first);
    let mut again = Vec::new();
    for (way, room) in walk.ways() {
        let (mut leaving, mut before) = (true, off);
        for k in 1..=(room / step).ceil() as usize {
            let (p, off) = walk.at(walk.start + way * (k as f64 * step).min(room))?;
            let went = step.min(room - (k - 1) as f64 * step);
            if leaving {
                (min, max) = (min.min(p), max.max(p));
                let parting =
                    off <= touching || off - before + 1e-9 * reach >= went / JUNCTION_LENGTH;
                leaving = off <= reach && parting;
                if off <= reach && !parting {
                    again.push(p);
                }
            } else if off <= reach {
                again.push(p);
            }
            before = off;
        }
    }
    Some(Departure {
        leaving: Aabb3 { min, max }.inflated(radius + slack),
        step,
        again,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    const SPLIT: Vec3 = Vec3::new(50.0, 0.0, 0.0);
    const TRUNK: [Vec3; 2] = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0)];

    fn leaving(deg: f64) -> [Vec3; 2] {
        let a = deg.to_radians();
        [
            SPLIT,
            SPLIT + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * 80.0,
        ]
    }

    #[test]
    fn a_path_runs_through_its_points_and_round_its_corners() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let straight = [at(0.0, 0.0), at(30.0, 40.0), at(30.0, 100.0)].map(Laid::Point);
        assert_eq!(laid_length(straight), 110.0);
        let corner = Laid::Corner {
            from: at(10.0, 0.0),
            to: at(15.0, 5.0),
            length: 7.5,
        };
        assert_eq!(
            laid_length([
                Laid::Point(at(0.0, 0.0)),
                corner,
                Laid::Point(at(15.0, 25.0))
            ]),
            37.5
        );
        assert_eq!(laid_length([]), 0.0);
        assert_eq!(ribbon_radius(8.0, 6.0), 5.0);
    }

    /// A junction's box holds the overlap at the split and no more, whatever the angle and the
    /// two sizes; cables that do not part at the split have none.
    #[test]
    fn a_junction_box_holds_the_split_and_ends_where_the_cables_part() {
        // Square to a 4 mm trunk, a 2 mm branch: 3 mm of touching along each, within a step.
        let Aabb3 { min, max } = junction_box(&TRUNK, &leaving(90.0), 2.0, 1.0, SPLIT).unwrap();
        assert!(
            max.y >= 2.0 && max.y <= 2.0 + 1e-9,
            "the branch leaves the trunk's side: {max:?}"
        );
        assert!(
            min.x <= 49.0 && min.x >= 49.0 - 1e-9 && max.x <= 51.0 + 1e-9,
            "{min:?} {max:?}"
        );
        // At 20 degrees they part 3 / sin(20) = 8.8 mm along, further than either is wide.
        let max = junction_box(&TRUNK, &leaving(20.0), 2.0, 1.0, SPLIT)
            .unwrap()
            .max;
        assert!(max.x > 50.0 + 8.7 && max.x < 50.0 + 12.0, "{max:?}");
        // Two branches leaving one split are a junction as well.
        assert!(junction_box(&leaving(90.0), &leaving(45.0), 1.0, 1.0, SPLIT).is_some());
        // Laid along the trunk or back inside it, never touching it there, or of no size: none.
        assert!(junction_box(&TRUNK, &leaving(3.0), 2.0, 1.0, SPLIT).is_none());
        for x in [30.0, 40.0] {
            assert!(
                junction_box(&TRUNK, &[SPLIT, Vec3::new(x, 0.0, 0.0)], 2.0, 1.0, SPLIT).is_none()
            );
        }
        let off = [Vec3::new(50.0, 9.0, 0.0), Vec3::new(50.0, 80.0, 0.0)];
        assert!(junction_box(&TRUNK, &off, 2.0, 1.0, SPLIT).is_none());
        assert!(junction_box(&TRUNK, &leaving(90.0), 0.0, 0.0, SPLIT).is_none());
        // A branch that comes back through the trunk: the box stays at the split.
        let back = [
            SPLIT,
            Vec3::new(50.0, 30.0, 0.0),
            Vec3::new(80.0, 30.0, 0.0),
            Vec3::new(80.0, -30.0, 0.0),
        ];
        let max = junction_box(&TRUNK, &back, 2.0, 1.0, SPLIT).unwrap().max;
        assert!(max.x < 60.0, "{max:?}");
    }

    /// Past the split, a cable is only near the other again where it turns back to it or runs
    /// beside it: leaving it, at any angle and for any gap, is not coming near it.
    #[test]
    fn a_departing_cable_is_near_again_only_where_it_comes_back() {
        let of = |line: &[Vec3], other: &[Vec3], gap: f64| {
            departure(line, other, (2.0, 2.0), (gap, 0.0), SPLIT).unwrap()
        };
        for deg in [10.0, 45.0, 90.0, 170.0] {
            for gap in [0.5, 2.0, 40.0] {
                let branch = leaving(deg);
                assert!(
                    of(&branch, &TRUNK, gap).again.is_empty(),
                    "{deg} degrees, {gap} mm"
                );
                assert!(
                    of(&TRUNK, &branch, gap).again.is_empty(),
                    "{deg} degrees, {gap} mm"
                );
            }
        }
        // Up, along the trunk 30 mm off it, and back down to 5 mm: 1 mm between round surfaces.
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let back = [SPLIT, at(50.0, 30.0), at(20.0, 30.0), at(20.0, 5.0)];
        let found = of(&back, &TRUNK, 2.0);
        assert!(
            !found.again.is_empty() && found.again.iter().all(|p| p.x == 20.0 && p.y <= 6.5),
            "{found:?}"
        );
        assert!(
            found.leaving.max.y < 10.0 && found.leaving.min.x == 48.0,
            "{found:?}"
        );
        assert!(
            of(&back, &TRUNK, 0.5).again.is_empty(),
            "nearer than 0.5 mm nowhere"
        );
        // The run beside the trunk is near it as well, once 26 mm between them is too little.
        let beside = of(&back, &TRUNK, 30.0).again;
        assert!(
            beside.iter().any(|p| p.x < 40.0 && p.y > 29.0),
            "{beside:?}"
        );
        // Nothing to measure.
        assert!(departure(&TRUNK, &back, (0.0, 0.0), (1.0, 0.0), SPLIT).is_none());
        assert!(departure(&TRUNK, &back, (2.0, 2.0), (f64::NAN, 0.0), SPLIT).is_none());
        assert!(departure(&TRUNK[..1], &back, (2.0, 2.0), (1.0, 0.0), SPLIT).is_none());
    }
}
