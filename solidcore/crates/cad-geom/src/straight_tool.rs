//! A tool that goes straight down an axis and back out the same way (a drill, a tap, a driver):
//! which levels each of its sections passes, and how deep the tip is when a section first meets
//! something. Levels are measured up the axis from where the hole starts, towards the tool; the
//! tip's depth is measured down from there, so it is negative while the tip is still above.

use crate::det;

/// One round section of a tool about its axis: what stands between `from` and `to`, both measured
/// up from the tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// The section's end nearer the tip.
    pub from: f64,
    /// Its other end.
    pub to: f64,
    /// Its radius.
    pub radius: f64,
}

/// The tip's way: its depth where it starts and at its deepest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travel {
    /// The tip's depth where the travel starts (negative: above the hole).
    pub start: f64,
    /// Its depth at the deepest.
    pub end: f64,
}

/// A part of the tool's way in, by where its tip is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The tip is above where the hole starts.
    Approach,
    /// The tip is in the hole.
    Feed,
}

impl Travel {
    /// The travel with the tip at `depth` or deeper; none where it never gets there.
    #[must_use]
    pub fn from_depth(self, depth: f64) -> Option<Travel> {
        let start = self.start.max(depth);
        (start < self.end).then_some(Travel { start, ..self })
    }

    /// Which part of the way the tip is on at `depth`.
    #[must_use]
    pub fn phase_at(depth: f64) -> Phase {
        if depth < 0.0 {
            Phase::Approach
        } else {
            Phase::Feed
        }
    }
}

impl Section {
    /// The levels the section passes over `travel`, `[low, high]`.
    #[must_use]
    pub fn passes(self, travel: Travel) -> [f64; 2] {
        [self.from - travel.end, self.to - travel.start]
    }

    /// How deep the tip is when the section's lower end reaches `level`, the highest level at
    /// which something stands in the way it passes. Where the section is in it from the start,
    /// that is the start.
    #[must_use]
    pub fn meets_at(self, travel: Travel, level: f64) -> f64 {
        (self.from - level).min(travel.end).max(travel.start)
    }
}

/// How far a drill point of `angle` degrees (the angle its two sides make) is ahead of the full
/// `diameter`: none for an angle that makes no point.
#[must_use]
pub fn point_length(diameter: f64, angle: f64) -> Option<f64> {
    if !(diameter > 0.0 && diameter.is_finite() && angle > 0.0 && angle < 180.0) {
        return None;
    }
    let length = diameter / 2.0 / det::tan(angle.to_radians() / 2.0);
    length.is_finite().then_some(length)
}

/// How long the point of a tool of `diameter` is that has the angle of a point `length` long on
/// the diameter `of`: none for sizes that make no point.
#[must_use]
pub fn narrower_point(of: f64, length: f64, diameter: f64) -> f64 {
    let scaled = length * diameter / of;
    if of > 0.0 && scaled.is_finite() {
        scaled.max(0.0)
    } else {
        0.0
    }
}

/// `[from, to]` cut at the `at` that lie in it, in order and without slivers shorter than
/// `least`: the levels between which nothing starts or ends.
#[must_use]
pub fn bands(from: f64, to: f64, at: &[f64], least: f64) -> Vec<[f64; 2]> {
    let mut cuts: Vec<f64> = at
        .iter()
        .copied()
        .filter(|x| *x > from + least && *x < to - least)
        .collect();
    cuts.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    let mut low = from;
    for cut in cuts {
        if cut - low > least {
            out.push([low, cut]);
            low = cut;
        }
    }
    if to - low > 0.0 {
        out.push([low, to]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A holder 12 above the tip, a hole 4 deep, something whose top is 15 above the hole: the
    /// holder's nose is at 15 when the tip is still 3 above the hole.
    #[test]
    fn a_section_meets_what_stands_above_the_hole_before_the_tip_is_in() {
        let holder = Section {
            from: 12.0,
            to: 52.0,
            radius: 9.0,
        };
        let travel = Travel {
            start: -20.0,
            end: 4.0,
        };
        assert_eq!(holder.passes(travel), [8.0, 72.0]);
        assert_eq!(holder.meets_at(travel, 15.0), -3.0);
        assert_eq!(Travel::phase_at(-3.0), Phase::Approach);
        // Only 10 above it: met in the hole, 2 deep.
        assert_eq!(holder.meets_at(travel, 10.0), 2.0);
        assert_eq!(Travel::phase_at(2.0), Phase::Feed);
        // In the way from the start, and never deeper than the travel goes.
        assert_eq!(holder.meets_at(travel, 50.0), -20.0);
        assert_eq!(holder.meets_at(travel, 7.999), 4.0);
    }

    #[test]
    fn a_travel_is_cut_to_its_deeper_part() {
        let travel = Travel {
            start: -20.0,
            end: 4.0,
        };
        assert_eq!(
            travel.from_depth(0.0),
            Some(Travel {
                start: 0.0,
                end: 4.0
            })
        );
        assert_eq!(travel.from_depth(-30.0), Some(travel));
        assert_eq!(travel.from_depth(4.0), None);
    }

    /// A 90 degree point is as long as the radius; a 118 degree one is 0.3004 diameters.
    #[test]
    fn a_drill_points_length_is_the_radius_over_the_half_angles_tangent() {
        let length = point_length(8.0, 90.0).unwrap_or(f64::NAN);
        assert!((length - 4.0).abs() < 1e-12, "{length}");
        let length = point_length(10.0, 118.0).unwrap_or(f64::NAN);
        assert!((length - 3.004_303).abs() < 1e-6, "{length}");
        for (d, a) in [
            (0.0, 118.0),
            (-1.0, 118.0),
            (8.0, 0.0),
            (8.0, 180.0),
            (f64::NAN, 90.0),
            (8.0, f64::NAN),
        ] {
            assert_eq!(point_length(d, a), None, "{d} {a}");
        }
    }

    /// A 118 degree point is 3.004303 long on 10 and 1.802582 on 6: the same angle.
    #[test]
    fn a_narrower_tool_with_the_same_point_angle_has_a_shorter_point() {
        let of = |diameter: f64| point_length(diameter, 118.0).unwrap_or(f64::NAN);
        assert!((narrower_point(10.0, of(10.0), 6.0) - of(6.0)).abs() < 1e-12);
        for (of, length) in [
            (0.0, 3.0),
            (10.0, 0.0),
            (10.0, -1.0),
            (10.0, f64::NAN),
            (f64::NAN, 3.0),
        ] {
            assert_eq!(narrower_point(of, length, 6.0), 0.0, "{of} {length}");
        }
    }

    #[test]
    fn bands_are_cut_at_the_levels_inside_and_leave_no_sliver() {
        assert_eq!(
            bands(0.0, 10.0, &[7.0, 3.0, -1.0, 10.0, 3.0, 12.0], 1e-6),
            [[0.0, 3.0], [3.0, 7.0], [7.0, 10.0]]
        );
        assert_eq!(
            bands(0.0, 10.0, &[3.0, 3.0005], 1e-3),
            [[0.0, 3.0], [3.0, 10.0]]
        );
        assert_eq!(bands(0.0, 10.0, &[], 1e-6), [[0.0, 10.0]]);
        assert!(bands(2.0, 2.0, &[f64::NAN], 1e-6).is_empty());
    }
}
