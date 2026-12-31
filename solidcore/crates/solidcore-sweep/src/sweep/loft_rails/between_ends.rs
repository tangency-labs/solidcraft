//! A station of an open loft moved along one rail while its two ends keep their places.
//!
//! The two outlines of a wing's tip meet at both ends, and a rail joins them somewhere between
//! ([`crate::sweep::loft_rails::warp_rail_station`] with three points: the rail's and the two
//! ends). Three points fix an affine map of the station's plane. Where the rail's point goes along
//! the line between the ends as well as away from it, that map is a shear, and a blunt end leans
//! out over its own end point: the loft runs past both of its sections. So the way along that line
//! is not made by the map. Each control point slides along the line instead, by
//! `4 t (1 - t)` of one amount, `t` its place between the ends: nothing at the ends or past them.
//! The amount is the one that lands the rail's point, solved from the curve, so the point is as
//! exact as the map's. The slide keeps the order of the points along the line while four times
//! the amount is below the line's length; past [`MOST_SLIDE`] the shear takes the rest, so the point
//! still lands and the ends lean as little as the way asks for.

use super::warp::{tangent_anchors, warp_is_fixed};
use super::{
    invalid, plain_of, section_curve, turn_map, warp_rail_station, wire_point, Plain, RailFit,
};
use crate::error::Result;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::sweep::loft_sections::runs::SectionCurve;

/// Most the slide brings two neighbouring points together, as a share of how far apart they are:
/// at 1 they would meet.
const MOST_SLIDE: f64 = 0.8;

/// Halvings in the search for the most the points can slide.
const SHARE_STEPS: usize = 40;

/// `station` moved so that the point one rail guides and its two ends land on their points
/// (`pairs` in that order, at wire parameters `gs`), without leaning out over the ends (module
/// docs). `normal`, `size` and `leaning` are [`warp_rail_station`]'s, which makes the rest of the
/// move; give the curves spans first, as for that.
///
/// # Errors
///
/// `InvalidInput` for other than three pairs, and [`warp_rail_station`]'s.
pub fn move_station_between_ends(
    station: &[SectionCurve],
    gs: &[f64],
    pairs: &[(Point3, Point3)],
    normal: Vec3,
    size: f64,
    leaning: bool,
) -> Result<Vec<SectionCurve>> {
    let (&[g, _, _], &[(p, q), (a, to_a), (b, to_b)]) = (gs, pairs) else {
        return Err(invalid(
            "a station moved between its ends: one rail and two ends",
        ));
    };
    let (from, line) = (b - a, to_b - to_a);
    if !(from.length() > 1e-6 * size && line.length() > 1e-6 * size) {
        return warp_rail_station(station, gs, pairs, normal, size, leaning);
    }
    // Where along the line between the ends a point is: 0 at one, 1 at the other.
    let along = |x: Point3, start: Point3, line: Vec3| (x - start).dot(line) / line.dot(line);
    // How much of the slide a point there makes: all of it halfway, none at the ends or past them.
    // A point beside a smooth joint takes the first-order part about the joint, a linear map, as
    // the warp's field does: the joint's three points stay in line and the station has no crease.
    let part = |x: Point3, joint: Option<Point3>| {
        let t = along(x, to_a, line);
        let t0 = joint.map_or(t, |j| along(j, to_a, line));
        if (0.0..=1.0).contains(&t0) {
            4.0 * t0 * (1.0 - t0) + 4.0 * (1.0 - 2.0 * t0) * (t - t0)
        } else {
            0.0
        }
    };
    let way = along(q, to_a, line) - along(p, a, from);
    let tiny = 1e-9 * size;
    // The station with the shear taking `1 - share` of the way, each of its points' part in the
    // slide, and the amount of it that makes the rest of the way.
    let split = |share: f64| -> Result<(Vec<Plain>, Vec<Vec<f64>>, f64)> {
        let to = q - line * (way * share);
        let moved = warp_rail_station(
            station,
            gs,
            &[(p, to), (a, to_a), (b, to_b)],
            normal,
            size,
            leaning,
        )?;
        let moved = moved.iter().map(plain_of).collect::<Result<Vec<_>>>()?;
        let points: Vec<Vec<Point3>> = moved.iter().map(|c| c.points.clone()).collect();
        let parts: Vec<Vec<f64>> = points
            .iter()
            .zip(tangent_anchors(&moved, &points, tiny))
            .map(|(p, joints)| p.iter().zip(joints).map(|(x, j)| part(*x, j)).collect())
            .collect();
        let rest = way * share;
        if rest == 0.0 {
            return Ok((moved, parts, 0.0));
        }
        let field: Vec<(Plain, NurbCurve)> = moved
            .iter()
            .zip(&parts)
            .map(|(c, w)| {
                let c = c.with(w.iter().map(|w| Vec3::new(*w, 0.0, 0.0)).collect());
                let nurb = c.nurb()?;
                Ok((c, nurb))
            })
            .collect::<Result<_>>()?;
        Ok((moved, parts, rest / wire_point(&field, g)?.x))
    };
    let within = |amount: f64| 4.0 * amount.abs() <= MOST_SLIDE;
    let (mut moved, mut parts, mut amount) = split(1.0)?;
    if !within(amount) {
        // The largest share the points can slide. The shear moves the points too, and with them
        // their parts, so it is searched for: none of the way always is within.
        (moved, parts, amount) = split(0.0)?;
        let (mut can, mut cannot) = (0.0, 1.0);
        for _ in 0..SHARE_STEPS {
            let share = 0.5 * (can + cannot);
            let tried = split(share)?;
            if within(tried.2) {
                can = share;
                (moved, parts, amount) = tried;
            } else {
                cannot = share;
            }
        }
    }
    for (x, w) in moved
        .iter_mut()
        .flat_map(|c| &mut c.points)
        .zip(parts.iter().flatten())
    {
        *x += line * (amount * *w);
    }
    Ok(moved.iter().map(section_curve).collect())
}

