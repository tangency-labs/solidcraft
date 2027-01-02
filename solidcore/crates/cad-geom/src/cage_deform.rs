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
    ends: [End; 2],
    /// By how much of the whole angle.
    apart: f64,
    /// It runs along the axis, so it has to take that turn.
    along: bool,
    /// Which way along the axis it runs, 1 or -1, where a bend can be judged to fold it.
    way: Option<f64>,
}

/// An end of a [`TurningEdge`]: the place of the control or of the one that leads it, the steps of the
/// symmetry from there, and the turn as a part of the whole angle, about its direction. One that stays
/// has none.
#[derive(Clone, Copy, Debug, PartialEq)]
struct End {
    at: Vec3,
    steps: usize,
    turn: Option<Vec3>,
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
    #[must_use]
    pub fn share(&self, p: Vec3) -> f64 {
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
        let onward = self.direction * (self.to - self.from).signum();
        let about = side.map_or(self.direction, |side| onward.cross(side));
        let turn = |&id: &usize| Some((id, about * self.share(*points.get(id)?)));
        let own: BTreeMap<usize, Vec3> = edited.iter().filter_map(turn).collect();
        let turns = turns_with_images(symmetry, &own);
        let end = |id: usize| {
            let led = turns.get(&id);
            Some(End {
                at: *points.get(led.map_or(id, |led| led.lead))?,
                steps: led.map_or(0, |led| led.steps),
                turn: led.map(|led| led.turn),
            })
        };
        // Whether an end is the image of its lead beyond a mirror plane or half a turn on.
        let opposite = |end: &End| {
            symmetry.is_some_and(|(_, map)| {
                map.vector(self.direction, end.steps).dot(self.direction) < EPS - 1.0
            })
        };
        let turning = |[a, b]: [usize; 2]| {
            let run = *points.get(b)? - *points.get(a)?;
            let ends = [end(a)?, end(b)?];
            let leads = [a, b]
                .iter()
                .any(|id| own.get(id).is_some_and(|t| *t != Vec3::ZERO));
            let [from, to] = ends.map(|end| end.turn.unwrap_or(Vec3::ZERO));
            let run_along = self.direction.dot(run);
            let along = run_along.abs() > ALONG * run.len();
            let mut apart = (to - from).len();
            if side.is_some() && apart <= EPS && opposite(&ends[0]) != opposite(&ends[1]) {
                // An S: the sections at its ends stay parallel, and both turn against the edge itself.
                apart = to.len();
            }
            // One that stays before the stretch is where the bend would leave it. A copy that follows
            // turns about a center of its own.
            let bends = |end: &End| end.turn.is_some() || self.share(end.at) <= EPS;
            let judged = along || ends.iter().all(|end| end.steps == 0 && bends(end));
            let counts = leads && apart > EPS && run_along.abs() > EPS;
            counts.then(|| TurningEdge {
                ends,
                apart,
                along,
                way: judged.then(|| run_along.signum()),
            })
        };
        edges.into_iter().filter_map(turning).collect()
    }

    /// How many of the `edited` controls that go from `points` to `places` pass one across the axis from
    /// them that is held: they move farther than the shortest of `edges` at either of the two is long.
    /// The surface between them may come to cross itself.
    #[must_use]
    pub fn passing_held(
        &self,
        points: &[Vec3],
        edges: &[[usize; 2]],
        edited: &BTreeSet<usize>,
        places: &[Vec3],
    ) -> usize {
        let run = |&[a, b]: &[usize; 2]| Some(*points.get(b)? - *points.get(a)?);
        let mut shortest = BTreeMap::new();
        for (edge, long) in edges
            .iter()
            .filter_map(|edge| Some((edge, run(edge)?.len())))
        {
            for id in edge.iter().filter(|_| long > EPS) {
                let least = shortest.entry(*id).or_insert(long);
                *least = long.min(*least);
            }
        }
        let passes = |moved: usize, stays: usize| {
            let run = run(&[moved, stays])?;
            let across = self.direction.dot(run).abs() <= ALONG * run.len();
            let least = shortest.get(&moved)?.min(*shortest.get(&stays)?);
            let far = places.get(moved)?.dist(*points.get(moved)?) > least + EPS;
            (across && far && edited.contains(&moved) && !edited.contains(&stays)).then_some(moved)
        };
        let both = edges
            .iter()
            .flat_map(|&[a, b]| [passes(a, b), passes(b, a)]);
        both.flatten().collect::<BTreeSet<_>>().len()
    }

