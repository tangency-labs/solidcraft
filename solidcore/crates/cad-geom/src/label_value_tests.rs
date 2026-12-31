use cad_values::{Plane, Vec2, Vec3};

use super::{
    enclosing, fitted_scale, line_on_plane, right_aligned, sine_to_plane, smaller_scale, stacked,
    Side, Value,
};
use crate::vec_geom::Vec2Geom as _;
use crate::Aabb2;

fn aabb(x0: f64, y0: f64, x1: f64, y1: f64) -> Aabb2 {
    Aabb2 {
        min: Vec2::new(x0, y0),
        max: Vec2::new(x1, y1),
    }
}

/// A value 10 by 4 with a box 20 by 6 under it, over a part 100 by 50 with its corner at the origin; one unit of
/// the boxes is two of the plane's.
const VALUE: Value = Value {
    size: Vec2 { x: 10.0, y: 4.0 },
    rest: &[Vec2 { x: 20.0, y: 6.0 }],
    stack_gap: 1.0,
    gap: 3.0,
    past_end: 5.0,
    part: Aabb2 {
        min: Vec2 { x: 0.0, y: 0.0 },
        max: Vec2 { x: 100.0, y: 50.0 },
    },
    per: 2.0,
    levels: 3,
};

#[test]
fn boxes_are_stacked_in_order_on_each_side() {
    let (first, sizes) = (
        aabb(0.0, 0.0, 10.0, 4.0),
        [Vec2::new(20.0, 6.0), Vec2::new(8.0, 2.0)],
    );
    let at = |side| stacked(&first, &sizes, side, 1.0);
    assert_eq!(
        at(Side::Below),
        [aabb(0.0, -7.0, 20.0, -1.0), aabb(0.0, -10.0, 8.0, -8.0)]
    );
    assert_eq!(
        at(Side::Above),
        [aabb(0.0, 5.0, 20.0, 11.0), aabb(0.0, 12.0, 8.0, 14.0)]
    );
    assert_eq!(
        at(Side::Right),
        [aabb(11.0, -2.0, 31.0, 4.0), aabb(11.0, -5.0, 19.0, -3.0)]
    );
    assert_eq!(
        at(Side::Left),
        [aabb(-21.0, -2.0, -1.0, 4.0), aabb(-9.0, -5.0, -1.0, -3.0)]
    );
    assert_eq!(enclosing(&at(Side::Left)), aabb(-21.0, -5.0, -1.0, 4.0));
    assert!(enclosing(&[]).is_empty());
    let below = [vec![first], at(Side::Below)].concat();
    assert_eq!(
        right_aligned(&below),
        [
            first,
            aabb(-10.0, -7.0, 10.0, -1.0),
            aabb(2.0, -10.0, 10.0, -8.0)
        ]
    );
    assert!(right_aligned(&[]).is_empty());
}

/// Every place of a length keeps its boxes off the part, further out from level to level, on both sides of it.
#[test]
fn a_length_stands_in_levels_beyond_the_part() {
    let places = VALUE.beside_length([Vec2::new(20.0, 10.0), Vec2::new(60.0, 10.0)], Vec2::X);
    assert_eq!(places.len(), 2 * 3 * 2 * 5);
    for place in &places {
        let whole = enclosing(&place.boxes);
        // In the plane's units about the value's place.
        let (low, high) = (
            place.at.y + whole.min.y * VALUE.per,
            place.at.y + whole.max.y * VALUE.per,
        );
        assert!(low >= 50.0 + 3.0 || high <= -3.0, "{place:?}");
    }
    let middle = places.iter().find(|p| p.at.y > 0.0).unwrap();
    assert_eq!(middle.at.x, 40.0, "in the middle of its line first");
    let past = places.iter().map(|p| p.at.x).fold(f64::MIN, f64::max);
    // Past the end at 60: the gap, what is past an end, and half the value to its left.
    assert_eq!(past, 60.0 + (5.0 + 3.0 + 5.0) * 2.0);
}

