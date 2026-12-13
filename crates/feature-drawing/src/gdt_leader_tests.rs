use super::*;
use solidcraft_math::{Loop2Geom, Seg2Geom};

#[test]
fn a_leader_drops_square_onto_a_straight_line_and_keeps_off_its_ends() {
    let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
    let middle = Vec2::new(5.0, 0.0);
    assert_eq!(foot_on_line(a, b, middle, Vec2::new(3.0, 7.0), 0.05), Some(Vec2::new(3.0, 0.0)));
    assert_eq!(foot_on_line(a, b, middle, Vec2::new(-4.0, 7.0), 0.05), Some(Vec2::new(0.5, 0.0)));
    assert_eq!(foot_on_line(a, b, Vec2::new(5.0, 1.0), Vec2::new(3.0, 7.0), 0.05), None, "a curved piece");
    assert_eq!(foot_on_line(a, a, a, Vec2::new(3.0, 7.0), 0.05), None);
}

#[test]
fn a_datum_triangle_sits_on_its_line_and_points_at_its_box() {
    let items = datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), 2.5, 0.25).unwrap();
    let Some(Item::Fill { region }) = items.first() else { panic!("a filled triangle first") };
    let corners: Vec<Vec2> = region.outer.segs.iter().map(|s| s.start()).collect();
    assert_eq!(corners, vec![Vec2::new(2.5, 0.0), Vec2::new(0.0, 2.5), Vec2::new(-2.5, 0.0)]);
    assert!(region.outer.signed_area() > 0.0, "anticlockwise");
    assert!(datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0), 2.5, 0.25).is_none(), "too close to its box");
    assert!(datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), f64::NAN, 0.25).is_none());
}

/// #31806: a datum on a dimension takes the point of its dimension lines nearest its box.
#[test]
fn a_datum_on_a_dimension_takes_the_nearest_point_of_its_dimension_lines() {
    let line = vec![Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 5.0)];
    let lines = [line, vec![Vec2::new(0.0, 20.0), Vec2::new(10.0, 20.0)]];
    assert_eq!(foot_on_dimension(&lines, Vec2::new(4.0, 3.0)), Some(Vec2::new(4.0, 0.0)));
    assert_eq!(foot_on_dimension(&lines, Vec2::new(14.0, 3.0)), Some(Vec2::new(10.0, 3.0)), "on a later piece of a run");
    assert_eq!(foot_on_dimension(&lines, Vec2::new(4.0, 16.0)), Some(Vec2::new(4.0, 20.0)), "on the nearer line");
    assert_eq!(foot_on_dimension(&lines, Vec2::new(-6.0, 1.0)), Some(Vec2::new(0.0, 0.0)), "past an end, the end");
    let point = Vec2::new(3.0, 3.0);
    assert_eq!(foot_on_dimension(&[vec![point, point], vec![point], Vec::new()], Vec2::new(4.0, 7.0)), None, "no piece with length");
    assert_eq!(foot_on_dimension(&[], Vec2::new(4.0, 7.0)), None);
    assert_eq!(foot_on_dimension(&lines, Vec2::new(f64::NAN, 7.0)), None);
}