/// How firmly each end of an open loft stays between two sections, from 1 (it stays where the
/// plain loft has it) to 0 (it goes with the station): `ends` are where each end is on the two
/// sections, `rails` where each rail is. An end stays when it moves up to a quarter as far as the
/// rails run, goes with the station from half as far on, and in between goes over smoothly from
/// one to the other. One that a rail starts or ends at (within `tol`) goes with that rail.
#[must_use]
pub fn ends_held(ends: [(Point3, Point3); 2], rails: &[(Point3, Point3)], tol: f64) -> [f64; 2] {
    let run = rails
        .iter()
        .map(|(p, q)| p.distance(*q))
        .fold(0.0, f64::max);
    ends.map(|(p, q)| {
        let guided = rails
            .iter()
            .any(|(a, b)| a.distance(p) <= tol || b.distance(q) <= tol);
        if guided || run.is_nan() || run <= 0.0 {
            return 0.0;
        }
        let t = (2.0 - 4.0 * p.distance(q) / run).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    })
}

/// Where a station's end goes that stays as firmly as `held` ([`ends_held`]): from where the move
/// with the rails takes it (`free`, at 0) to where the plain loft has it (`plain`, at 1).
#[must_use]
pub fn held_end(free: Point3, plain: Point3, held: f64) -> Point3 {
    free + (plain - free) * held
}

/// Whether the points guided on a station (`pairs`, each with where it goes) fix a move for it.
/// Two fix the turn about `dir` unless one is over the other there, as they are or as they land
/// ([`super::move_rail_station`]); three or more fix the warp of the station's plane (`normal`)
/// unless they lie along one line or two are at one place ([`warp_rail_station`], and
/// [`move_station_between_ends`], which is made with it). Where they fix none, the guides ask for
/// something no move does, and the caller has to let one go; any refusal of those moves for
/// guides that do fix one has another reason. `size` is the loft's size.
#[must_use]
pub fn guides_fix_a_move(pairs: &[(Point3, Point3)], normal: Vec3, dir: Vec3, size: f64) -> bool {
    match pairs {
        [] | [_] => true,
        [(p, _), _] => dir.unitize().map_or(true, |dir| {
            turn_map(pairs, *p, dir, RailFit::Scale, size).is_ok()
        }),
        _ => normal
            .unitize()
            .and_then(|normal| warp_is_fixed(pairs, normal, size))
            .unwrap_or(true),
    }
}

#[cfg(test)]
mod tests {
    use super::super::refine_for_rails;
    use super::*;

    /// A blunt station: a half circle of radius 10 in four spans, from (-10, 0) by (0, -10) to
    /// (10, 0), whose tangents at both ends stand square to the line between them.
    fn half_circle() -> Vec<SectionCurve> {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = |a: [f64; 2], c: [f64; 2], b: [f64; 2]| SectionCurve {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![
                [a[0], a[1], 0.0, 1.0],
                [c[0] * s, c[1] * s, 0.0, s],
                [b[0], b[1], 0.0, 1.0],
            ],
        };
        let columns = [
            vec![quarter([-10.0, 0.0], [-10.0, -10.0], [0.0, -10.0])],
            vec![quarter([0.0, -10.0], [10.0, -10.0], [10.0, 0.0])],
        ];
        let refined = refine_for_rails(&columns, 3).unwrap();
        refined.into_iter().flatten().collect()
    }

