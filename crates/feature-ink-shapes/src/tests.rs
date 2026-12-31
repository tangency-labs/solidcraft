use super::*;
use cad_geom::det;
use cad_geom::vec_geom::Vec3Geom;

fn near(a: Vec3, b: [f64; 3]) {
    let a = [a.x, a.y, a.z];
    assert!(a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-9), "{a:?} != {b:?}");
}

const ALL: [Shape; 4] = [Shape::Line, Shape::Arrow, Shape::Rectangle, Shape::Ellipse];

#[test]
fn a_rectangle_is_four_straight_strokes_round_its_corners() {
    let strokes = strokes(Shape::Rectangle, [1.0, 2.0, 3.0], [11.0, -4.0, 3.0], ShapePlane::default(), 1.0).unwrap();
    assert_eq!(strokes.len(), 4);
    let corners = [[1.0, 2.0, 3.0], [11.0, 2.0, 3.0], [11.0, -4.0, 3.0], [1.0, -4.0, 3.0]];
    for (i, stroke) in strokes.iter().enumerate() {
        assert_eq!(stroke.len(), 2);
        near(stroke[0], corners[i]);
        near(stroke[1], corners[(i + 1) % 4]);
    }
}

#[test]
fn the_far_corner_is_moved_onto_the_plane_through_the_first() {
    let plane = ShapePlane { x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
    let strokes = strokes(Shape::Line, [5.0, 0.0, 0.0], [9.0, 4.0, 6.0], plane, 1.0).unwrap();
    near(strokes[0][1], [5.0, 4.0, 6.0]);
}

#[test]
fn the_second_axis_is_made_square_to_the_first() {
    // A y axis leaning 45° towards x: the shape still lies on the XY plane, square to x.
    let plane = ShapePlane { x_axis: [2.0, 0.0, 0.0], y_axis: [1.0, 1.0, 0.0] };
    let strokes = strokes(Shape::Rectangle, [0.0; 3], [3.0, 4.0, 0.0], plane, 1.0).unwrap();
    near(strokes[1][0], [3.0, 0.0, 0.0]);
    near(strokes[2][0], [3.0, 4.0, 0.0]);
}

#[test]
fn an_ellipse_closes_on_itself_and_lies_on_the_ellipse_in_its_box() {
    let strokes = strokes(Shape::Ellipse, [0.0, 0.0, 0.0], [20.0, 10.0, 0.0], ShapePlane::default(), 1.0).unwrap();
    let [points] = strokes.as_slice() else { panic!("one stroke") };
    assert_eq!(points.len(), ELLIPSE_POINTS + 1);
    assert_eq!(points.first(), points.last());
    // ((x - 10) / 10)² + ((y - 5) / 5)² = 1 for every point.
    assert!(points.iter().all(|p| (det::powi((p.x - 10.0) / 10.0, 2) + det::powi((p.y - 5.0) / 5.0, 2) - 1.0).abs() < 1e-9));
    near(points[0], [20.0, 5.0, 0.0]);
    near(points[ELLIPSE_POINTS / 4], [10.0, 10.0, 0.0]);
}

#[test]
fn an_arrow_has_a_head_of_two_strokes_at_its_tip() {
    // 40 mm long with a 1 mm brush: the head reaches back 10 mm and spreads 5 mm each side.
    let strokes = strokes(Shape::Arrow, [0.0, 0.0, 0.0], [40.0, 0.0, 0.0], ShapePlane::default(), 1.0).unwrap();
    assert_eq!(strokes.len(), 3);
    near(strokes[0][0], [0.0, 0.0, 0.0]);
    near(strokes[0][1], [40.0, 0.0, 0.0]);
    near(strokes[1][0], [30.0, 5.0, 0.0]);
    near(strokes[2][0], [30.0, -5.0, 0.0]);
    assert!(strokes[1..].iter().all(|wing| wing[1] == strokes[0][1]), "both head strokes end on the tip");
}

#[test]
fn an_arrow_head_keeps_to_its_brush_widths_and_to_half_the_arrow() {
    assert_eq!(arrow_head(400.0, 1.0), 12.0, "a long arrow: 12 brush widths");
    assert_eq!(arrow_head(20.0, 1.0), 5.0, "a quarter of the arrow");
    assert_eq!(arrow_head(8.0, 1.0), 3.0, "3 brush widths");
    assert_eq!(arrow_head(4.0, 1.0), 2.0, "never more than half the arrow");
}

#[test]
fn shift_makes_a_square_or_a_circle_from_the_larger_side() {
    let plane = ShapePlane::default();
    for shape in [Shape::Rectangle, Shape::Ellipse] {
        let to = constrained(shape, [1.0, 1.0, 0.0], [5.0, -9.0, 0.0], plane).unwrap();
        near(Vec3::from(to), [11.0, -9.0, 0.0]);
    }
}

#[test]
fn shift_turns_a_line_to_the_nearest_15_degree_step_and_keeps_its_length() {
    let plane = ShapePlane::default();
    // 20° from the x axis, 10 mm long: turned to 15°.
    let (sin, cos) = det::sin_cos(20f64.to_radians());
    let to = constrained(Shape::Arrow, [0.0; 3], [10.0 * cos, 10.0 * sin, 0.0], plane).unwrap();
    let (sin, cos) = det::sin_cos(15f64.to_radians());
    near(Vec3::from(to), [10.0 * cos, 10.0 * sin, 0.0]);
    // Nearly straight down turns straight down, 8.0006 mm long as before.
    near(Vec3::from(constrained(Shape::Line, [2.0, 2.0, 0.0], [2.1, -6.0, 0.0], plane).unwrap()), [2.0, -6.000_624_975_587_844, 0.0]);
}

#[test]
fn a_shape_with_no_size_has_no_strokes() {
    let plane = ShapePlane::default();
    for shape in [Shape::Line, Shape::Arrow] {
        assert_eq!(strokes(shape, [1.0, 1.0, 0.0], [1.0, 1.0, 7.0], plane, 1.0), Err(ShapeError::NoSize), "{shape:?}: its ends meet on the plane");
    }
    for shape in [Shape::Rectangle, Shape::Ellipse] {
        assert_eq!(strokes(shape, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], plane, 1.0), Err(ShapeError::NoSize), "{shape:?}: no height");
    }
}

