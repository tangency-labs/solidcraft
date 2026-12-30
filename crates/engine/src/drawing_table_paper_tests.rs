use solidcraft_doc::drawing::SheetComponent;
use solidcraft_doc::drawing::table::PartsList;
use solidcraft_geom::cell::Content;
use solidcraft_geom::table::Heading;

use super::*;

const SPACE: Aabb2 = Aabb2 { min: Vec2 { x: 10.0, y: 10.0 }, max: Vec2 { x: 410.0, y: 287.0 } };
const ROOM: Room = Room { space: SPACE, block: None };

/// Each way of naming a place gives the corner worked out by hand: a table 100 by 50 in a space from
/// (10, 10) to (410, 287). The point given back is the right end of the heading's outer edge, so a
/// table with its heading at the bottom names its lower right.
#[test]
fn a_tables_place_gives_its_corner() {
    let size = Vec2::new(100.0, 50.0);
    let anchor = |corner, offset_mm| Place::Anchor { corner, offset_mm };
    for (place, top_right) in [
        (anchor(Corner::TopRight, [0.0, 0.0]), [410.0, 287.0]),
        (anchor(Corner::TopLeft, [0.0, 0.0]), [110.0, 287.0]),
        (anchor(Corner::BottomRight, [0.0, 0.0]), [410.0, 60.0]),
        (anchor(Corner::BottomLeft, [0.0, 0.0]), [110.0, 60.0]),
        (anchor(Corner::TopRight, [-5.0, -7.0]), [405.0, 280.0]),
        (Place::At([20.0, 200.0]), [120.0, 200.0]),
    ] {
        let [x, y] = top_right;
        assert_eq!(corner_of(&place, None, Heading::Top, size, ROOM), Vec2::new(x, y), "{place:?}");
        assert_eq!(corner_of(&place, None, Heading::Bottom, size, ROOM), Vec2::new(x, y - 50.0), "{place:?}");
    }
}

/// A table on a corner of the title block, worked out by hand for a table 100 by 50 and a block from
/// (230, 10) to (410, 66): the table's corner on the block's top right or bottom left. Without a
/// block it is anchored to that corner of the space.
#[test]
fn a_tables_corner_goes_on_the_title_blocks() {
    let size = Vec2::new(100.0, 50.0);
    let block = Aabb2 { min: Vec2::new(230.0, 10.0), max: Vec2::new(410.0, 66.0) };
    let with_block = Room { space: SPACE, block: Some(block) };
    let (top_right, bottom_left) = (BlockPoint::TopRight, BlockPoint::BottomLeft);
    for (room, point, corner, offset_mm, right_top) in [
        (with_block, top_right, Corner::BottomRight, [0.0, 0.0], [410.0, 116.0]),
        (with_block, top_right, Corner::BottomLeft, [0.0, 0.0], [510.0, 116.0]),
        (with_block, top_right, Corner::TopRight, [0.0, 0.0], [410.0, 66.0]),
        (with_block, top_right, Corner::TopLeft, [0.0, 0.0], [510.0, 66.0]),
        (with_block, bottom_left, Corner::BottomRight, [0.0, 0.0], [230.0, 60.0]),
        (with_block, bottom_left, Corner::TopLeft, [0.0, 0.0], [330.0, 10.0]),
        (with_block, top_right, Corner::BottomRight, [-5.0, 2.0], [405.0, 118.0]),
        (ROOM, top_right, Corner::BottomRight, [0.0, 0.0], [410.0, 60.0]),
        (ROOM, bottom_left, Corner::TopLeft, [0.0, 0.0], [110.0, 287.0]),
    ] {
        let place = Place::OnTitleBlock { point, corner, offset_mm };
        let [x, y] = right_top;
        assert_eq!(corner_of(&place, None, Heading::Top, size, room), Vec2::new(x, y), "{place:?} {room:?}");
        assert_eq!(corner_of(&place, None, Heading::Bottom, size, room), Vec2::new(x, y - 50.0), "{place:?} {room:?}");
    }
}

/// Only a column that shows a mass makes a list weigh its parts: a field named like it in other text
/// doesn't, and neither does a list without one.
#[test]
fn only_a_mass_column_weighs_a_list() {
    let design = SheetComponent { source: 1, component: 0 };
    let list = PartsList {
        of: design,
        view: Default::default(),
        group: Default::default(),
        fold: false,
        purchased_contents: false,
        mass: Default::default(),
        hardware: false,
    };
    let mut table = Kind::PartsList(list).default_table();
    assert!(shows_mass(&table), "the default list shows a mass");
    table.columns.retain(|column| column.name != "mass");
    assert!(!shows_mass(&table));
    if let Some(column) = table.columns.first_mut() {
        column.content = Content(vec![Part::Text("mass".into())]);
    }
    assert!(!shows_mass(&table), "the word alone");
    assert!(!shows_mass(&Kind::Revision.default_table()));
}