    /// The station's points at 201 places along its wire.
    fn followed(curves: &[SectionCurve]) -> Vec<Point3> {
        let curves: Vec<_> = curves.iter().map(|c| plain_of(c).unwrap()).collect();
        let curves: Vec<_> = curves
            .into_iter()
            .map(|c| (c.clone(), c.nurb().unwrap()))
            .collect();
        (0..=200)
            .map(|i| wire_point(&curves, f64::from(i) / 100.0).unwrap())
            .collect()
    }

    #[test]
    fn a_point_that_goes_along_the_line_leaves_blunt_ends_where_they_are() {
        let station = half_circle();
        let at = followed(&station);
        let (a, b) = (at[0], at[200]);
        // The point an eighth of a turn from an end, a fifth further from the line and 1.5 along it,
        // each way: within what the points can slide.
        for (i, along) in [(50, 1.5), (150, -1.5), (150, 1.5), (100, 0.0)] {
            let (p, g) = (at[i], i as f64 / 100.0);
            let q = Vec3::new(p.x + along, p.y * 1.2, 0.0);
            let pairs = [(p, q), (a, a), (b, b)];
            let gs = [g, 0.0, 2.0];
            let made =
                move_station_between_ends(&station, &gs, &pairs, Vec3::Z, 20.0, false).unwrap();
            let made = followed(&made);
            for (got, want) in [(made[i], q), (made[0], a), (made[200], b)] {
                assert!(
                    (got - want).length() < 1e-9,
                    "{i} {along}: {got:?} is not {want:?}"
                );
            }
            let past = |pts: &[Point3]| pts.iter().map(|x| x.x.abs()).fold(0.0, f64::max) - 10.0;
            assert!(
                past(&made) < 1e-9,
                "{i} {along}: {} past the ends",
                past(&made)
            );
            // The map alone leans it over one of them.
            let leant = warp_rail_station(&station, &gs, &pairs, Vec3::Z, 20.0, false).unwrap();
            assert!(along == 0.0 || past(&followed(&leant)) > 0.2, "{i} {along}");
        }
        // Further than the points can slide: it still lands, the shear taking the rest.
        let q = Vec3::new(9.0, -12.0, 0.0);
        let far = [(at[50], q), (a, a), (b, b)];
        let made =
            move_station_between_ends(&station, &[0.5, 0.0, 2.0], &far, Vec3::Z, 20.0, false)
                .unwrap();
        assert!((followed(&made)[50] - q).length() < 1e-9);
        assert!(
            move_station_between_ends(&station, &[0.5], &far[..1], Vec3::Z, 20.0, false).is_err()
        );
    }

    /// Two cubics that go on into one another smoothly, their joint moved along the line between
    /// the outer ends: it stays smooth.
    #[test]
    fn a_smooth_joint_stays_smooth() {
        let cubic = |points: [[f64; 2]; 4]| SectionCurve {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: points.iter().map(|p| [p[0], p[1], 0.0, 1.0]).collect(),
        };
        let station = [
            cubic([[0.0, 0.0], [0.1, 0.3], [0.2, 0.4], [0.3, 0.5]]),
            cubic([[0.3, 0.5], [0.4, 0.6], [0.9, 0.2], [1.0, 0.0]]),
        ];
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let (a, b, p, q) = (v(0.0, 0.0), v(1.0, 0.0), v(0.3, 0.5), v(0.4, 0.5));
        let pairs = [(p, q), (a, a), (b, b)];
        let made =
            move_station_between_ends(&station, &[1.0, 0.0, 2.0], &pairs, Vec3::Z, 1.0, false)
                .unwrap();
        let at = |c: usize, i: usize| v(made[c].points[i][0], made[c].points[i][1]);
        let (before, after) = (at(0, 3) - at(0, 2), at(1, 1) - at(1, 0));
        assert!((at(0, 3) - q).length() < 1e-12 && (at(1, 0) - q).length() < 1e-12);
        let sine = before.cross(after).length() / (before.length() * after.length());
        assert!(sine < 1e-12, "{sine}");
    }

