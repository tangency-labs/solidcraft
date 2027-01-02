//! A straight drill run along a flat panel, inside its thickness: how far along its axis it has
//! to go to take all the panel's material that its whole width meets, not only what its axis runs
//! through. On a rim square to the drill the two are the same; on a slanted or a round one, one
//! side of the drill leaves the material later than its axis does, by up to `r tan(a)` on a
//! straight rim `a` off square (#41520).

use cad_values::{Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::sketch::{rational_steps, seg_chords, seg_hull, seg_polyline};
use crate::vec_geom::Vec2Geom;

/// The most chords [`seg_polyline`] makes of one curve.
const MOST_CHORDS: f64 = 4096.0;

/// How much narrower than the drill the band is that its rims are read in: a rim that runs along
/// the drill's side, to rounding, is not in it.
pub const SIDE_SLACK: f64 = 1e-7;

/// Lengths along a drill nearer than this are one place.
const SAME_PLACE: f64 = 1e-7;

/// A stretch of a panel's outline inside a band about a line ([`stretches_in_band`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandStretch {
    /// The least length along the line, from its point, that the stretch reaches.
    pub from: f64,
    /// The greatest length along the line the stretch reaches.
    pub to: f64,
    /// Whether the stretch meets the line itself, so that the line passes through the outline
    /// there; a stretch that keeps to one side of it does not.
    pub across: bool,
}

/// The stretch being read: the lengths along the line it covers, and its sides of the line.
struct Reading {
    along: (f64, f64),
    side: (f64, f64),
}

/// The stretches read so far, and the one that goes on.
struct Stretches {
    done: Vec<BandStretch>,
    open: Option<Reading>,
    half: f64,
}

impl Stretches {
    /// The outline runs on inside the band from `a` to `b`, each `(along, side)`.
    fn run(&mut self, a: (f64, f64), b: (f64, f64)) {
        let r = self.open.get_or_insert(Reading {
            along: (a.0, a.0),
            side: (a.1, a.1),
        });
        for (along, side) in [a, b] {
            r.along = (r.along.0.min(along), r.along.1.max(along));
            r.side = (r.side.0.min(side), r.side.1.max(side));
        }
    }

    /// The outline leaves the band, or its segment ends.
    fn close(&mut self) {
        if let Some(r) = self.open.take() {
            // Two segments that meet on the line both reach it, whichever side of it rounding
            // puts their common end.
            let on = self.half * 1e-6;
            self.done.push(BandStretch {
                from: r.along.0,
                to: r.along.1,
                across: r.side.0 <= on && r.side.1 >= -on,
            });
        }
    }

    /// The straight run from `a` to `b`, what of it lies within `half` of the line.
    fn chord(&mut self, a: (f64, f64), b: (f64, f64), half: f64) {
        let (along, side) = (b.0 - a.0, b.1 - a.1);
        if !(along.is_finite() && side.is_finite()) {
            return self.close();
        }
        let (t0, t1) = if side == 0.0 {
            if a.1.abs() >= half {
                return self.close();
            }
            (0.0, 1.0)
        } else {
            let (x, y) = ((-half - a.1) / side, (half - a.1) / side);
            (x.min(y).max(0.0), x.max(y).min(1.0))
        };
        if t0 >= t1 {
            return self.close();
        }
        let at = |t: f64| (a.0 + along * t, a.1 + side * t);
        if t0 > 0.0 {
            self.close();
        }
        self.run(at(t0), at(t1));
        if t1 < 1.0 {
            self.close();
        }
    }

    /// The arc of `radius` about `center` (`(along, side)`) over `sweep` from the angle `start`,
    /// measured from the line's direction toward its left.
    fn arc(&mut self, center: (f64, f64), radius: f64, start: f64, sweep: f64) {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        if !(radius > 0.0 && radius.is_finite() && start.is_finite() && sweep.is_finite()) {
            return;
        }
        let sweep = sweep.clamp(-TAU, TAU);
        let (lo, hi) = (start.min(start + sweep), start.max(start + sweep));
        // Where it enters or leaves the band, and its points furthest along the line, against it
        // and to either side: between two of these it stays in the band or out of it, and runs one
        // way both along the line and across it.
        let mut stops = vec![0.0, FRAC_PI_2, PI, -FRAC_PI_2];
        for edge in [-self.half, self.half] {
            let rise = (edge - center.1) / radius;
            if rise.abs() <= 1.0 {
                let turn = rise.det_asin();
                stops.extend([turn, PI - turn]);
            }
        }
        for turn in &mut stops {
            *turn = lo + (*turn - lo).rem_euclid(TAU);
        }
        stops.retain(|turn| *turn < hi);
        stops.extend([lo, hi]);
        stops.sort_by(f64::total_cmp);
        let at = |turn: f64| {
            (
                center.0 + radius * turn.det_cos(),
                center.1 + radius * turn.det_sin(),
            )
        };
        for w in stops.windows(2) {
            let &[a, b] = w else { continue };
            if b <= a {
                continue;
            }
            if at(a + (b - a) * 0.5).1.abs() < self.half {
                self.run(at(a), at(b));
            } else {
                self.close();
            }
        }
    }
}