    /// Whether a bend ([`Self::bent`]) folds a cage with these `edges` ([`Self::turning_edges`], with
    /// the same `symmetry`): one of them runs backwards afterwards, against the mean heading of the
    /// axis at its ends. So does one that turns by half a turn or more. Not judged are edges across
    /// the axis with an end that stays or that follows as a copy.
    #[must_use]
    pub fn folded(
        &self,
        edges: &[TurningEdge],
        symmetry: Option<&SymmetryMap>,
        side: Vec3,
        angle: f64,
    ) -> bool {
        let bent = |end: End| {
            let place = end.turn.map_or(end.at, |_| self.bent(end.at, side, angle));
            let turn = end.turn.unwrap_or(Vec3::ZERO);
            let heading = turn.normalized().map_or(self.direction, |axis| {
                rotate_about(self.direction, Vec3::ZERO, axis, angle * turn.len())
            });
            (
                symmetry.map_or(place, |map| map.point(place, end.steps)),
                heading,
            )
        };
        edges.iter().any(|edge| {
            let Some(way) = edge.way.filter(|_| angle != 0.0) else {
                return false;
            };
            let [(a, from), (b, to)] = edge.ends.map(bent);
            angle.abs() * edge.apart >= std::f64::consts::PI
                || (b - a).dot(from + to) * way <= EPS * (to - from).len()
        })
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

    /// [`AxisStretch::folded`] for a bend toward x that carries the ends of all `edges` but the first
    /// of each where not `moves[0]`, and the second where not `moves[1]`.
    fn folds(up: &AxisStretch, edges: &[[Vec3; 2]], moves: [bool; 2], angle: f64) -> bool {
        let pairs = (0..edges.len()).map(|i| [2 * i, 2 * i + 1]);
        let ids = (0..2 * edges.len()).filter(|id| moves[id % 2]).collect();
        let turning = up.turning_edges(edges.as_flattened(), pairs, &ids, Some(Vec3::X), None);
        up.folded(&turning, None, Vec3::X, angle)
    }
    fn folded(up: &AxisStretch, edge: [Vec3; 2], angle: f64) -> bool {
        folds(up, &[edge], [true; 2], angle)
    }

    /// Whether an edge runs backwards after a bend about y from z = 0 to 40, worked out from where its
    /// ends come to, those that `moves` names, and its heading in the middle of its turn.
    fn runs_back(edge: [Vec3; 2], moves: [bool; 2], up: &AxisStretch, angle: f64) -> bool {
        let [(a, turn_a), (b, turn_b)] = [0, 1].map(|end| {
            let p = edge[end];
            if moves[end] {
                let share = (p.z / 40.0).clamp(0.0, 1.0);
                (up.bent(p, Vec3::X, angle), share)
            } else {
                (p, 0.0)
            }
        });
        let (sin, cos) = crate::det::sin_cos(angle * (turn_a + turn_b) / 2.0);
        let moved = b - a;
        (moved.x * sin + moved.z * cos) * (edge[1].z - edge[0].z).signum() <= 0.0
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
        let bent = |a, b, angle| folded(&up, edge(a, b), angle);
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
            assert!(!bent(a, b, quarter), "{a:?} {b:?}");
        }
        assert!(!bent([90.0, 10.0], [90.0, 30.0], 0.0));
        for (a, b, angle) in [
            ([26.0, 10.0], [26.0, 30.0], quarter),
            ([26.0, 30.0], [26.0, 10.0], quarter),
            ([-26.0, 10.0], [-26.0, 30.0], -quarter),
            ([12.0, 10.0], [40.0, 30.0], quarter),
        ] {
            assert!(bent(a, b, angle), "{a:?} {b:?}");
        }
        // From the far end down to the near one it is the same.
        let down = AxisStretch::new(Vec3::X * 2.0, Vec3::Z, 40.0, 0.0).unwrap();
        for (a, b, folds) in [
            ([5.0, 30.0], [40.0, 10.0], false),
            ([12.0, 30.0], [40.0, 10.0], true),
        ] {
            assert_eq!(folded(&down, edge(a, b), quarter), folds, "{a:?} {b:?}");
        }
        // From half a turn on, end to end, there is no way that is forward for both.
        assert!(!bent([-60.0, 0.0], [60.0, 40.0], f64::to_radians(120.0)));
        assert!(bent([80.0, 0.0], [5.0, 40.0], f64::to_radians(270.0)));
        // Its length past the end saves an edge from folding, and one all past the end never folds.
        for (a, b) in [([30.0, 30.0], [30.0, 300.0]), ([90.0, 50.0], [90.0, 60.0])] {
            assert!(!bent(a, b, quarter), "{a:?} {b:?}");
        }
    }