    /// A single arch whose top goes further along the line than its points can slide: the top
    /// always lands, and the arch leans less than the map alone leans it.
    #[test]
    fn a_point_too_far_along_the_line_to_slide_to_still_lands() {
        let arch = SectionCurve {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.5, 1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0, 1.0],
            ],
        };
        let refined = refine_for_rails(&[vec![arch.clone()]], 3).unwrap();
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let far = |station: &[SectionCurve]| {
            let curves: Vec<_> = station.iter().map(|c| plain_of(c).unwrap()).collect();
            let curves: Vec<_> = curves
                .into_iter()
                .map(|c| (c.clone(), c.nurb().unwrap()))
                .collect();
            let x = |t: f64| wire_point(&curves, t).unwrap();
            let along = || (0..=200).map(|i| x(f64::from(i) / 200.0).x);
            let (least, most) = (along().fold(0.0, f64::min), along().fold(0.0, f64::max));
            (x(0.5), least, most)
        };
        for station in [vec![arch], refined.into_iter().flatten().collect()] {
            for x in [0.6, 0.8, 0.95] {
                let pairs = [
                    (v(0.5, 0.5), v(x, 0.5)),
                    (v(0.0, 0.0), v(0.0, 0.0)),
                    (v(1.0, 0.0), v(1.0, 0.0)),
                ];
                let gs = [0.5, 0.0, 1.0];
                let made =
                    move_station_between_ends(&station, &gs, &pairs, Vec3::Z, 1.0, false).unwrap();
                let leant = warp_rail_station(&station, &gs, &pairs, Vec3::Z, 1.0, false).unwrap();
                let ((top, least, most), (_, _, most_leant)) = (far(&made), far(&leant));
                assert!((top - v(x, 0.5)).length() < 1e-9, "{x}: {top:?}");
                assert!(most <= most_leant + 1e-9, "{x}: {most} {most_leant}");
                assert!(least >= -1e-9, "{x}: {least} past the other end");
            }
        }
    }

    #[test]
    fn an_end_stays_when_it_hardly_moves_beside_the_rails() {
        let up = |x: f64, z: f64| (Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, z));
        let rail = [up(5.0, 8.0)];
        let held = |z: f64| ends_held([up(0.0, z), up(9.0, 0.0)], &rail, 1e-6);
        assert_eq!(held(0.0), [1.0, 1.0]);
        assert_eq!(held(2.0), [1.0, 1.0]);
        assert_eq!(held(3.0), [0.5, 1.0]);
        assert_eq!(held(4.0), [0.0, 1.0]);
        assert_eq!(
            ends_held([up(5.0, 0.0), up(9.0, 0.0)], &rail, 1e-6),
            [0.0, 1.0]
        );
        assert_eq!(ends_held([up(0.0, 0.0); 2], &[], 1e-6), [0.0, 0.0]);
    }

    #[test]
    fn an_end_half_held_goes_half_the_way() {
        let (free, plain) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(3.0, 2.0, -1.0));
        assert_eq!(held_end(free, plain, 0.0), free);
        assert_eq!(held_end(free, plain, 0.5), Vec3::new(2.0, 2.0, 1.0));
        assert_eq!(held_end(free, plain, 1.0), plain);
    }

    #[test]
    fn guides_along_one_line_or_at_one_place_fix_no_move() {
        let at = |x: f64, y: f64| (Vec3::new(x, y, 0.0), Vec3::new(x, y + 0.5, 0.0));
        let fixes = |pairs: &[(Point3, Point3)]| guides_fix_a_move(pairs, Vec3::Z, Vec3::Z, 20.0);
        // What it says is what the moves do with the same guides.
        let station = half_circle();
        let gs = [0.0, 0.5, 1.5, 2.0];
        for (pairs, fixed) in [
            (vec![at(0.0, -10.0), at(-10.0, 0.0), at(10.0, 0.0)], true),
            (vec![at(0.0, 0.0), at(-10.0, 0.0), at(10.0, 0.0)], false),
        ] {
            assert_eq!(fixes(&pairs), fixed);
            let made = warp_rail_station(&station, &gs[..3], &pairs, Vec3::Z, 20.0, false);
            assert_eq!(made.is_ok(), fixed);
        }
        let ends = [at(-10.0, 0.0), at(10.0, 0.0)];
        let (up, beside) = (at(0.0, -10.0), at(2.0, -9.0));
        assert!(fixes(&[up, beside, ends[0], ends[1]]));
        assert!(
            !fixes(&[up, up, ends[0], ends[1]]),
            "two rails at one place"
        );
        assert!(fixes(&ends) && fixes(&ends[..1]));
        assert!(!fixes(&[up, up]), "an end where the rail is");
        let onto = [ends[0], (ends[1].0, ends[0].1)];
        assert!(!fixes(&onto), "both land at one place");
    }
}