#[test]
fn a_shape_too_small_for_a_sketch_curve_has_no_strokes() {
    // Its sides pass 1e-9 mm, but neighbouring points of the ellipse lie about 2e-10 mm apart,
    // closer than a sketch keeps the points of a drawn curve.
    let plane = ShapePlane::default();
    assert_eq!(strokes(Shape::Ellipse, [0.0; 3], [2e-9, 2e-9, 0.0], plane, 1.0), Err(ShapeError::NoSize));
    // A 1.5e-9 mm arrow: its shaft passes, but its head strokes are shorter than 1e-9 mm.
    assert_eq!(strokes(Shape::Arrow, [0.0; 3], [1.5e-9, 0.0, 0.0], plane, 1.0), Err(ShapeError::NoSize));
    // Every stroke that does come back keeps the sketch's spacing, closing point included.
    for shape in ALL {
        // From 1e-7 mm: a 1e-8 mm ellipse is itself too small (its points ~7.5e-10 mm apart).
        for size in [1e-7, 1e-3, 1.0, 1e6] {
            let strokes = strokes(shape, [0.0; 3], [size, size * 0.5, 0.0], plane, 1.0).unwrap();
            assert!(strokes.iter().all(|s| s.windows(2).all(|w| w[0].dist(w[1]) >= LEAST_SPACING)), "{shape:?} {size}");
        }
    }
}

#[test]
fn axes_that_are_not_two_directions_are_a_plane_error() {
    let bad = [
        ShapePlane { x_axis: [0.0; 3], y_axis: [0.0, 1.0, 0.0] },
        ShapePlane { x_axis: [1.0, 0.0, 0.0], y_axis: [0.0; 3] },
        ShapePlane { x_axis: [1.0, 0.0, 0.0], y_axis: [-3.0, 0.0, 0.0] },
        ShapePlane { x_axis: [f64::NAN, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] },
    ];
    for plane in bad {
        for shape in ALL {
            assert_eq!(strokes(shape, [0.0; 3], [10.0, 0.0, 0.0], plane, 1.0), Err(ShapeError::Plane), "{plane:?}");
            assert_eq!(constrained(shape, [0.0; 3], [10.0, 0.0, 0.0], plane), Err(ShapeError::Plane), "{plane:?}");
        }
    }
}

#[test]
fn hostile_numbers_are_refused_without_a_panic() {
    let plane = ShapePlane::default();
    for shape in ALL {
        assert_eq!(strokes(shape, [0.0; 3], [f64::MAX, f64::MIN, 0.0], plane, 1.0), Err(ShapeError::OutOfRange));
        assert_eq!(strokes(shape, [0.0; 3], [f64::NAN, 1.0, 0.0], plane, 1.0), Err(ShapeError::OutOfRange));
        assert_eq!(strokes(shape, [2e9, 0.0, 0.0], [1.0, 1.0, 0.0], plane, 1.0), Err(ShapeError::OutOfRange));
        assert!(constrained(shape, [0.0; 3], [f64::MAX, f64::MIN, 0.0], plane).is_err());
        let _ = strokes(shape, [0.0; 3], [5.0, 5.0, 0.0], plane, f64::NAN);
        let _ = strokes(shape, [0.0; 3], [5.0, 5.0, 0.0], plane, -1.0);
    }
}
