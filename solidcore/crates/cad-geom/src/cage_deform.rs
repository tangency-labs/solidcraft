//! Deforms the controls of a cage along an axis, more and more over a stretch of it. Plain maths on
//! points; which controls move, and how a symmetric cage keeps its symmetry
//! ([`crate::cage_symmetry::with_images`]), is the caller's.
use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;

use crate::cage_symmetry::turns_with_images;
use crate::least_width::square_to;
use crate::path::rotate_about;
use crate::symmetry::{MirrorPlane, SymmetryMap};
use crate::vec_geom::{EPS, Vec3Geom};
use crate::vector::reach_along;

/// The stretch of an axis over which a deformation grows evenly: nothing of it before `from`, all of
/// it at `to`, and all of it past `to`. `to` may lie below `from`; the deformation
/// then grows against the axis's direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisStretch {
    origin: Vec3,
    direction: Vec3,
    from: f64,
    to: f64,
}

/// The part of its length an edge must run along the axis for its turn to count, less than 60 degrees
/// from it: a slightly swept row across the axis is none that a change is spread along.
const ALONG: f64 = 0.5;

/// An edge of a cage whose ends a twist or a bend turns apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurningEdge {
    ends: [Vec3; 2],
    /// By how much of the whole angle.
    apart: f64,
    /// It runs along the axis, so it has to take that turn.
    along: bool,
    /// Both ends go where the bend puts them, turned about one axis.
    carried: bool,
}

/// The most that one of `edges` that run along the axis turns from one end to the other, as a part
/// of the whole angle. Two copies that a bend turns against each other can make it 2.
#[must_use]
pub fn largest_turn(edges: &[TurningEdge]) -> f64 {
    let along = edges.iter().filter(|edge| edge.along);
    along.fold(0.0, |most, edge| most.max(edge.apart))
}

impl AxisStretch {
    /// The stretch from `from` to `to`, measured from `origin` along `direction`, made unit here.
    /// `None` for a direction of no length, for numbers that are not finite, and for two ends no
    /// farther apart than [`EPS`].
    #[must_use]
    pub fn new(origin: Vec3, direction: Vec3, from: f64, to: f64) -> Option<Self> {
        let direction = direction.normalized()?;
        let length = (to - from).abs();
        (origin.is_finite() && length.is_finite() && length > EPS).then_some(Self {
            origin,
            direction,
            from,
            to,
        })
    }

    /// The part of the deformation `p` takes, 0 to 1.
    fn share(&self, p: Vec3) -> f64 {
        let along = self.direction.dot(p - self.origin);
        ((along - self.from) / (self.to - self.from)).clamp(0.0, 1.0)
    }

    /// `p` twisted about the axis: turned by its part of `angle` (radians, right-handed about the
    /// direction, also where the stretch runs against it). A point before the stretch is returned
    /// as it is.
    #[must_use]
    pub fn twisted(&self, p: Vec3, angle: f64) -> Vec3 {
        let share = self.share(p);
        if share == 0.0 {
            return p;
        }
        rotate_about(p, self.origin, self.direction, angle * share)
    }

    /// `p` moved straight toward or away from the axis: its distance from it times a factor that
    /// goes from 1 at the start to `scale` at the end. A point before the stretch is returned as it
    /// is.
    #[must_use]
    pub fn tapered(&self, p: Vec3, scale: f64) -> Vec3 {
        let share = self.share(p);
        if share == 0.0 {
            return p;
        }
        let foot = self.at(self.direction.dot(p - self.origin));
        foot + (p - foot) * (1.0 + (scale - 1.0) * share)
    }

    /// The point of the axis `along` from its origin.
    fn at(&self, along: f64) -> Vec3 {
        self.origin + self.direction * along
    }

    /// The unit direction square to the axis on the side of `direction`: a side to bend to. `None`
    /// along the axis and for numbers that are not finite.
    #[must_use]
    pub fn side(&self, direction: Vec3) -> Option<Vec3> {
        square_to(direction.normalized()?.into(), self.direction.into()).map(Vec3::from)
    }

