use super::*;

#[test]
fn a_bend_note_reads_from_below_or_from_the_right() {
    assert_eq!(reading_way(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)), Some(Vec2::new(1.0, 0.0)));
    assert_eq!(reading_way(Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0)), Some(Vec2::new(1.0, 0.0)), "a line drawn leftwards reads left to right");
    assert_eq!(reading_way(Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0)), Some(Vec2::new(0.0, 1.0)), "a vertical line reads upwards");
    let slanted = reading_way(Vec2::new(3.0, 4.0), Vec2::new(0.0, 0.0)).unwrap();
    assert!((slanted - Vec2::new(0.6, 0.8)).len() < 1e-12, "{slanted:?}");
    assert_eq!(reading_way(Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)), None, "no length, no direction");
}