/// Out from a corner: from the nearest distance on and from beyond the part on, the boxes away from the corner.
#[test]
fn an_angle_stands_further_and_further_out() {
    let places = VALUE.along_direction(Vec2::ZERO, std::f64::consts::FRAC_PI_2, 30.0);
    assert_eq!(places.len(), 6);
    assert!((places[0].at - Vec2::new(0.0, 30.0)).length() < 1e-9 && places[0].reach == 0.0);
    // The part's upper edge, two gaps and half the value's height.
    assert!(
        (places[1].at.y - (50.0 + (6.0 + 2.0) * 2.0)).abs() < 1e-9,
        "{:?}",
        places[1]
    );
    assert!(places.iter().all(|p| p.boxes[1].min.y > p.boxes[0].max.y));
    let empty = Value {
        part: Aabb2::EMPTY,
        ..VALUE
    };
    assert!(empty
        .along_direction(Vec2::ZERO, 0.3, 30.0)
        .iter()
        .all(|p| p.at.is_finite() && p.reach.is_finite()));
}

#[test]
fn a_part_is_drawn_smaller_the_more_labels_there_are_down_to_a_third() {
    let (part, window) = (Vec2::new(100.0, 50.0), Vec2::new(200.0, 100.0));
    let scale = |labels: usize| {
        fitted_scale(
            part,
            window,
            0.8,
            std::iter::repeat_n(Vec2::new(17.0, 7.0), labels),
            3.0,
            0.5,
        )
    };
    assert_eq!(scale(0), 1.6);
    assert!(scale(10) < scale(0) && scale(20) < scale(10));
    assert!((scale(1000) - 1.6 / 3.0).abs() < 1e-12);
    assert!(fitted_scale(Vec2::ZERO, window, 0.8, std::iter::empty(), 3.0, 0.5).is_finite());
    // A wide box and four gaps on either side of a part that would fill the window's width.
    let long = Vec2::new(100.0, 5.0);
    let one = |wide: f64| {
        fitted_scale(
            long,
            window,
            0.8,
            std::iter::once(Vec2::new(wide, 7.0)),
            3.0,
            1.0,
        )
    };
    assert_eq!((one(48.0), one(500.0)), (0.8, 0.5));
}

/// The part gives way until all of it goes in, a step at a time, and not when there is room.
#[test]
fn a_part_gives_way_to_what_is_laid_out_around_it() {
    let (part, window) = (Vec2::new(100.0, 50.0), Vec2::new(200.0, 100.0));
    let smaller = |x: f64, y: f64| smaller_scale(part, Vec2::new(x, y), window, 1.6, 0.5);
    assert_eq!(smaller(200.0, 100.0), None);
    // Boxes 60 wide in all leave it 140 of the 200, and 40 high in all 60 of the 100.
    assert_eq!(smaller(220.0, 100.0), Some(1.4));
    assert_eq!(smaller(220.0, 120.0), Some(1.2));
    assert_eq!(smaller(400.0, 100.0), Some(0.8));
    assert_eq!(
        smaller_scale(Vec2::ZERO, Vec2::new(400.0, 400.0), window, 1.6, 0.5),
        None
    );
}

#[test]
fn a_line_meets_a_plane_where_it_goes_through() {
    let plane = Plane {
        origin: Vec3::new(1.0, 2.0, 3.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let at = line_on_plane(&plane, Vec3::new(11.0, 7.0, 3.0), Vec3::new(-1.0, 0.0, 0.0)).unwrap();
    assert_eq!(at, Vec2::new(5.0, 0.0));
    assert_eq!(
        line_on_plane(&plane, Vec3::new(11.0, 7.0, 3.0), Vec3::new(0.0, 1.0, 0.0)),
        None
    );
    assert_eq!(sine_to_plane(&plane, Vec3::new(-1.0, 0.0, 0.0)), 1.0);
    assert_eq!(sine_to_plane(&plane, Vec3::new(0.0, 1.0, 0.0)), 0.0);
}
