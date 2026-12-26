use super::*;
use cad_geom::circle_points::off_line;

const TOL: f64 = 1e-6;

fn on_circle(centre: Vec2, radius: f64, degrees: &[f64]) -> Vec<Vec2> {
    degrees.iter().map(|d| centre + Vec2::from_angle(d.to_radians()) * radius).collect()
}

#[test]
fn the_circle_through_a_bolt_pattern_is_its_pitch_circle() {
    let centre = Vec2::new(40.0, -12.5);
    for degrees in [&[0.0, 120.0, 240.0][..], &[45.0, 135.0, 225.0, 315.0], &[10.0, 70.0, 130.0, 190.0, 250.0, 310.0], &[0.0, 5.0, 10.0]] {
        let (found, radius) = circle_through(&on_circle(centre, 25.0, degrees), TOL).unwrap();
        assert!(found.dist(centre) < 1e-9 && (radius - 25.0).abs() < 1e-9, "{degrees:?}: {found:?} {radius}");
    }
}

#[test]
fn a_centre_off_the_circle_is_named_never_fitted() {
    let mut points = on_circle(Vec2::new(0.0, 0.0), 25.0, &[0.0, 90.0, 180.0, 270.0]);
    // The first, the farthest from it (the opposite hole) and the moved one make the circle, so
    // the hole left out of the three is the one found off it.
    points[1] += Vec2::new(0.0, 0.1);
    match circle_through(&points, TOL) {
        Err(Off::Circle(i, by)) => assert!(i == 3 && (0.05..0.15).contains(&by), "{i} {by}"),
        other => panic!("{other:?}"),
    }
    let mut near = on_circle(Vec2::new(0.0, 0.0), 25.0, &[0.0, 90.0, 180.0, 270.0]);
    near[3] += Vec2::new(0.0, TOL / 4.0);
    assert!(circle_through(&near, TOL).is_ok(), "within the tolerance");
}

#[test]
fn centres_on_one_line_or_one_point_have_no_circle() {
    let line = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(20.0, TOL / 2.0), Vec2::new(30.0, 0.0)];
    assert_eq!(circle_through(&line, TOL), Err(Off::Line));
    assert_eq!(circle_through(&[Vec2::new(3.0, 4.0); 3], TOL), Err(Off::Line));
    assert_eq!(circle_through(&[], TOL), Err(Off::Line));
}