    /// `p` carried by a bend of the axis into an arc toward `side` (from [`Self::side`]) that turns
    /// by `angle` (radians, negative to the other side) over the stretch. The axis keeps its length
    /// and goes on straight past the end, and sections square to it stay flat and square to it. A
    /// point before the stretch is returned as it is.
    #[must_use]
    pub fn bent(&self, p: Vec3, side: Vec3, angle: f64) -> Vec3 {
        let share = self.share(p);
        if share == 0.0 {
            return p;
        }
        let onward = self.direction * (self.to - self.from).signum();
        let turn = onward.cross(side);
        // The arc's chord stands at half its angle and is shorter than the arc by sin(half) / half.
        let (length, half) = ((self.to - self.from).abs() * share, angle * share / 2.0);
        let chord = if half == 0.0 {
            length
        } else {
            length * crate::det::sin(half) / half
        };
        let section = p - self.at(self.from + (self.to - self.from) * share);
        self.at(self.from)
            + rotate_about(onward * chord, Vec3::ZERO, turn, half)
            + rotate_about(section, Vec3::ZERO, turn, angle * share)
    }

    /// The `edges` of a cage, not square to the axis, whose ends turn apart when the controls `edited`
    /// are twisted, or bent toward `side`. All other controls stay, but for the copies that a
    /// `symmetry` takes along: its partners and its map. An edge between two such copies is a copy
    /// itself and left out.
    #[must_use]
    pub fn turning_edges(
        &self,
        points: &[Vec3],
        edges: impl IntoIterator<Item = [usize; 2]>,
        edited: &BTreeSet<usize>,
        side: Option<Vec3>,
        symmetry: Option<(&[usize], &SymmetryMap)>,
    ) -> Vec<TurningEdge> {
        let about = side.map_or(self.direction, |side| self.direction.cross(side));
        let turn = |&id: &usize| Some((id, about * self.share(*points.get(id)?)));
        let own: BTreeMap<usize, Vec3> = edited.iter().filter_map(turn).collect();
        let turns = symmetry.map_or_else(
            || own.clone(),
            |(partners, map)| turns_with_images(partners, map, &own),
        );
        let turning = |[a, b]: [usize; 2]| {
            let ends = [*points.get(a)?, *points.get(b)?];
            let leads = [a, b]
                .iter()
                .any(|id| own.get(id).is_some_and(|t| *t != Vec3::ZERO));
            let [from, to] = [a, b].map(|id| turns.get(&id).copied());
            let between = to.unwrap_or(Vec3::ZERO) - from.unwrap_or(Vec3::ZERO);
            let run = ends[1] - ends[0];
            let along = self.direction.dot(run).abs();
            (leads && along > EPS && between != Vec3::ZERO).then(|| TurningEdge {
                ends,
                apart: between.len(),
                along: along > ALONG * run.len(),
                carried: from.is_some() && to.is_some() && between.cross(about).len() <= EPS,
            })
        };
        edges.into_iter().filter_map(turning).collect()
    }

    /// Why a bend ([`Self::bent`]) folds a cage with these `edges` ([`Self::turning_edges`]): its
    /// radius, and how far the edges it turns reach toward its centre. `None` where it does not fold:
    /// always so where the radius is larger than that reach.
    ///
    /// An edge folds when it runs backwards afterwards. Along its mean heading its ends are
    /// `2 sin(half) (radius - reach) + beyond cos(half)` apart, with half the angle it turns by, the
    /// reach of its middle and the length of it beyond the stretch, which stays straight. No edge may
    /// turn by half a turn or more: see [`largest_turn`]. One with an end that stays, or whose ends
    /// turn about different axes, is left to that too.
    #[must_use]
    pub fn folded(&self, edges: &[TurningEdge], side: Vec3, angle: f64) -> Option<[f64; 2]> {
        if angle == 0.0 {
            return None;
        }
        let length = (self.to - self.from).abs();
        let radius = length / angle.abs();
        let inward = side * angle.signum();
        let (mut farthest, mut folds) = (0.0_f64, false);
        for edge in edges.iter().filter(|edge| edge.carried) {
            let [a, b] = edge.ends;
            let reach = inward.dot(a.lerp(b, 0.5) - self.origin);
            let beyond = (self.direction.dot(b - a).abs() - length * edge.apart).max(0.0);
            let (sin, cos) = crate::det::sin_cos(angle.abs() * edge.apart / 2.0);
            folds |= 2.0 * sin * (reach + EPS - radius) >= beyond * cos;
            farthest = farthest.max(reach);
        }
        folds.then_some([radius, farthest])
    }
}

