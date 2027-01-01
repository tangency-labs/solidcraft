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
    assert!(datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), f64::NAN, 0.25).is_none());
    assert!(datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0), 2.5, 0.25).is_none(), "the box on the line itself");
}

/// #31808: a box close to its line keeps the triangle that shows what it names. The leader is what
/// is left between the apex and the box, and none when the triangle reaches the box; nearer than
/// the triangle's height, the triangle is as high as the room there is.
#[test]
fn a_datum_triangle_close_to_its_box_is_kept() {
    let corners = |items: &[Item]| -> Vec<Vec2> {
        let Some(Item::Fill { region }) = items.first() else { panic!("a filled triangle first") };
        assert!(region.outer.signed_area() > 0.0, "anticlockwise");
        region.outer.segs.iter().map(|s| s.start()).collect()
    };
    let leader = |items: &[Item]| -> Option<(Vec2, Vec2)> {
        items.iter().find_map(|item| match item {
            Item::Stroke { path, .. } => path.first().map(|s| (s.start(), s.end())),
            _ => None,
        })
    };
    let full = vec![Vec2::new(2.5, 0.0), Vec2::new(0.0, 2.5), Vec2::new(-2.5, 0.0)];
    // 4 mm away, within twice the triangle: the whole triangle and the 1.5 mm of leader left.
    let near = datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0), 2.5, 0.25).unwrap();
    assert_eq!(corners(&near), full);
    assert_eq!(leader(&near), Some((Vec2::new(0.0, 2.5), Vec2::new(0.0, 4.0))));
    // The triangle's height away: the triangle touches the box and there is no leader.
    let touching = datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 2.5), 2.5, 0.25).unwrap();
    assert_eq!(corners(&touching), full);
    assert_eq!(leader(&touching), None);
    // Nearer still: the same base, the apex at the box.
    let low = datum_triangle(Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 2.5, 0.25).unwrap();
    assert_eq!(corners(&low), vec![Vec2::new(2.5, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-2.5, 0.0)]);
    assert_eq!(leader(&low), None);
}

/// #31808: a triangle beside a corner of its box points at the corner, not through the box at the
/// middle of its side; with room for a leader the leader leaves the side as before.
#[test]
fn a_datum_triangle_beside_a_corner_points_at_the_corner() {
    let (min, max) = (Vec2::new(0.0, 0.0), Vec2::new(7.0, 7.0));
    let side = Vec2::new(0.0, 3.5);
    assert_eq!(datum_box_point(min, max, Vec2::new(-0.1, 7.1), side, 2.5), Vec2::new(0.0, 7.0));
    assert_eq!(datum_box_point(min, max, Vec2::new(-3.0, 6.0), side, 2.5), Vec2::new(0.0, 6.0));
    assert_eq!(datum_box_point(min, max, Vec2::new(3.0, -2.0), Vec2::new(3.0, 0.0), 2.5), Vec2::new(3.0, 0.0));
    assert_eq!(datum_box_point(min, max, Vec2::new(-10.0, 9.0), side, 2.5), side, "far enough for a leader");
    assert_eq!(datum_box_point(max, min, Vec2::new(-0.1, 7.1), side, 2.5), side, "a box turned inside out");
    // Each corner of the triangle is outside the box or on its outline.
    let at = Vec2::new(-0.1, 7.1);
    let items = datum_triangle(at, datum_box_point(min, max, at, side, 2.5), 2.5, 0.25).unwrap();
    let Some(Item::Fill { region }) = items.first() else { panic!("a filled triangle first") };
    for seg in &region.outer.segs {
        let p = seg.start();
        assert!(p.x <= 1e-9 || p.y >= 7.0 - 1e-9, "{p:?} is inside the box");
    }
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