#[test]
fn the_kernel_off_line_key_and_circle_match_the_old_formulas() {
    // circle_through before it called the kernel: its own unit vector, cross product and circumcentre.
    fn old_circle_through(points: &[Vec2], tol: f64) -> std::result::Result<(Vec2, f64), Off> {
        let a = *points.first().ok_or(Off::Line)?;
        let farthest = |key: &dyn Fn(Vec2) -> f64| points.iter().copied().max_by(|p, q| key(*p).total_cmp(&key(*q))).ok_or(Off::Line);
        let b = farthest(&|p| p.dist(a))? - a;
        let along = b.normalized().ok_or(Off::Line)?;
        let c = farthest(&|p| along.cross(p - a).abs())? - a;
        let d = 2.0 * b.cross(c);
        if along.cross(c).abs() <= tol || d == 0.0 {
            return Err(Off::Line);
        }
        let u = Vec2::new(c.y * b.len2() - b.y * c.len2(), b.x * c.len2() - c.x * b.len2()) / d;
        let (centre, radius) = (a + u, u.len());
        match points.iter().map(|p| (p.dist(centre) - radius).abs()).enumerate().find(|(_, off)| !(*off <= tol)) {
            Some((i, off)) => Err(Off::Circle(i, off)),
            None => Ok((centre, radius)),
        }
    }
    let old_key = |a: Vec2, b: Vec2, p: Vec2| (b - a).normalized().map(|along| along.cross(p - a));
    let new_key = |a: Vec2, b: Vec2, p: Vec2| planar::unit_between([a.x, a.y], [b.x, b.y]).map(|along| off_line(a, Vec2::from(along), p));
    let same = |old: f64, new: f64| (old - new).abs() <= 1e-12 * old.abs().max(new.abs());
    let same_sign = |old: f64, new: f64| (old == 0.0 && new == 0.0) || old.signum() == new.signum();
    let check = |a: Vec2, b: Vec2, p: Vec2| match (old_key(a, b, p), new_key(a, b, p)) {
        (Some(old), Some(new)) => assert!(same(old, new) && same_sign(old, new), "{a:?} {b:?} {p:?}: {old} {new}"),
        (None, None) => {}
        other => panic!("{a:?} {b:?} {p:?}: {other:?}"),
    };

    // The existing cases' points, each with its first point, the farthest from it and every point.
    let moved = |mut points: Vec<Vec2>, i: usize, by: Vec2| {
        points[i] += by;
        points
    };
    let square = || on_circle(Vec2::new(0.0, 0.0), 25.0, &[0.0, 90.0, 180.0, 270.0]);
    let patterns = [&[0.0, 120.0, 240.0][..], &[45.0, 135.0, 225.0, 315.0], &[10.0, 70.0, 130.0, 190.0, 250.0, 310.0], &[0.0, 5.0, 10.0]];
    let mut sets: Vec<Vec<Vec2>> = patterns.iter().map(|degrees| on_circle(Vec2::new(40.0, -12.5), 25.0, degrees)).collect();
    sets.push(moved(square(), 1, Vec2::new(0.0, 0.1)));
    sets.push(moved(square(), 3, Vec2::new(0.0, TOL / 4.0)));
    sets.push(vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(20.0, TOL / 2.0), Vec2::new(30.0, 0.0)]);
    sets.push(vec![Vec2::new(3.0, 4.0); 3]);
    sets.push(on_circle(Vec2::new(0.0, 0.0), 25.0, &[0.0, 120.0, 240.0]));
    for points in &sets {
        let a = points[0];
        let b = points.iter().copied().max_by(|p, q| p.dist(a).total_cmp(&q.dist(a))).unwrap();
        points.iter().for_each(|p| check(a, b, *p));
        match (old_circle_through(points, TOL), circle_through(points, TOL)) {
            (Ok((old_centre, old_radius)), Ok((centre, radius))) => {
                let scale = old_centre.len().max(old_radius);
                assert!(old_centre.dist(centre) <= 1e-12 * scale && same(old_radius, radius), "{points:?}");
            }
            (Err(Off::Circle(old_i, old_by)), Err(Off::Circle(i, by))) => assert!(old_i == i && (old_by - by).abs() <= 1e-12, "{points:?}"),
            (Err(Off::Line), Err(Off::Line)) => {}
            other => panic!("{points:?}: {other:?}"),
        }
    }

    // A point behind `a`, nearly on the line, exactly on it, on both sides, large and small.
    let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
    for p in [(-5.0, 3.0), (-5.0, -3.0), (5.0, 1e-9), (5.0, -1e-9), (5e3, 1e-7), (5.0, 0.0), (-7.0, 0.0), (20.0, 0.0)] {
        check(a, b, Vec2::new(p.0, p.1));
    }
    let (a, b) = (Vec2::new(1.0, 1.0), Vec2::new(4.0, 5.0));
    for p in [(7.0, 9.0), (-2.0, -3.0), (7.0, 9.0 + 1e-12), (7.0, 9.0 - 1e-12), (2.5, 3.0)] {
        check(a, b, Vec2::new(p.0, p.1));
    }
    let (a, b) = (Vec2::new(1e6, -2e6), Vec2::new(1e6 + 300.0, -2e6 + 400.0));
    for p in [(1e6 + 10.0, -2e6 + 50.0), (1e6 - 10.0, -2e6 - 50.0), (1e6 + 600.0, -2e6 + 800.0), (4e6, 2e6)] {
        check(a, b, Vec2::new(p.0, p.1));
    }
    let (a, b) = (Vec2::new(1e-3, 2e-3), Vec2::new(1.5e-3, 2.7e-3));
    for p in [(1.2e-3, 2.9e-3), (1.2e-3, 2.1e-3), (2e-3, 3.4e-3), (0.0, 0.0)] {
        check(a, b, Vec2::new(p.0, p.1));
    }
    // Coincident ends have no line in either.
    check(a, a, b);
}

#[test]
fn hostile_centres_never_make_a_circle() {
    let mut points = on_circle(Vec2::new(0.0, 0.0), 25.0, &[0.0, 120.0, 240.0]);
    for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
        for i in 0..points.len() {
            let keep = points[i];
            points[i] = Vec2::new(bad, keep.y);
            assert!(circle_through(&points, TOL).is_err(), "{bad} at {i}");
            points[i] = keep;
        }
    }
    assert!(circle_through(&points, f64::NAN).is_err(), "a NaN tolerance accepts nothing");
}