/// The stretch of an axis that `points` lie along, from where a deformation of them begins to where
/// it ends, measured from `origin` along `direction` (any length): the lower end first. Where
/// `mirror` stands square to the axis a deformation grows away from it, and the other side mirrors
/// it: points on both sides begin at the plane and end at the upper end, points on the lower side
/// begin at their upper end. `None` without points, for a direction of no
/// length and for numbers that are not finite.
#[must_use]
pub fn stretch_along(
    points: &[Vec3],
    origin: Vec3,
    direction: Vec3,
    mirror: Option<&MirrorPlane>,
) -> Option<[f64; 2]> {
    let direction = direction.normalized()?;
    let points: Vec<[f64; 3]> = points.iter().map(|&p| (p - origin).into()).collect();
    let reach = reach_along(&points, direction.into())?;
    let middle = mirror
        .filter(|plane| plane.normal().cross(direction).len() <= EPS)
        .map(|plane| -plane.height(origin) * plane.normal().dot(direction).signum());
    Some(match middle {
        Some(middle) if reach.far <= middle + EPS => [reach.far, reach.near],
        Some(middle) => [middle.max(reach.near), reach.far],
        None => [reach.near, reach.far],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symmetry::CircularAxis;

    fn near(p: Vec3, at: [f64; 3]) -> bool {
        p.dist(at.into()) < 1e-12
    }

    /// 90 degrees from z = 0 to z = 40: half way up a point turns by 45 degrees, to 10 / √2 =
    /// 7.0711 mm along both axes; past the end by the whole angle, before the start by none.
    #[test]
    fn a_twist_grows_evenly_and_goes_on_rigidly() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z * 3.0, 0.0, 40.0).unwrap();
        let half = 10.0 / 2.0_f64.sqrt();
        for (p, turned) in [
            ([10.0, 0.0, -5.0], [10.0, 0.0, -5.0]),
            ([10.0, 0.0, 20.0], [half, half, 20.0]),
            ([10.0, 0.0, 40.0], [0.0, 10.0, 40.0]),
            ([10.0, 0.0, 50.0], [0.0, 10.0, 50.0]),
            ([0.0, 0.0, 30.0], [0.0, 0.0, 30.0]),
        ] {
            let got = up.twisted(p.into(), quarter);
            assert!(near(got, turned), "{p:?} went to {got:?}");
        }
        // Backwards the lower end takes the whole angle, and the sense stays: x turns toward y.
        let down = AxisStretch::new(Vec3::ZERO, Vec3::Z, 40.0, 0.0).unwrap();
        for (p, turned) in [
            ([10.0, 0.0, 45.0], [10.0, 0.0, 45.0]),
            ([10.0, 0.0, 20.0], [half, half, 20.0]),
            ([10.0, 0.0, -5.0], [0.0, 10.0, -5.0]),
        ] {
            let got = down.twisted(p.into(), quarter);
            assert!(near(got, turned), "{p:?} went to {got:?}");
        }
    }

    /// To half its size from z = 0 to z = 40: three quarters half way up, half at the end and past it.
    #[test]
    fn a_taper_scales_evenly_and_goes_on_at_the_end_factor() {
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z * 3.0, 0.0, 40.0).unwrap();
        for (p, scaled) in [
            ([10.0, 4.0, -5.0], [10.0, 4.0, -5.0]),
            ([10.0, 4.0, 20.0], [7.5, 3.0, 20.0]),
            ([10.0, 4.0, 40.0], [5.0, 2.0, 40.0]),
            ([10.0, 4.0, 50.0], [5.0, 2.0, 50.0]),
        ] {
            let got = up.tapered(p.into(), 0.5);
            assert!(near(got, scaled), "{p:?} went to {got:?}");
        }
        // Down along the line x = 2: 10 is 8 from it, and 6 after half the way.
        let down = AxisStretch::new(Vec3::X * 2.0, Vec3::Z, 40.0, 0.0).unwrap();
        let got = down.tapered(Vec3::new(10.0, 4.0, 20.0), 0.5);
        assert!(near(got, [8.0, 3.0, 20.0]), "{got:?}");
    }

    /// 90 degrees over 40 mm: a radius of 80 / π = 25.4648 mm. Half way the axis has turned by 45
    /// degrees and stands at r (1 - 1 / √2) aside and r / √2 up, at the end at (r, r); 10 mm past
    /// it goes 10 mm on toward the side.
    #[test]
    fn a_bend_keeps_the_length_of_the_axis_and_goes_on_straight() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let (r, half) = (80.0 / std::f64::consts::PI, 1.0 / 2.0_f64.sqrt());
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z * 3.0, 0.0, 40.0).unwrap();
        // Only the part of the direction square to the axis counts.
        let side = up.side(Vec3::new(2.0, 0.0, 7.0)).unwrap();
        assert!(near(side, [1.0, 0.0, 0.0]), "{side:?}");
        assert_eq!(up.side(Vec3::Z), None);
        for (p, angle, bent) in [
            ([3.0, 4.0, -5.0], quarter, [3.0, 4.0, -5.0]),
            ([0.0, 0.0, 20.0], quarter, [r - r * half, 0.0, r * half]),
            ([0.0, 0.0, 40.0], quarter, [r, 0.0, r]),
            ([0.0, 0.0, 50.0], quarter, [r + 10.0, 0.0, r]),
            ([5.0, 4.0, 40.0], quarter, [r, 4.0, r - 5.0]),
            ([5.0, 4.0, 40.0], -quarter, [-r, 4.0, r + 5.0]),
            ([5.0, 4.0, 50.0], 0.0, [5.0, 4.0, 50.0]),
            // A whole turn closes a ring.
            ([5.0, 4.0, 40.0], 4.0 * quarter, [5.0, 4.0, 0.0]),
        ] {
            let got = up.bent(p.into(), side, angle);
            assert!(near(got, bent), "{p:?} went to {got:?}");
        }
        // Down from z = 40 the axis ends r below its start, still toward the side.
        let down = AxisStretch::new(Vec3::ZERO, Vec3::Z, 40.0, 0.0).unwrap();
        let got = down.bent(Vec3::new(5.0, 4.0, 0.0), side, quarter);
        assert!(near(got, [r, 4.0, 40.0 - r + 5.0]), "{got:?}");
    }

    /// [`AxisStretch::folded`] for a bend toward x that carries both ends of all `edges`.
    fn folded(up: &AxisStretch, edges: &[[Vec3; 2]], angle: f64) -> Option<[f64; 2]> {
        let pairs = (0..edges.len()).map(|i| [2 * i, 2 * i + 1]);
        let ids = (0..2 * edges.len()).collect();
        let turning = up.turning_edges(edges.as_flattened(), pairs, &ids, Some(Vec3::X), None);
        up.folded(&turning, Vec3::X, angle)
    }

    /// Whether an edge runs backwards after a bend about y from z = 0 to 40, worked out from where its
    /// ends come to and its heading in the middle of its turn.
    fn runs_back([a, b]: [Vec3; 2], up: &AxisStretch, angle: f64) -> bool {
        let share = |p: Vec3| (p.z / 40.0).clamp(0.0, 1.0);
        let (sin, cos) = crate::det::sin_cos(angle * (share(a) + share(b)) / 2.0);
        let moved = up.bent(b, Vec3::X, angle) - up.bent(a, Vec3::X, angle);
        (moved.x * sin + moved.z * cos) * (b.z - a.z).signum() <= 0.0
    }

    /// 90 degrees over 40 mm have a radius of 25.4648 mm. An edge inside the stretch folds where its
    /// middle reaches that far, one before or past it or square to the axis never.
    #[test]
    fn a_bend_folds_the_edges_that_reach_its_centre() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let up = AxisStretch::new(Vec3::X * 2.0, Vec3::Z, 0.0, 40.0).unwrap();
        let edge = |[x, z]: [f64; 2], [u, w]: [f64; 2]| {
            [Vec3::new(2.0 + x, 1.0, z), Vec3::new(2.0 + u, 5.0, w)]
        };
        let bent = |a, b, angle| folded(&up, &[edge(a, b)], angle);
        for (a, b) in [
            ([25.0, 10.0], [25.0, 30.0]),
            ([-26.0, 10.0], [-26.0, 30.0]),
            ([26.0, 45.0], [26.0, 60.0]),
            ([26.0, -9.0], [26.0, -1.0]),
            ([20.0, 20.0], [40.0, 20.0]),
            ([30.0, 20.0], [30.0, 20.0 + 1e-10]),
            // A slanted edge goes by its middle, 22.5 out here.
            ([5.0, 10.0], [40.0, 30.0]),
        ] {
            assert_eq!(bent(a, b, quarter), None, "{a:?} {b:?}");
        }
        assert_eq!(bent([90.0, 10.0], [90.0, 30.0], 0.0), None);
        let radius = 80.0 / std::f64::consts::PI;
        for (a, b, angle) in [
            ([26.0, 10.0], [26.0, 30.0], quarter),
            ([26.0, 30.0], [26.0, 10.0], quarter),
            ([-26.0, 10.0], [-26.0, 30.0], -quarter),
            ([12.0, 10.0], [40.0, 30.0], quarter),
        ] {
            let [r, farthest] = bent(a, b, angle).unwrap();
            assert!((r - radius).abs() < 1e-12 && (farthest - 26.0).abs() < 1e-12);
        }
        // The reach is that of all edges that turn, also of one that its length past the end saves
        // here, but not of one past the end.
        let edges = [
            ([26.0, 10.0], [26.0, 30.0]),
            ([30.0, 30.0], [30.0, 300.0]),
            ([90.0, 50.0], [90.0, 60.0]),
        ];
        assert_eq!(bent(edges[1].0, edges[1].1, quarter), None);
        let [_, farthest] = folded(&up, &edges.map(|(a, b)| edge(a, b)), quarter).unwrap();
        assert!((farthest - 30.0).abs() < 1e-12);
    }

    /// Every edge between 13 places along the axis, 5 of them outside the stretch, and 5 across it:
    /// while an edge turns by less than half a turn the check is what its ends show, and a radius just
    /// above the reach, which is the angle a refusal names, folds none.
    #[test]
    fn a_radius_larger_than_the_reach_folds_no_edge() {
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z, 0.0, 40.0).unwrap();
        let places = [
            -90.0, -7.0, 0.0, 1.0, 9.0, 17.0, 20.0, 26.0, 33.0, 40.0, 41.0, 55.0, 200.0,
        ];
        let across = [-30.0, 0.0, 6.0, 15.0, 41.0];
        let (mut back, mut on) = (0, 0);
        for (i, &z) in places.iter().enumerate() {
            for &w in &places[i + 1..] {
                for (x, u) in across.iter().flat_map(|&x| across.map(|u| (x, u))) {
                    let edge = [Vec3::new(x, 0.0, z), Vec3::new(u, 3.0, w)];
                    let turned = (w.clamp(0.0, 40.0) - z.clamp(0.0, 40.0)) / 40.0;
                    for degrees in (7..=360).step_by(11) {
                        let angle = f64::from(degrees).to_radians();
                        if angle * turned >= std::f64::consts::PI || turned == 0.0 {
                            continue;
                        }
                        let refused = folded(&up, &[edge], angle);
                        let back_now = runs_back(edge, &up, angle);
                        assert_eq!(refused.is_some(), back_now, "{edge:?} {degrees}");
                        if let Some([_, reach]) = refused {
                            back += 1;
                            let fits = 40.0 / reach * 0.9999;
                            assert_eq!(folded(&up, &[edge], fits), None, "{edge:?} {fits}");
                            assert!(!runs_back(edge, &up, fits), "{edge:?} {fits}");
                        } else {
                            on += 1;
                        }
                    }
                }
            }
        }
        assert!(back > 1000 && on > 1000, "{back} {on}");
    }

    /// Controls at x = -40, -10, 10 and 40, joined in a row, and one 10 mm beside the last that is
    /// swept by 0.001 mm. From 0 to 40 the inner ones take a quarter and the outer ones all of it, so
    /// the outer edges turn by 3/4.
    #[test]
    fn an_edge_turns_by_what_its_ends_turn_apart() {
        let mut points = [-40.0, -10.0, 10.0, 40.0, 40.001].map(|x| Vec3::X * x);
        points[4].y = 10.0;
        let edges = [[0, 1], [1, 2], [2, 3], [3, 4]];
        let stretch = |from, to| AxisStretch::new(Vec3::ZERO, Vec3::X, from, to).unwrap();
        let out = stretch(0.0, 40.0);
        let turning = |stretch: &AxisStretch, ids: &[usize], side, symmetry| {
            let ids = ids.iter().copied().collect();
            stretch.turning_edges(&points, edges, &ids, side, symmetry)
        };
        let most = |stretch: &AxisStretch, ids: &[usize], side, symmetry| {
            largest_turn(&turning(stretch, ids, side, symmetry))
        };
        assert_eq!(most(&out, &[0, 1, 2, 3, 4], None, None), 0.75);
        // One end alone against those that stay, but not against its neighbour across the axis.
        assert_eq!(most(&out, &[2], None, None), 0.25);
        assert_eq!(most(&out, &[3], Some(Vec3::Z), None), 1.0);
        assert_eq!(most(&out, &[4], None, None), 0.0);
        // Mirrored about x = 0 a twist turns both sides the same way, a bend against each other: over
        // 1 mm the middle edge takes nothing of the first and twice the second. So it does with two
        // arms around z.
        let mirror = SymmetryMap::Mirror(MirrorPlane::new(Vec3::X, 0.0).unwrap());
        let arms = |n| SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, n).unwrap());
        let (two, partners) = (arms(2), [3, 2, 1, 0, 4]);
        // From either side the stretch runs to the points given.
        for (ids, to) in [
            (&[0, 1, 2, 3][..], 1.0),
            (&[2, 3][..], 1.0),
            (&[0, 1][..], -1.0),
        ] {
            let short = stretch(0.0, to);
            for (side, map, turn) in [
                (None, &mirror, 0.0),
                (Some(Vec3::Z), &mirror, 2.0),
                (Some(Vec3::Z), &two, 2.0),
            ] {
                assert_eq!(most(&short, ids, side, Some((&partners, map))), turn);
            }
        }
        // Each pair goes by the one of it that is edited, on whichever side that is, and an edge between
        // two copies by its original.
        let past = stretch(-60.0, -50.0);
        let pairs = Some((&partners[..], &mirror));
        let apart = turning(&past, &[0, 2], Some(Vec3::Z), pairs);
        assert_eq!(
            apart.iter().map(|edge| edge.apart).collect::<Vec<_>>(),
            [2.0; 3]
        );
        assert_eq!(turning(&out, &[2, 3], Some(Vec3::Z), pairs).len(), 3);
        // Three arms: an edge between two of them turns, but about no single axis.
        let side = 3.0_f64.sqrt() / 2.0;
        let hub =
            [[1.0, 0.0], [-0.5, side], [-0.5, -side]].map(|[x, y]| Vec3::new(x, y, 0.0) * 10.0);
        let hub = stretch(0.0, 10.0).turning_edges(
            &hub,
            [[0, 1]],
            &BTreeSet::from([0]),
            Some(Vec3::Z),
            Some((&[1, 2, 0], &arms(3))),
        );
        assert!((largest_turn(&hub) - 2.0 * side).abs() < 1e-12 && !hub[0].carried);
    }

    #[test]
    fn a_stretch_needs_two_ends_and_a_direction() {
        let new = |direction, from, to| AxisStretch::new(Vec3::ZERO, direction, from, to);
        assert_eq!(new(Vec3::Z, 7.0, 7.0), None);
        assert_eq!(new(Vec3::Z, f64::NAN, 7.0), None);
        assert_eq!(new(Vec3::Z, 0.0, f64::INFINITY), None);
        assert_eq!(new(Vec3::ZERO, 0.0, 7.0), None);
        assert_eq!(
            AxisStretch::new(Vec3::X * f64::NAN, Vec3::Z, 0.0, 7.0),
            None
        );
    }

    /// Points at x = -30, 10 and 50, measured from x = 4: -34 to 46. A mirror at x = 10 stands at 6,
    /// whichever way its normal or the axis points; one along the axis, at the lower end or below it
    /// changes nothing, and with one at the upper end or above it the stretch runs down.
    #[test]
    fn the_stretch_of_points_starts_at_a_mirror_across_it() {
        let points = [-30.0, 10.0, 50.0].map(|x| Vec3::new(x, 1.0, 2.0));
        let origin = Vec3::new(4.0, 0.0, 0.0);
        let along = |direction, mirror: Option<MirrorPlane>| {
            stretch_along(&points, origin, direction, mirror.as_ref()).unwrap()
        };
        let plane = |normal, x| MirrorPlane::through(Vec3::X * x, normal);
        assert_eq!(along(Vec3::X * 2.0, None), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 10.0)), [6.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(-Vec3::X, 10.0)), [6.0, 46.0]);
        assert_eq!(along(-Vec3::X, plane(Vec3::X, 10.0)), [-6.0, 34.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::Y, 0.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, -30.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, -50.0)), [-34.0, 46.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 50.0)), [46.0, -34.0]);
        assert_eq!(along(Vec3::X, plane(Vec3::X, 60.0)), [46.0, -34.0]);
        assert_eq!(stretch_along(&[], origin, Vec3::X, None), None);
        assert_eq!(stretch_along(&points, origin, Vec3::ZERO, None), None);
    }
}