/// The most a chord of the free-form curve `s` ([`seg_polyline`] at `sag`) strays from it: `sag`,
/// and past the most chords a curve is given, more by the square of how many more it would take. A
/// weighted piece is asked part by part, as its chords are made: where its weights lie far apart,
/// the bound for the piece as a whole is many times what its chords stray (#34064). A part and its
/// chords lie in one box, so none strays by more than that is wide.
fn strays(s: &Seg2, sag: f64) -> f64 {
    let past = |curve: &Seg2, given: f64| {
        let over = (seg_chords(curve, sag) / given).max(1.0);
        sag * over * over
    };
    let Some(parts) = rational_steps(s, sag) else {
        return past(s, MOST_CHORDS);
    };
    parts
        .iter()
        .map(|(part, chords, _)| {
            let size = seg_hull(part).map_or(f64::INFINITY, |(low, high)| (high - low).len());
            past(part, *chords as f64).min(size.max(sag))
        })
        .fold(sag, f64::max)
}

/// The stretches of the outline segments `segs` that lie nearer than `half` to the line through
/// `p` along the unit `u`, as lengths along it from `p`, one or more for each segment that enters
/// the band.
///
/// The band's material ends, along the line, only at one of them: where the outline crosses no
/// part of the band's width, the band is all material or all air there, as the line itself is.
/// Lines and arcs are read in closed form; any other curve by chords within `sag` of it, in a
/// band as much wider, so a stretch of it is out by no more than `sag`.
pub fn stretches_in_band<'a>(
    segs: impl IntoIterator<Item = &'a Seg2>,
    p: Vec2,
    u: Vec2,
    half: f64,
    sag: f64,
) -> Vec<BandStretch> {
    if !(half > 0.0 && half.is_finite()) {
        return Vec::new();
    }
    let mut found = Stretches {
        done: Vec::new(),
        open: None,
        half,
    };
    let left = u.perp();
    let place = |q: Vec2| ((q - p).dot(u), (q - p).dot(left));
    for s in segs {
        match *s {
            Seg2::Line { a, b } => found.chord(place(a), place(b), half),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => found.arc(place(center), radius, start - u.y.det_atan2(u.x), sweep),
            Seg2::Cubic { .. }
            | Seg2::Conic { .. }
            | Seg2::Bezier { .. }
            | Seg2::Rational { .. } => {
                let wide = half + strays(s, sag);
                let points = seg_polyline(s, sag);
                for (a, b) in points.iter().zip(points.iter().skip(1)) {
                    found.chord(place(*a), place(*b), wide);
                }
            }
        }
        found.close();
    }
    found.done
}

/// Where a bore along a panel runs ([`bore_along`]), as lengths along the drill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoreAlong {
    /// Its two ends, the lower first.
    pub at: (f64, f64),
    /// How far it runs on past each of them, clear of the rim it comes out of.
    pub past: (f64, f64),
}

/// One end of a bore, the greater: where it ends and how far it runs on. `end` is the drill's own
/// end, `axis` where its axis last leaves the panel's material, `band` the outline within its
/// width.
fn bore_end(
    end: f64,
    axis: Option<f64>,
    band: impl Iterator<Item = BandStretch> + Clone,
    hair: f64,
) -> (f64, f64) {
    let met = |s: &BandStretch| s.from < end - SAME_PLACE;
    if let Some(axis) = axis {
        // The drill ends inside the material its axis runs through: as deep as it is drilled.
        if axis > end + SAME_PLACE {
            return (end, 0.0);
        }
        // Clear of the material a hair past its axis: a rim square to it. A drill that ends where
        // its axis leaves the material has none to take beside that.
        let more = |s: BandStretch| {
            s.to > axis + hair * 0.5 && met(&s) && (s.across || end > axis + SAME_PLACE)
        };
        if !band.clone().any(more) {
            return (axis.min(end), hair);
        }
    }
    // On until its whole width is out, never past the drill's own end.
    let last = band.filter(met).map(|s| s.to).reduce(f64::max);
    (last.map_or(end, |last| (last + hair).min(end)), 0.0)
}