    /// Every edge between 13 places along the axis, 5 of them outside the stretch, and 5 across it:
    /// while an edge turns by less than half a turn the check is what its ends show, and a radius just
    /// above the reach of its middle folds none.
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
                        let refused = folded(&up, edge, angle);
                        let back_now = runs_back(edge, [true; 2], &up, angle);
                        assert_eq!(refused, back_now, "{edge:?} {degrees}");
                        if refused {
                            back += 1;
                            let fits = 80.0 / (x + u) * 0.9999;
                            assert!(!folded(&up, edge, fits), "{edge:?} {fits}");
                            assert!(!runs_back(edge, [true; 2], &up, fits), "{edge:?} {fits}");
                        } else {
                            on += 1;
                        }
                    }
                }
            }
        }
        assert!(back > 1000 && on > 1000, "{back} {on}");
    }

    /// The same edges with one end that stays: the check is what the ends show too, at any radius,
    /// unless the edge runs across the axis.
    #[test]
    fn an_edge_beside_a_point_that_stays_folds_at_a_larger_radius() {
        let up = AxisStretch::new(Vec3::ZERO, Vec3::Z, 0.0, 40.0).unwrap();
        let places = [-7.0, 0.0, 9.0, 20.0, 35.0, 40.0, 55.0];
        let (mut far, mut on) = ([0, 0], 0);
        for (z, w) in places
            .iter()
            .flat_map(|&z| places.map(|w| (z, w)))
            .filter(|(z, w)| z != w)
        {
            for (x, u) in [
                (-30.0, -30.0),
                (0.0, 0.0),
                (15.0, 15.0),
                (30.0, 30.0),
                (6.0, 15.0),
            ] {
                let edge = [Vec3::new(x, 0.0, z), Vec3::new(u, 0.0, w)];
                for (end, moves) in [[true, false], [false, true]].into_iter().enumerate() {
                    if edge[end].z <= 0.0 || (w - z).abs() <= 0.5 * edge[0].dist(edge[1]) {
                        continue;
                    }
                    for degrees in (3..=90).step_by(3) {
                        let angle = f64::from(degrees).to_radians();
                        let refused = folds(&up, &[edge], moves, angle);
                        let back = runs_back(edge, moves, &up, angle);
                        assert_eq!(refused, back, "{edge:?} {moves:?} {degrees}");
                        if !refused {
                            on += 1;
                        } else if 40.0 / angle > (x + u) / 2.0 {
                            far[end] += 1;
                        }
                    }
                }
            }
        }
        assert!(far[0] > 100 && far[1] > 100 && on > 1000, "{far:?} {on}");
    }

    /// An edge across the plane x = 0 whose other half follows as the mirror image, or half a turn on:
    /// it folds when the edited end comes to the plane, wherever the stretch starts and ends.
    #[test]
    fn an_edge_across_the_mirror_plane_folds_where_its_end_reaches_it() {
        let mirror = SymmetryMap::Mirror(MirrorPlane::new(Vec3::X, 0.0).unwrap());
        let axis = CircularAxis::new(Vec3::ZERO, Vec3::Z, 2).unwrap();
        let maps = [mirror, SymmetryMap::Circular(axis)];
        let places = [-9.0, 0.0, 6.0, 23.0, 40.0];
        let (mut back, mut on) = (0, 0);
        for (from, to) in places
            .iter()
            .flat_map(|&from| places.map(|to| (from, to)))
            .filter(|(from, to)| from != to)
        {
            let stretch = AxisStretch::new(Vec3::ZERO, Vec3::X, from, to).unwrap();
            for (x, z) in [4.0, 15.0, 31.0, 55.0]
                .iter()
                .flat_map(|&x| [-45.0, -8.0, 0.0, 19.0, 45.0].map(|z| (x, z)))
            {
                let points = [Vec3::new(-x, 0.0, z), Vec3::new(x, 0.0, z)];
                let edges = |map| {
                    let (own, symmetry) = (BTreeSet::from([1]), Some((&[1, 0][..], map)));
                    stretch.turning_edges(&points, [[0, 1]], &own, Some(Vec3::Z), symmetry)
                };
                for angle in (1..=9).flat_map(|n| [-0.17, 0.17].map(|step| step * f64::from(n))) {
                    let reached = stretch.bent(points[1], Vec3::Z, angle).x <= 0.0;
                    for map in &maps {
                        let folded = stretch.folded(&edges(map), Some(map), Vec3::Z, angle);
                        assert_eq!(folded, reached, "{from}..{to} {x} {z} {angle}");
                    }
                    *(if reached { &mut back } else { &mut on }) += 1;
                }
            }
        }
        assert!(back > 100 && on > 1000, "{back} {on}");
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
        // The swept one beside x = 40 is not judged.
        let way = |ids: &[usize]| {
            let edges = turning(&out, ids, Some(Vec3::Z), None);
            edges.iter().map(|edge| edge.way).collect::<Vec<_>>()
        };
        assert_eq!(way(&[2]), [Some(1.0); 2]);
        assert_eq!(way(&[3]), [Some(1.0), None]);
        // It is where the one that stays lies before the stretch, at either end of the edge.
        for (before, id) in [(stretch(40.0, 41.0), 4), (stretch(40.001, 39.0), 3)] {
            let edges = turning(&before, &[id], Some(Vec3::Z), None);
            assert!(edges.last().unwrap().way.is_some());
        }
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
        // A point at the start of the stretch, but for rounding, follows its partner past it.
        let far = stretch(-10.0 - 1e-14, 10.0);
        let ids = [0, 1, 2, 3];
        assert_eq!(
            most(&far, &ids, Some(Vec3::Z), Some((&partners, &mirror))),
            2.0
        );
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
        assert!((largest_turn(&hub) - 2.0 * side).abs() < 1e-12);
        // Nor is an edge across the axis judged between two of six arms, which turn about two axes.
        let six: Vec<_> = (0..6)
            .map(|k| arms(6).point(Vec3::new(10.0, -2.0, 0.0), k))
            .collect();
        let next = [1, 2, 3, 4, 5, 0];
        let across = stretch(0.0, 10.0).turning_edges(
            &six,
            [[0, 1]],
            &BTreeSet::from([0]),
            Some(Vec3::Z),
            Some((&next, &arms(6))),
        );
        assert_eq!(across[0].way, None);
        // It is on both sides of a mirror along the axis, where each side is edited itself.
        let sides = [[10.0, -20.0], [11.0, -5.0], [10.0, 20.0], [11.0, 5.0]]
            .map(|[x, y]| Vec3::new(x, y, 0.0));
        let mirror = SymmetryMap::Mirror(MirrorPlane::new(Vec3::Y, 0.0).unwrap());
        let across = out.turning_edges(
            &sides,
            [[0, 1], [2, 3]],
            &BTreeSet::from([0, 1, 2, 3]),
            Some(Vec3::Z),
            Some((&[2, 3, 0, 1], &mirror)),
        );
        assert_eq!(
            across.iter().map(|edge| edge.way).collect::<Vec<_>>(),
            [Some(1.0); 2]
        );
    }

    /// Rings of twelve controls, 30 degrees apart: the bend turns all arms about the axis of symmetry,
    /// and the arms that follow lie elsewhere than it would take them by itself. Worked out by hand from
    /// where the ends come to: the first edge runs across the axis and is not judged, the second runs
    /// 3.87 mm backwards at 50 degrees.
    #[test]
    fn an_edge_between_arms_folds_by_where_the_arm_that_follows_comes_to() {
        let ring = |r: f64| {
            (0..12).map(move |k| {
                let (sin, cos) = crate::det::sin_cos(f64::from(k) * std::f64::consts::FRAC_PI_6);
                Vec3::new(r * cos, r * sin, 0.0)
            })
        };
        let map = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 3).unwrap());
        let partners: Vec<usize> = (0..12).map(|k| (k + 4) % 12).collect();
        let own = BTreeSet::from([10, 11, 0, 1]);
        for (radius, along, side, [from, to], edge, way, given) in [
            (
                40.0,
                Vec3::Y,
                Vec3::X,
                [-43.301, 25.0],
                [9, 10],
                None,
                [(40.0, false), (80.0, false)],
            ),
            (
                50.0,
                Vec3::X,
                Vec3::Y,
                [15.0, 50.0],
                [1, 2],
                Some(-1.0),
                [(41.0, false), (50.0, true)],
            ),
        ] {
            let points: Vec<_> = ring(radius).collect();
            let stretch = AxisStretch::new(Vec3::ZERO, along, from, to).unwrap();
            let symmetry = Some((&partners[..], &map));
            let edges = stretch.turning_edges(&points, [edge], &own, Some(side), symmetry);
            assert_eq!(edges[0].way, way);
            for (degrees, folds) in given {
                let folded = stretch.folded(&edges, Some(&map), side, f64::to_radians(degrees));
                assert_eq!(folded, folds, "{edge:?} {degrees}");
            }
        }
    }

    /// A grid of 20 by 10 mm faces. The corner of its end passes the control beside it when it moves by
    /// more than those 10 mm, and none when the whole end moves; along the axis none does.
    #[test]
    fn a_control_passes_one_that_stays_beside_it_when_it_moves_farther_than_the_edge() {
        let points = [
            [0.0, 0.0],
            [0.0, 10.0],
            [20.0, 0.0],
            [20.0, 10.0],
            [24.0, 0.0],
        ]
        .map(|[x, y]| Vec3::new(x, y, 0.0));
        let edges = [[0, 1], [2, 3], [0, 2], [1, 3]];
        let stretch = AxisStretch::new(Vec3::ZERO, Vec3::X, 0.0, 20.0).unwrap();
        let passing = |edges: &[[usize; 2]], ids: &[usize], up: f64| {
            let edited = ids.iter().copied().collect();
            stretch.passing_held(&points, edges, &edited, &points.map(|p| p + Vec3::Z * up))
        };
        assert_eq!(
            [
                passing(&edges, &[3], 9.9),
                passing(&edges, &[3], 10.1),
                passing(&edges, &[2], 10.1)
            ],
            [0, 1, 1]
        );
        assert_eq!(
            [
                passing(&edges, &[2, 3], 50.0),
                passing(&edges, &[0, 3], 50.0)
            ],
            [0, 2]
        );
        // A shorter edge at the one that stays counts as well, but not one of no length.
        let shorter = [&edges[..], &[[2, 4]]].concat();
        assert_eq!(passing(&[&edges[..], &[[3, 3]]].concat(), &[3], 5.0), 0);
        assert_eq!(
            [passing(&edges, &[3], 5.0), passing(&shorter, &[3], 5.0)],
            [0, 1]
        );
    }

    /// Half a turn about z takes a bend toward y along: an S. Its middle edge stays level with the ends'
    /// turns and takes each in full.
    #[test]
    fn an_edge_in_the_middle_of_an_s_turns_by_what_each_end_does() {
        let map = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 2).unwrap());
        let points = [Vec3::X * -40.0, Vec3::X * 40.0];
        let stretch = AxisStretch::new(Vec3::ZERO, Vec3::X, 0.0, 40.0).unwrap();
        let most = |side| {
            let symmetry = Some((&[1, 0][..], &map));
            let own = BTreeSet::from([1]);
            largest_turn(&stretch.turning_edges(&points, [[0, 1]], &own, side, symmetry))
        };
        assert_eq!(
            [Some(Vec3::Y), Some(Vec3::Z), None].map(most),
            [1.0, 2.0, 2.0]
        );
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
