use super::*;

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