/// How far a bore along a panel runs so that it takes all the drill takes from the panel, and
/// nothing else is said of it: `None` where the drill takes nothing.
///
/// Lengths are along the drill: `drill` its own two ends, the lower first; `axis` where its axis
/// first enters the panel's material and last leaves it, `None` where it misses it; `band` the
/// panel's outline within the drill's width ([`stretches_in_band`]). Where the drill comes out of
/// the material the bore runs on until its whole width is out and `hair` past that, so that no end
/// of it lies on the rim, but never past the drill's own end. A drill that ends inside the material
/// ends there, also where part of its width is outside already. What the panel leaves open in
/// between (a notch, a hole of it) the bore crosses, as the drill does: from end to end it takes
/// just what the drill takes, so one straight cylinder always says it.
///
/// Where the rim is square to the drill the ends are those of its axis, `hair` past.
pub fn bore_along(
    drill: (f64, f64),
    axis: Option<(f64, f64)>,
    band: &[BandStretch],
    hair: f64,
) -> Option<BoreAlong> {
    let on_axis = axis.is_some_and(|(a0, a1)| a0.max(drill.0) < a1.min(drill.1));
    let beside = band
        .iter()
        .any(|s| s.to.min(drill.1) - s.from.max(drill.0) > SAME_PLACE);
    if !on_axis && !beside {
        return None;
    }
    let (to, past_to) = bore_end(drill.1, axis.map(|a| a.1), band.iter().copied(), hair);
    // The lower end is the greater one of the drill turned about.
    let turned = band.iter().map(|s| BandStretch {
        from: -s.to,
        to: -s.from,
        across: s.across,
    });
    let (from, past_from) = bore_end(-drill.0, axis.map(|a| -a.0), turned, hair);
    Some(BoreAlong {
        // Less than nothing, so that an end at 0 is 0 and not -0.
        at: (0.0 - from, to),
        past: (past_from, past_to),
    })
}

/// Whether the rim a drill comes out of runs on, within its width, past `end`, where the drill is
/// no longer whole: what it takes beyond is not a cylinder's. `axis` is where its axis leaves the
/// material, `band` the outline within its width ([`stretches_in_band`]).
pub fn rim_passes(end: f64, axis: Option<f64>, band: &[BandStretch]) -> bool {
    let Some(axis) = axis.filter(|axis| *axis <= end + SAME_PLACE) else {
        return false;
    };
    band.iter().any(|s| {
        s.across
            && s.from < end - SAME_PLACE
            && s.from <= axis + SAME_PLACE
            && s.to > end + SAME_PLACE
    })
}

/// Of a bore that came out of a panel by a slanted rim ([`bore_along`]), the ground past that rim
/// that a bend put on it later takes up: a rectangle on the rim's outer side, as long as the rim,
/// that holds all the bore reaches there. The bore was the panel's alone, and must leave the bend
/// whole. `None` for a bore that does not end at this rim (one that ends short of it, or passes
/// it, the rim having moved back since), or ends at it square, a hair past.
///
/// The bore runs from `base` along the unit `axis` for `height`, in the panel's chart, with
/// `radius`; `line` is the bend's line on the panel, its material on the left, `setback` past the
/// line where the bend starts; `hair` is how far past a rim a bore runs. The rim the bend was put
/// on is where it starts, for a bend outside it, or its line, for one inside it.
pub fn ground_past_rim(
    base: Vec3,
    axis: Vec3,
    height: f64,
    radius: f64,
    line: [Vec2; 2],
    setback: f64,
    hair: f64,
) -> Option<[Vec2; 4]> {
    let [a, b] = line;
    let back = (b - a).normalized()?.perp() * setback;
    [[a + back, b + back], line]
        .into_iter()
        .find_map(|rim| ground_past(base, axis, height, radius, rim, hair))
}

