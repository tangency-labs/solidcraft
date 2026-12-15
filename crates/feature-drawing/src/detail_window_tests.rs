use super::*;

/// The windows of `a_circular_detail_lands_where_worked_by_hand` and
/// `a_rectangular_detail_maps_its_corners` (crates/geom) as clips: the same shapes, in sheet
/// millimetres.
#[test]
fn detail_windows_convert_to_clips_in_sheet_millimetres() {
    let circle = Shape::Circle { centre: Vec2::new(300.0, 100.0), radius: 10.0 };
    assert_eq!(to_clip(circle), Clip::Circle { center: Vec2::new(300.0, 100.0), radius: 10.0 });
    let rect = Shape::Rectangle(Aabb2 { min: Vec2::new(-50.0, 30.0), max: Vec2::new(150.0, 90.0) });
    assert_eq!(to_clip(rect), Clip::Rect { min: Vec2::new(-50.0, 30.0), max: Vec2::new(150.0, 90.0) });
}

/// A moved clip is the same shape `by` further on: both corners of a rectangle, a circle's centre
/// and not its radius.
#[test]
fn a_moved_clip_is_its_shape_moved() {
    let by = Vec2::new(300.0, -100.0);
    let rect = Clip::Rect { min: Vec2::new(-5.0, -5.0), max: Vec2::new(5.0, 10.0) };
    assert_eq!(moved(rect, by), Clip::Rect { min: Vec2::new(295.0, -105.0), max: Vec2::new(305.0, -90.0) });
    let circle = Clip::Circle { center: Vec2::new(1.0, 2.0), radius: 10.0 };
    assert_eq!(moved(circle, by), Clip::Circle { center: Vec2::new(301.0, -98.0), radius: 10.0 });
}
