use super::*;

#[test]
fn an_arrowhead_points_from_its_leaders_next_point_to_its_tip() {
    assert_eq!(arrow_direction(Vec2::new(10.0, 5.0), Vec2::new(4.0, 5.0)), Some(Vec2::new(1.0, 0.0)));
    let slanted = arrow_direction(Vec2::new(0.0, 0.0), Vec2::new(3.0, 4.0)).unwrap();
    assert!((slanted - Vec2::new(-0.6, -0.8)).len() < 1e-12, "{slanted:?}");
    assert_eq!(arrow_direction(Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)), None, "no length, no direction");
}