/// [`ground_past_rim`] of the one rim `rim`, its material on the left.
fn ground_past(
    base: Vec3,
    axis: Vec3,
    height: f64,
    radius: f64,
    rim: [Vec2; 2],
    hair: f64,
) -> Option<[Vec2; 4]> {
    let (p, u) = (Vec2::new(base.x, base.y), Vec2::new(axis.x, axis.y));
    let [a, b] = rim;
    let on = stretches_in_band(&[Seg2::Line { a, b }], p, u, radius - SIDE_SLACK, hair)
        .first()
        .copied()?;
    let slant = on.to - on.from;
    if slant <= 10.0 * SAME_PLACE {
        return None;
    }
    let out = -(b - a).normalized()?.perp();
    let end = if out.dot(u) > 0.0 {
        height.max(0.0) - (on.to + hair)
    } else {
        (on.from - hair) - height.min(0.0)
    };
    if end.abs() > 10.0 * SAME_PLACE {
        return None;
    }
    let far = out * (slant + hair + 2.0 * radius);
    Some([b, a, a + far, b + far])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_1_SQRT_2, PI};

    const HAIR: f64 = 0.08;

    fn outline(points: &[[f64; 2]]) -> Vec<Seg2> {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(a, b)| Seg2::Line {
                a: (*a).into(),
                b: (*b).into(),
            })
            .collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// A drill of radius 2 through (0, 0) along x, over `drill`, out of the panel `segs` whose
    /// material its axis runs through over `axis`.
    fn bore(segs: &[Seg2], drill: (f64, f64), axis: Option<(f64, f64)>) -> Option<BoreAlong> {
        let band = stretches_in_band(segs, Vec2::ZERO, Vec2::X, 2.0 - SIDE_SLACK, HAIR * 0.25);
        bore_along(drill, axis, &band, HAIR)
    }

    /// A panel from x = 0 to 20, both rims square to the drill: the axis's own ends, exactly, a
    /// hair past; and a blind hole 7 deep ends at 7.
    #[test]
    fn a_square_rim_ends_a_bore_where_its_axis_leaves() {
        let panel = outline(&[[0.0, -9.0], [20.0, -9.0], [20.0, 9.0], [0.0, 9.0]]);
        let through = BoreAlong {
            at: (0.0, 20.0),
            past: (HAIR, HAIR),
        };
        assert_eq!(bore(&panel, (-3.0, 30.0), Some((0.0, 20.0))), Some(through));
        let blind = BoreAlong {
            at: (0.0, 7.0),
            past: (HAIR, 0.0),
        };
        assert_eq!(bore(&panel, (-3.0, 7.0), Some((0.0, 20.0))), Some(blind));
        // A rim along the drill's side is not in its way, and a panel beside it is missed.
        let beside = outline(&[[0.0, 2.0], [20.0, 2.0], [20.0, 9.0], [0.0, 9.0]]);
        assert_eq!(bore(&beside, (-3.0, 30.0), None), None);
    }

    /// Rims at 45 degrees: x = y at the start and x = 20 + y at the end. Over the drill's sides,
    /// y = -2 to 2, the first runs from x = -2 and the second on to x = 22.
    #[test]
    fn a_slanted_rim_ends_a_bore_where_its_whole_width_is_out() {
        let panel = outline(&[[-9.0, -9.0], [11.0, -9.0], [29.0, 9.0], [9.0, 9.0]]);
        let axis = Some((0.0, 20.0));
        let run = |drill| {
            let b = bore(&panel, drill, axis).expect("it meets the panel");
            (b.at.0 - b.past.0, b.at.1 + b.past.1)
        };
        let (from, to) = run((-5.0, 30.0));
        assert!(
            near(from, -2.0 - HAIR) && near(to, 22.0 + HAIR),
            "{from} {to}"
        );
        // A drill that ends within the slant ends there, before its axis is out and after.
        for end in [19.0, 21.0] {
            assert_eq!(run((-5.0, end)).1, end);
        }
        // So does one that starts within it.
        assert_eq!(run((-1.0, 30.0)).0, -1.0);
    }

    /// A tab from x = 24 to 30 that reaches down to y = 1, past a square rim at x = 20: its lower
    /// side lies in the band. The drill takes of it what it reaches.
    #[test]
    fn a_bore_takes_what_comes_back_into_its_width() {
        let panel = outline(&[
            [0.0, -9.0],
            [20.0, -9.0],
            [20.0, 6.0],
            [24.0, 6.0],
            [24.0, 1.0],
            [30.0, 1.0],
            [30.0, 9.0],
            [0.0, 9.0],
        ]);
        let axis = Some((0.0, 20.0));
        let end = |to: f64| bore(&panel, (-3.0, to), axis).map(|b| b.at.1 + b.past.1);
        assert!(end(40.0).is_some_and(|e| near(e, 30.0 + HAIR)));
        assert_eq!(end(27.0), Some(27.0));
        assert_eq!(end(22.0), Some(20.0 + HAIR));
        // The tab alone, clear of the axis, is still met.
        let b = bore(&panel, (22.0, 40.0), axis).expect("the tab");
        assert!(b.at.0 <= 24.0 - HAIR * 0.9 && near(b.at.1 + b.past.1, 30.0 + HAIR));
    }

    /// A round end of radius 5 about (15, 3), from (15, -2) round by (20, 3) to (15, 8): the axis
    /// y = 0 leaves it at 15 + 4 = 19, and the drill's side y = 2 at 15 + sqrt(24). The bow of a
    /// circle of radius 5 about (15, 1) reaches x = 20 inside the band, at y = 1.
    #[test]
    fn a_round_rim_is_read_at_its_furthest_inside_the_band() {
        let end = |cy: f64| {
            let rim = Seg2::Arc {
                center: Vec2::new(15.0, cy),
                radius: 5.0,
                start: -PI / 2.0,
                sweep: PI,
            };
            let band = stretches_in_band(&[rim], Vec2::ZERO, Vec2::X, 2.0 - SIDE_SLACK, 0.01);
            assert!(band.iter().any(|s| s.across), "{band:?}");
            band.iter().map(|s| s.to).fold(f64::MIN, f64::max)
        };
        assert!(near(end(3.0), 15.0 + 24f64.sqrt()), "{}", end(3.0));
        assert!(near(end(1.0), 20.0), "{}", end(1.0));
        // A circle that dips into the band from above, about (15, 6): the lines y = 2 cut it at
        // 15 - 3 and 15 + 3, and it never meets the axis.
        let hole = Seg2::Arc {
            center: Vec2::new(15.0, 6.0),
            radius: 5.0,
            start: 0.3,
            sweep: -2.0 * PI,
        };
        let band = stretches_in_band(&[hole], Vec2::ZERO, Vec2::X, 2.0 - SIDE_SLACK, 0.01);
        assert!(
            matches!(band.as_slice(), [s] if near(s.from, 12.0) && near(s.to, 18.0) && !s.across),
            "{band:?}"
        );
    }

    /// The round end of radius 5 about (15, 1) as one weighted cubic, weights 1, 1/3, 1/3, 1: over
    /// the drill's width, y = -2 to 2, it runs from 15 + 4 = 19 to 20, within the chords' 0.01.
    #[test]
    fn a_weighted_round_rim_is_read_as_the_arc_it_is() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
        let poles = [
            ([15.0, -4.0], 1.0),
            ([25.0, -4.0], 1.0 / 3.0),
            ([25.0, 6.0], 1.0 / 3.0),
            ([15.0, 6.0], 1.0),
        ];
        for ((p, w), (at, weight)) in p.iter_mut().zip(&mut w).zip(poles) {
            (*p, *w) = (at.into(), weight);
        }
        let rim = Seg2::Rational { n: 3, p, w };
        let band = stretches_in_band(&[rim], Vec2::ZERO, Vec2::X, 2.0 - SIDE_SLACK, 0.01);
        let from = band.iter().map(|s| s.from).fold(f64::MAX, f64::min);
        let to = band.iter().map(|s| s.to).fold(f64::MIN, f64::max);
        assert!(band.iter().any(|s| s.across), "{band:?}");
        assert!(
            (from - 19.0).abs() < 0.03 && (to - 20.0).abs() < 0.02,
            "{from} {to}"
        );
    }

    /// The cubic (0, 10), (10, 11), (20, 11), (30, 10) with weights 1, 10^4, 10^4, 1 lies in its
    /// controls' hull, from y = 10 to 11: a drill of radius 2 along y = 0 misses it by 8, and one
    /// along y = 12.5, whose width goes down to 10.5, meets it about its middle, (15, 11). The
    /// bound on the whole curve's chords, 670 at this sag, put it in the width of both.
    #[test]
    fn a_rim_of_far_apart_weights_is_met_only_where_it_runs() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
        let poles = [
            ([0.0, 10.0], 1.0),
            ([10.0, 11.0], 1e4),
            ([20.0, 11.0], 1e4),
            ([30.0, 10.0], 1.0),
        ];
        for ((p, w), (at, weight)) in p.iter_mut().zip(&mut w).zip(poles) {
            (*p, *w) = (at.into(), weight);
        }
        let rim = Seg2::Rational { n: 3, p, w };
        let sag = HAIR * 0.25;
        let band =
            |y: f64| stretches_in_band(&[rim], Vec2::new(0.0, y), Vec2::X, 2.0 - SIDE_SLACK, sag);
        assert!(band(0.0).is_empty(), "{:?}", band(0.0));
        assert_eq!(bore(&[rim], (-3.0, 40.0), None), None);
        let met = band(12.5);
        assert!(
            matches!(met.as_slice(), [s] if s.from < 14.0 && s.to > 16.0 && !s.across),
            "{met:?}"
        );
    }

    /// A parabola x = 20 + y^2 / 4 over y = -4 to 4, a conic of weight 1 with its apex control at
    /// (16, 0): within the band it runs from 20 to 21.
    #[test]
    fn a_free_form_rim_is_read_by_its_chords() {
        let rim = Seg2::Conic {
            a: Vec2::new(24.0, -4.0),
            apex: Vec2::new(16.0, 0.0),
            b: Vec2::new(24.0, 4.0),
            w: 1.0,
        };
        let band = stretches_in_band(&[rim], Vec2::ZERO, Vec2::X, 2.0, 1e-3);
        assert!(
            matches!(band.as_slice(), [s] if s.across && (s.from - 20.0).abs() < 2e-3 && (s.to - 21.0).abs() < 4e-3),
            "{band:?}"
        );
    }

    /// The rim x = 20 + y, material before it. A bore out of it ends at 22 and a hair; one that
    /// ends short of it, runs on past it, or came out of a square rim, leaves no ground to give.
    #[test]
    fn a_bend_on_a_slanted_rim_takes_the_ground_past_it() {
        let rim = [Vec2::new(11.0, -9.0), Vec2::new(29.0, 9.0)];
        let ground =
            |height: f64, rim| ground_past_rim(Vec3::ZERO, Vec3::X, height, 2.0, rim, 0.0, HAIR);
        let [b, a, c, _] = ground(22.0 + HAIR, rim).expect("it ends at the rim");
        assert_eq!([a, b], rim);
        // Square to the rim, to its outer side, further than the drill's far corner.
        assert!(near((c - a).dot(b - a), 0.0) && (c - a).dot(Vec2::X) * FRAC_1_SQRT_2 > 2.0);
        assert_eq!(ground(20.0, rim), None);
        assert_eq!(ground(35.0, rim), None);
        let square = [Vec2::new(20.0, -9.0), Vec2::new(20.0, 9.0)];
        assert_eq!(ground(20.0 + HAIR, square), None);
    }

    /// A bend outside the rim x = 20 + y has its line `setback` past it, and one inside the rim
    /// has it on the rim: either way the ground starts at the rim. A bore that ends at neither
    /// leaves none.
    #[test]
    fn a_bend_starts_a_setback_before_its_line() {
        let rim = [Vec2::new(11.0, -9.0), Vec2::new(29.0, 9.0)];
        let past = Vec2::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2) * 3.0;
        let line = rim.map(|q| q + past);
        let ground =
            |line, height: f64| ground_past_rim(Vec3::ZERO, Vec3::X, height, 2.0, line, 3.0, HAIR);
        for line in [line, rim] {
            let [b, a, _, _] = ground(line, 22.0 + HAIR).expect("it ends at the rim");
            assert!(
                a.dist(rim[0]) < 1e-9 && b.dist(rim[1]) < 1e-9,
                "{a:?} {b:?}"
            );
        }
        assert_eq!(ground(line, 24.0), None);
    }

    /// Nothing is read of a band of no width or of points that are not numbers, and nothing
    /// panics.
    #[test]
    fn hostile_numbers_read_as_nothing() {
        let bad = Vec2::new(f64::NAN, f64::INFINITY);
        let segs = [
            Seg2::Line {
                a: bad,
                b: Vec2::ZERO,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 1.0,
                start: f64::NAN,
                sweep: f64::INFINITY,
            },
        ];
        assert!(stretches_in_band(&segs, Vec2::ZERO, Vec2::X, 1.0, 0.1).is_empty());
        assert!(stretches_in_band(&segs, Vec2::ZERO, Vec2::X, f64::NAN, 0.1).is_empty());
    }
}
