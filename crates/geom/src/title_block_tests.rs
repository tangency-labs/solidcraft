use crate::prelude::*;
use serde_json::json;

use super::*;
use crate::bspline::tests::Lcg;
use crate::cell::{CellAlign, DESCENDER_OF_CAP, Format, HAlign, PADDING_MM, Part, Source, Warning, place_lines};
use crate::drawing_sheet::{DrawingBorderProfile, Orientation, PaperSize, Sheet, SheetSize};
use crate::paper::{Item, ObjectKind};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Aabb2 {
    Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) }
}

fn field(source: Source, key: &str) -> Part {
    Part::Field { source, key: key.to_string(), format: Format::default() }
}

fn text(cap_mm: f64, align: CellAlign, fit: Fit, parts: Vec<Part>) -> CellKind {
    CellKind::Text(TextCell { content: Content(parts), cap_mm, align, fit, image: None, mass_unit: None, date_format: false, qr_code: false })
}

fn sheet_layout(profile: &DrawingBorderProfile, size: PaperSize, orientation: Orientation) -> SheetLayout {
    profile.layout(&Sheet::standard(size, orientation)).unwrap()
}

fn iso(size: PaperSize, orientation: Orientation) -> SheetLayout {
    sheet_layout(&DrawingBorderProfile::iso(), size, orientation)
}

fn filing(size: PaperSize, orientation: Orientation) -> SheetLayout {
    sheet_layout(&DrawingBorderProfile { filing_margin: true, ..DrawingBorderProfile::iso() }, size, orientation)
}

fn cell_named<'a>(block: &TitleBlock, layout: &'a TitleBlockLayout, name: &str) -> &'a CellLayout {
    let i = block.cells.iter().position(|c| c.name == name).unwrap();
    &layout.cells[i]
}

/// `a` and `b` within 1e-9 mm at both corners.
fn near(a: Aabb2, b: Aabb2) -> bool {
    a.min.dist(b.min) < 1e-9 && a.max.dist(b.max) < 1e-9
}

/// `cell`'s rectangle placed at `corner`, inside its lines by the module's rule worked out by hand:
/// half the 0.7 mm outline on the block's edges, half the 0.35 mm cell line inside.
fn inside(cell: &Cell, corner: Vec2) -> Aabb2 {
    let [x0, y0, x1, y1] = cell.rect_mm;
    let half = |outline: bool| if outline { 0.35 } else { 0.175 };
    Aabb2 {
        min: corner + Vec2::new(x0 + half(x0 == -180.0), y0 + half(y0 == 0.0)),
        max: corner + Vec2::new(x1 - half(x1 == 0.0), y1 - half(y1 == 61.0)),
    }
}

fn text_of(cell: &Cell) -> &TextCell {
    match &cell.kind {
        CellKind::Text(text) => text,
        CellKind::ProjectionSymbol => panic!("{} has no text", cell.name),
    }
}

#[test]
fn the_built_in_geometry_validates_and_its_cells_tile_the_block() {
    for (block, cells, size_mm) in [(default_block(), 16, Vec2::new(170.0, 45.0)), (iso_7200_block(), 19, Vec2::new(180.0, 61.0))] {
        tiled(&block, cells, size_mm);
    }
}

/// `block` is valid, `size_mm` large and covered by its `cells` cells, each with room for its value.
fn tiled(block: &TitleBlock, cells: usize, size_mm: Vec2) {
    block.validate().unwrap();
    assert_eq!((block.cells.len(), block.size_mm), (cells, size_mm));
    let area: f64 = block.cells.iter().map(|c| c.rect(Vec2::ZERO).size()).map(|s| s.x * s.y).sum();
    assert!((area - size_mm.x * size_mm.y).abs() < 1e-9, "{area}");
    // Each text cell's value box holds one line of its cap height, centred, its descenders above the
    // lines' inner edge.
    for cell in &block.cells {
        let room = cell.value_box(block.inside_lines(cell, cell.rect(Vec2::ZERO))).size();
        if let CellKind::Text(text) = &cell.kind {
            let below = (room.y - text.cap_mm) / 2.0 + PADDING_MM;
            assert!(text.cap_mm <= room.y && text.cap_mm * DESCENDER_OF_CAP <= below, "{}: {} in {room:?}", cell.name, text.cap_mm);
        }
    }
}

/// The built-in block (#22084), cell by cell: the title is what the documented component is called, the
/// reference the drawing's file, both 3.5 mm high on the bottom row, and only the date's cell prints a
/// format. None of the cells it leaves out is there.
#[test]
fn the_built_in_blocks_cells() {
    let block = default_block();
    let names: Vec<&str> = block.cells.iter().map(|c| c.name.as_str()).collect();
    let expected = [
        "title",
        "reference",
        "document_type",
        "created_by",
        "approved_by",
        "date_of_issue",
        "language",
        "sheet",
        "material",
        "finish",
        "mass",
        "scale",
        "units",
        "legal_owner",
        "general_tolerances",
        "projection",
    ];
    assert_eq!(names, expected);
    let cell = |name: &str| text_of(block.cells.iter().find(|c| c.name == name).unwrap());
    assert_eq!(cell("title").content, Content(vec![field(Source::Component, "title")]));
    assert_eq!(cell("reference").content, Content(vec![field(Source::Drawing, "file_name")]));
    assert_eq!(cell("general_tolerances").content, Content(Vec::new()));
    assert_eq!(cell("document_type").content, Content(Vec::new()));
    for shown in &block.cells {
        let label = shown.label.as_ref().unwrap();
        assert_eq!((label.cap_mm, label.align), (1.8, CellAlign::Start), "{}", shown.name);
        assert_eq!(label.text, PaperText::built_in(&format!("drawing.paper.cell.{}", shown.name)));
        let CellKind::Text(text) = &shown.kind else { continue };
        assert_eq!(text.cap_mm, if ["title", "reference"].contains(&shown.name.as_str()) { 3.5 } else { 2.5 }, "{}", shown.name);
        assert_eq!(text.date_format, shown.name == "date_of_issue", "{}", shown.name);
    }
}

/// The built-in block on the smallest sheets and A3, in the drawing border's lower-right corner: two
/// lines of general tolerances and of the legal owner fit their cells and a third doesn't, and the
/// projection cell holds the 3.5 mm symbol. A5 upright is too narrow for it, as for the ISO 7200 one.
#[test]
fn the_built_in_block_fits_its_sheets_and_two_lines_of_tolerances() {
    let block = default_block();
    for (size, orientation) in [
        (PaperSize::A4, Orientation::Portrait),
        (PaperSize::A4, Orientation::Landscape),
        (PaperSize::A3, Orientation::Landscape),
        (PaperSize::A5, Orientation::Landscape),
    ] {
        let sheet = iso(size, orientation);
        let layout = block.layout(&sheet).unwrap();
        let corner = Vec2::new(sheet.drawing_border.max.x, sheet.drawing_border.min.y);
        assert!(near(layout.outline, rect(corner.x - 170.0, corner.y, corner.x, corner.y + 45.0)), "{size:?}: {:?}", layout.outline);
        assert_eq!(cell_named(&block, &layout, "projection").symbol_mm, Some(3.5), "{size:?}");
        for name in ["legal_owner", "general_tolerances"] {
            let text = text_of(block.cells.iter().find(|c| c.name == name).unwrap());
            let room = cell_named(&block, &layout, name).value_box;
            let place = |n| place_lines(room, n, text.cap_mm, text.cap_mm * 2355.0 / 1409.0, HAlign::Left, text.fit.wrap).unwrap().1;
            assert_eq!((place(2), place(3)), (None, Some(Warning::Height)), "{name} on {size:?}");
        }
    }
    assert!(block.layout(&iso(PaperSize::A5, Orientation::Portrait)).is_err());
}

/// The compact block is the old built-in block exactly (#20126): 180 x 49 mm with its twelve cells, as
/// the first release with a built-in block wrote them, and the ISO 7200 block is that block with
/// its row above it.
#[test]
fn the_compact_block_is_the_iso_7200_blocks_lower_twelve_cells() {
    let compact = compact_block();
    compact.validate().unwrap();
    let field = |source, key: &str| Part::Field { source, key: key.into(), format: Format::default() };
    let sheet = vec![field(Source::Sheet, "number"), Part::Text("/".into()), field(Source::Sheet, "count")];
    // Each cell as the first built-in block had it: name, rectangle, label, the text it reads (none:
    // empty), its cap height and its alignment.
    let old: [(&str, [f64; 4], &str, Option<Vec<Part>>, f64, CellAlign); 12] = [
        ("title", [-180.0, 0.0, -68.0, 14.0], "Title", Some(vec![field(Source::Component, "name")]), 5.0, CellAlign::Start),
        (
            "identification_number",
            [-68.0, 0.0, 0.0, 14.0],
            "Identification number",
            Some(vec![field(Source::Drawing, "number")]),
            5.0,
            CellAlign::Left,
        ),
        ("created_by", [-180.0, 14.0, -121.0, 24.0], "Created by", Some(vec![field(Source::Revision, "designer")]), 3.5, CellAlign::Start),
        ("approved_by", [-121.0, 14.0, -62.0, 24.0], "Approved by", Some(vec![field(Source::Revision, "checker")]), 3.5, CellAlign::Start),
        ("date_of_issue", [-62.0, 14.0, -30.0, 24.0], "Date of issue", Some(vec![field(Source::Revision, "date")]), 3.5, CellAlign::Left),
        ("sheet", [-30.0, 14.0, 0.0, 24.0], "Sheet", Some(sheet), 3.5, CellAlign::Centre),
        ("material", [-180.0, 24.0, -100.0, 34.0], "Material", Some(vec![field(Source::Component, "material")]), 3.5, CellAlign::Start),
        // The part's `finish` key, which shows a free property of that name when the part has no finish
        // of its own, so a design from before shows the same text (#20114).
        ("finish", [-100.0, 24.0, -30.0, 34.0], "Finish", Some(vec![field(Source::Component, "finish")]), 3.5, CellAlign::Start),
        ("mass", [-30.0, 24.0, 0.0, 34.0], "Mass", Some(vec![field(Source::Component, "mass")]), 3.5, CellAlign::Centre),
        ("legal_owner", [-180.0, 34.0, -100.0, 49.0], "Legal owner", Some(vec![field(Source::Drawing, "organization")]), 3.5, CellAlign::Start),
        ("general_tolerances", [-100.0, 34.0, -30.0, 49.0], "General tolerances", Some(Vec::new()), 2.5, CellAlign::Start),
        ("projection", [-30.0, 34.0, 0.0, 49.0], "Projection", None, 0.0, CellAlign::Left),
    ];
    assert_eq!((compact.size_mm, compact.outline_line_mm, compact.cell_line_mm, compact.cells.len()), (Vec2::new(180.0, 49.0), 0.7, 0.35, 12));
    for (cell, (name, rect_mm, label, content, cap_mm, align)) in compact.cells.iter().zip(old) {
        assert_eq!((cell.name.as_str(), cell.rect_mm), (name, rect_mm));
        // Its label is the built-in message named after it, which prints `label` in English.
        let built_in = PaperText::built_in(&format!("drawing.paper.cell.{name}"));
        assert_eq!(cell.label, Some(Label { text: built_in, cap_mm: 2.5, align: CellAlign::Start }), "{name}: {label}");
        match (&cell.kind, content) {
            (CellKind::Text(text), Some(content)) => assert_eq!((&text.content.0, text.cap_mm, text.align), (&content, cap_mm, align), "{name}"),
            (CellKind::ProjectionSymbol, None) => {}
            _ => panic!("{name}: the wrong kind of cell"),
        }
    }
    // It lays out where the old block did, on A3 from (230, 10) to (410, 59), and it is the ISO 7200
    // block's lower twelve cells.
    assert_eq!(compact.layout(&iso(PaperSize::A3, Orientation::Landscape)).unwrap().outline, rect(230.0, 10.0, 410.0, 59.0));
    assert_eq!(compact.cells[..], iso_7200_block().cells[..12]);
}

/// ISO 7200's fields for a drawing sent to a shop (#20121): scale, document type, status, language,
/// revision and department, in a row above the rest. The scale, the language and the revision are
/// read, the other three are the shop's own text; each cell keeps its label's room, on A4 and A3.
#[test]
fn the_iso_7200_block_has_its_cells_above_the_rest() {
    let block = iso_7200_block();
    let content = |name: &str| text_of(block.cells.iter().find(|c| c.name == name).unwrap()).content.0.clone();
    assert_eq!(content("scale"), [field(Source::Sheet, "scale")]);
    assert_eq!(content("language"), [field(Source::Drawing, "language")]);
    assert_eq!(content("revision"), [field(Source::Revision, "revision")]);
    assert_eq!(content("units"), [field(Source::Drawing, "units")]);
    for typed in ["document_type", "document_status", "department"] {
        assert!(content(typed).is_empty(), "{typed}");
    }
    // Each label is the built-in message named after its cell, which prints Scale, Document type, Document status,
    // Lang., Revision, Dimensions in and Department in English (#19884).
    let names = ["scale", "document_type", "document_status", "language", "revision", "units", "department"];
    let labels: Vec<_> =
        names.map(|name| block.cells.iter().find(|c| c.name == name).and_then(|c| c.label.as_ref()).map(|l| l.text.clone())).into_iter().collect();
    let expected = names.map(|name| Some(PaperText::built_in(&format!("drawing.paper.cell.{name}"))));
    assert_eq!(labels, expected);
    // All seven lie in the row from 49 to 61 mm, side by side across the block.
    let mut row: Vec<[f64; 4]> = block.cells.iter().filter(|c| c.rect_mm[1] == 49.0).map(|c| c.rect_mm).collect();
    row.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(row.len(), 7);
    assert!(row.iter().all(|r| r[3] == 61.0));
    assert_eq!((row[0][0], row[6][2]), (-180.0, 0.0));
    assert!(row.windows(2).all(|w| w[0][2] == w[1][0]));
    // Each lays out on A4 upright and A3 flat, with its label above a value box of its own.
    for sheet in [iso(PaperSize::A4, Orientation::Portrait), iso(PaperSize::A3, Orientation::Landscape)] {
        let layout = block.layout(&sheet).unwrap();
        for name in ["scale", "document_type", "document_status", "language", "revision", "units", "department"] {
            let placed = cell_named(&block, &layout, name);
            assert!(placed.label_at.is_some() && placed.value_box.size().x >= 8.0, "{name}: {placed:?}");
        }
    }
}

#[test]
fn on_a3_landscape_the_block_sits_on_the_drawing_borders_lower_right_corner() {
    let (block, sheet) = (iso_7200_block(), iso(PaperSize::A3, Orientation::Landscape));
    let layout = block.layout(&sheet).unwrap();
    assert_eq!(layout.outline, rect(230.0, 10.0, 410.0, 71.0));
    assert_eq!(layout.outline.size().x, 180.0);
    assert_eq!((layout.outline_line_mm, layout.cell_line_mm), (0.7, 0.35));
    assert_eq!(layout.cells.len(), 19);
    // The title cell, on the outline at its left and bottom (0.35 mm in), a cell line at its right
    // and top (0.175 in): its label's baseline 1 + 2.5 mm below its top's inner edge, its value box
    // 1 mm in from the lines' inner edges and 1 mm under the label.
    let title = cell_named(&block, &layout, "title");
    assert_eq!(title.rect, rect(230.0, 10.0, 342.0, 24.0));
    assert!(title.label_at.is_some_and(|at| at.dist(Vec2::new(231.35, 20.325)) < 1e-9), "{:?}", title.label_at);
    assert!(near(title.value_box, rect(231.35, 11.35, 340.825, 19.325)), "{:?}", title.value_box);
    let (at, warning) = place_lines(title.value_box, 1, 5.0, 8.0, HAlign::Left, false).unwrap();
    assert!(at.dist(Vec2::new(231.35, 12.8375)) < 1e-9 && warning.is_none(), "{at:?}");
    // The projection cell, on the outline at its right, a cell line at its top.
    let projection = cell_named(&block, &layout, "projection");
    assert_eq!(projection.rect, rect(380.0, 44.0, 410.0, 59.0));
    assert!(projection.label_at.is_some_and(|at| at.dist(Vec2::new(381.175, 55.325)) < 1e-9), "{:?}", projection.label_at);
    assert!(near(projection.value_box, rect(381.175, 45.175, 408.65, 54.325)), "{:?}", projection.value_box);
    // A cell without a label gives its value the whole cell inside its lines, padded.
    let mut bare = block.clone();
    bare.cells[0].label = None;
    let title = bare.layout(&sheet).unwrap().cells[0];
    assert!(title.label_at.is_none() && near(title.value_box, rect(231.35, 11.35, 340.825, 22.825)), "{:?}", title.value_box);
}

/// Padding is measured from a line's inner edge: a 3 mm outline moves the title's text 1.5 mm in
/// from where a hairline puts it, so the line never covers it. The drawing border's line is a
/// hairline too, so only the outline moves the text.
#[test]
fn the_padding_starts_at_the_lines_inner_edge() {
    let sheet = SheetLayout { drawing_border_line_mm: 1e-9, ..iso(PaperSize::A3, Orientation::Landscape) };
    let hairline = TitleBlock { outline_line_mm: 1e-9, cell_line_mm: 1e-9, ..iso_7200_block() }.layout(&sheet).unwrap();
    let wide = TitleBlock { outline_line_mm: 3.0, ..iso_7200_block() }.layout(&sheet).unwrap();
    let (thin, thick) = (hairline.cells[0].value_box, wide.cells[0].value_box);
    assert!((thick.min.x - thin.min.x - 1.5).abs() < 1e-6 && (thick.min.y - thin.min.y - 1.5).abs() < 1e-6, "{thin:?} {thick:?}");
    // The outline's inner edge is 1.5 mm inside the cell's left side; the text starts 1 mm past it.
    assert!((thick.min.x - (230.0 + 1.5 + 1.0)).abs() < 1e-9, "{thick:?}");
}

/// The block's right and bottom edges lie on the drawing border, its line centred on them too: where
/// that line is wider than the outline, the cells there are padded from its inner edge instead.
#[test]
fn a_drawing_border_line_wider_than_the_outline_pads_the_right_and_bottom_cells() {
    let a3 = |line_mm: f64| SheetLayout { drawing_border_line_mm: line_mm, ..iso(PaperSize::A3, Orientation::Landscape) };
    let block = iso_7200_block();
    let boxes = |block: &TitleBlock, line_mm: f64| {
        let layout = block.layout(&a3(line_mm)).unwrap();
        ["title", "identification_number", "projection"].map(|name| cell_named(block, &layout, name).value_box)
    };
    // ISO's 0.7 mm, the outline's width, and a narrower line leave the outline's inner edge.
    assert_eq!(boxes(&block, 0.35), boxes(&block, 0.7));
    // A 2 mm line's inner edge is at y = 11 and x = 409: the value boxes start 1 mm above it and end
    // 1 mm left of it; the block's left and top edges keep the outline's.
    let [title, number, projection] = boxes(&block, 2.0);
    assert!(near(title, rect(231.35, 12.0, 340.825, 19.325)), "{title:?}");
    assert!(near(number, rect(343.175, 12.0, 408.0, 19.325)), "{number:?}");
    assert!(near(projection, rect(381.175, 45.175, 408.0, 54.325)), "{projection:?}");
    // A 5 mm line's inner edge is at y = 12.5 and x = 407.5: the title's 5 mm line no longer fits
    // above it, so the block that validates on its own is refused on this sheet. With 3.5 mm values,
    // the boxes keep 1 mm from it.
    block.validate().unwrap();
    assert_eq!(block.layout(&a3(5.0)), Err(Invalid("a value's cap height is above 0 and one line of it fits its value box")));
    let mut smaller = block.clone();
    for cell in &mut smaller.cells[..2] {
        if let CellKind::Text(text) = &mut cell.kind {
            text.cap_mm = 3.5;
        }
    }
    let [title, number, _] = boxes(&smaller, 5.0);
    assert!(near(title, rect(231.35, 13.5, 340.825, 19.325)) && near(number, rect(343.175, 13.5, 406.5, 19.325)), "{title:?} {number:?}");
    // A block that fills the drawing border has its left and top edges on the border's line too:
    // on a 200 x 81 sheet the border is (10, 10)-(190, 71), and a 2 mm line's inner edge is at x = 11
    // and y = 70.
    let sheet = |sides_mm| Sheet { size: SheetSize::Custom { sides_mm }, orientation: Orientation::Landscape };
    let filled = SheetLayout { drawing_border_line_mm: 2.0, ..DrawingBorderProfile::iso().layout(&sheet([200.0, 81.0])).unwrap() };
    let layout = block.layout(&filled).unwrap();
    let (title, scale) = (cell_named(&block, &layout, "title"), cell_named(&block, &layout, "scale"));
    assert!(near(title.value_box, rect(12.0, 12.0, 120.825, 19.325)), "{:?}", title.value_box);
    assert!(scale.label_at.is_some_and(|at| at.dist(Vec2::new(12.0, 66.5)) < 1e-9), "{:?}", scale.label_at);
    assert!(near(scale.value_box, rect(12.0, 60.175, 30.825, 65.5)), "{:?}", scale.value_box);
}

/// A cell with a few ulps of room at the origin, where a definition is checked on its own, has none
/// where A3's corner (x = 410) rounds it: the block is refused there, not laid out inside out, and
/// placed where rounding leaves the room (A2's corner, x = 584).
#[test]
fn a_cells_room_is_checked_again_where_the_block_sits() {
    let sliver = Cell { rect_mm: [-70.34999999999971, 0.0, -67.9999999999997, 14.0], ..iso_7200_block().cells[0].clone() };
    let block = TitleBlock { cells: vec![sliver], ..iso_7200_block() };
    block.validate().unwrap();
    const NO_ROOM: Invalid = Invalid("a cell has room for its value below its label");
    assert_eq!(block.layout(&iso(PaperSize::A3, Orientation::Landscape)), Err(NO_ROOM));
    let value_box = block.layout(&iso(PaperSize::A2, Orientation::Landscape)).unwrap().cells[0].value_box;
    assert!(value_box.min.x < value_box.max.x, "{value_box:?}");
}

#[test]
fn the_block_follows_the_drawing_border_on_a2_and_a4() {
    let block = iso_7200_block();
    assert_eq!(block.layout(&iso(PaperSize::A2, Orientation::Landscape)).unwrap().outline, rect(404.0, 10.0, 584.0, 71.0));
    // A4 upright: 10 mm to spare on the left of the 190 mm drawing border, none with the filing margin.
    let a4 = iso(PaperSize::A4, Orientation::Portrait);
    assert_eq!(a4.drawing_border, rect(10.0, 10.0, 200.0, 287.0));
    assert_eq!(block.layout(&a4).unwrap().outline, rect(20.0, 10.0, 200.0, 71.0));
    let a4 = filing(PaperSize::A4, Orientation::Portrait);
    let outline = block.layout(&a4).unwrap().outline;
    assert_eq!((outline.min.x, outline), (a4.drawing_border.min.x, rect(20.0, 10.0, 200.0, 71.0)));
}

#[test]
fn a5_landscape_holds_the_block_and_a5_portrait_is_too_narrow() {
    const TOO_BIG: Invalid = Invalid("a title block fits inside the drawing border");
    let block = iso_7200_block();
    assert_eq!(block.layout(&iso(PaperSize::A5, Orientation::Landscape)).unwrap().outline, rect(20.0, 10.0, 200.0, 71.0));
    // With the filing margin, the drawing border is exactly the block's width.
    let a5 = filing(PaperSize::A5, Orientation::Landscape);
    assert_eq!(a5.drawing_border.size().x, 180.0);
    assert_eq!(block.layout(&a5).unwrap().outline, rect(20.0, 10.0, 200.0, 71.0));
    // Upright, the drawing border is 128 mm wide, or 118 with the filing margin.
    for sheet in [iso(PaperSize::A5, Orientation::Portrait), filing(PaperSize::A5, Orientation::Portrait)] {
        assert!(sheet.drawing_border.size().x < 180.0);
        assert_eq!(block.layout(&sheet), Err(TOO_BIG));
    }
    // A drawing border of exactly 180 x 61 holds it; a hair less either way doesn't.
    let custom = |a: f64, b: f64| {
        DrawingBorderProfile::iso().layout(&Sheet { size: SheetSize::Custom { sides_mm: [a, b] }, orientation: Orientation::Landscape })
    };
    let exact = custom(200.0, 81.0).unwrap();
    assert_eq!(block.layout(&exact).unwrap().outline, exact.drawing_border);
    for sheet in [custom(199.999, 81.0), custom(200.0, 80.999)] {
        assert_eq!(block.layout(&sheet.unwrap()), Err(TOO_BIG));
    }
}

/// On every standard sheet either way, with the filing margin or without, the block sits on the
/// drawing border's lower-right corner and each cell keeps its place from it; only A5 upright is
/// too narrow.
#[test]
fn on_every_sheet_each_cell_keeps_its_place_from_the_corner() {
    let block = iso_7200_block();
    let mut refused = Vec::new();
    for size in PaperSize::ALL {
        for orientation in [Orientation::Landscape, Orientation::Portrait] {
            for sheet in [iso(size, orientation), filing(size, orientation)] {
                let border = sheet.drawing_border;
                let Ok(layout) = block.layout(&sheet) else {
                    assert!(border.size().x < 180.0 || border.size().y < 61.0, "{size:?} {orientation:?}");
                    refused.push((size, orientation));
                    continue;
                };
                let corner = Vec2::new(border.max.x, border.min.y);
                assert_eq!(layout.outline, Aabb2 { min: corner - Vec2::new(180.0, 0.0), max: corner + Vec2::new(0.0, 61.0) });
                for (cell, placed) in block.cells.iter().zip(&layout.cells) {
                    let [x0, y0, x1, y1] = cell.rect_mm;
                    let expected = Aabb2 { min: corner + Vec2::new(x0, y0), max: corner + Vec2::new(x1, y1) };
                    assert_eq!(placed.rect, expected, "{size:?} {orientation:?} {}", cell.name);
                    let lines = inside(cell, corner);
                    let label_at = Vec2::new(lines.min.x + 1.0, lines.max.y - 3.5);
                    assert!(placed.label_at.is_some_and(|at| at.dist(label_at) < 1e-9), "{}", cell.name);
                    let value_box = Aabb2 { min: lines.min + Vec2::new(1.0, 1.0), max: Vec2::new(lines.max.x - 1.0, lines.max.y - 4.5) };
                    assert!(near(placed.value_box, value_box), "{}", cell.name);
                }
            }
        }
    }
    assert_eq!(refused, [(PaperSize::A5, Orientation::Portrait); 2]);
}

/// The plan's line counts for the two wrapped cells at Liberation Sans' pitch (2355/1409 of the cap
/// height): one line of 3.5 mm for the legal owner, two of 2.5 mm for the general tolerances.
#[test]
fn the_wrapped_cells_hold_the_lines_the_plan_gives_them() {
    let block = iso_7200_block();
    let layout = block.layout(&iso(PaperSize::A3, Orientation::Landscape)).unwrap();
    for (name, lines) in [("legal_owner", 1), ("general_tolerances", 2)] {
        let i = block.cells.iter().position(|c| c.name == name).unwrap();
        let text = text_of(&block.cells[i]);
        let pitch = text.cap_mm * 2355.0 / 1409.0;
        let place = |n| place_lines(layout.cells[i].value_box, n, text.cap_mm, pitch, text.align.on_paper(false), text.fit.wrap).unwrap();
        // From the value box's top, 54.325 mm up the sheet: under the 0.7 mm outline's inner edge.
        let (at, warning) = place(lines);
        assert!(at.dist(Vec2::new(layout.cells[i].value_box.min.x, 54.325 - text.cap_mm)) < 1e-9 && warning.is_none(), "{name}: {at:?}");
        assert_eq!(place(lines + 1).1, Some(Warning::Height), "{name}");
    }
}

#[test]
fn hostile_definitions_are_refused() {
    let a3 = iso(PaperSize::A3, Orientation::Landscape);
    let with = |change: &dyn Fn(&mut TitleBlock)| {
        let mut block = iso_7200_block();
        change(&mut block);
        block
    };
    let named = |name: &'static str| move |b: &mut TitleBlock| b.cells[0].name = name.into();
    let at = |rect_mm: [f64; 4]| move |b: &mut TitleBlock| b.cells[0].rect_mm = rect_mm;
    let label_cap =
        |cap_mm: f64| move |b: &mut TitleBlock| b.cells[0].label = Some(Label { text: PaperText::typed("Title"), cap_mm, align: CellAlign::Left });
    let label_text = |text: String| {
        move |b: &mut TitleBlock| b.cells[0].label = Some(Label { text: PaperText::typed(text.clone()), cap_mm: 2.5, align: CellAlign::Left })
    };
    let value_cap = |cap_mm: f64| move |b: &mut TitleBlock| b.cells[0].kind = text(cap_mm, CellAlign::Left, Fit::default(), vec![]);
    let mut cases: Vec<(TitleBlock, &str)> = Vec::new();
    for side in [0.999, 1000.001, 0.0, -180.0, f64::NAN, f64::INFINITY] {
        cases.push((with(&|b| b.size_mm.x = side), "each side of a title block is 1 to 1000 mm"));
        cases.push((with(&|b| b.size_mm.y = side), "each side of a title block is 1 to 1000 mm"));
    }
    for line in [0.0, -0.7, 10.000_001, f64::NAN, f64::INFINITY] {
        cases.push((with(&|b| b.outline_line_mm = line), "a title block's lines are above 0 and at most 10 mm wide"));
        cases.push((with(&|b| b.cell_line_mm = line), "a title block's lines are above 0 and at most 10 mm wide"));
    }
    let (longest, too_long): (&'static str, &'static str) = ("a".repeat(64).leak(), "a".repeat(65).leak());
    for name in ["", "Title", "title_Block", "1st", "title-block", "title block", "_title", "titlé", too_long] {
        cases.push((with(&named(name)), "a cell's name is snake case and at most 64 characters"));
    }
    cases.push((with(&|b| b.cells[1].name = "title".into()), "no two cells have the same name"));
    for rect_mm in [
        [-180.0, 0.0, 0.001, 14.0],
        [-180.0, -0.001, -68.0, 14.0],
        [-180.001, 0.0, -68.0, 14.0],
        [-180.0, 52.0, -68.0, 61.001],
        [-68.0, 0.0, -68.0, 14.0],
        [-180.0, 14.0, -68.0, 0.0],
        [f64::NAN, 0.0, -68.0, 14.0],
        [-180.0, 0.0, -68.0, f64::INFINITY],
    ] {
        cases.push((with(&at(rect_mm)), "a cell lies inside its block"));
    }
    // The identification number reaching 1 mm into the title, a copy of the title, a cell inside the
    // material cell.
    cases.push((with(&|b| b.cells[1].rect_mm = [-69.0, 0.0, 0.0, 14.0]), "no two cells overlap"));
    cases.push((with(&|b| b.cells.push(Cell { name: "copy".into(), ..b.cells[0].clone() })), "no two cells overlap"));
    cases.push((
        with(&|b| b.cells.push(Cell { name: "inner".into(), rect_mm: [-170.0, 26.0, -150.0, 32.0], ..b.cells[0].clone() })),
        "no two cells overlap",
    ));
    for cap in [0.0, -2.5, f64::NAN, f64::INFINITY] {
        cases.push((with(&label_cap(cap)), "a label's cap height is finite and above 0"));
    }
    for text in ["Title\nblock".to_string(), "\t".into(), "a".repeat(4097)] {
        cases.push((with(&label_text(text)), "a label is one line of at most 4096 bytes"));
    }
    // A label saved as a built-in message whose id no message could have.
    let message = "a built-in message's id is lowercase letters, digits, underscores and dots, at most 128 in all";
    for id in ["".to_string(), "Drawing.paper.cell.title".into(), "drawing paper".into(), "1.cell".into(), "a".repeat(129)] {
        cases.push((with(&|b| b.cells[0].label = Some(Label { text: PaperText::built_in(&id), cap_mm: 2.5, align: CellAlign::Left })), message));
    }
    // A 14 mm cell under a 12 mm label, a 2 mm wide cell, a symbol under a label filling its cell:
    // the projection cell is 14.65 mm high inside its lines (a cell line above it, no longer the outline), so a label of
    // 11.65 leaves no room. Above a 5.4 mm label its value box is less than the smallest symbol's 6.25 mm, and the cell
    // 16.275 mm wide holds a box less than its 13.75 mm.
    let symbol = "a projection symbol's cell has room for its smallest size, 13.75 x 6.25 mm";
    cases.push((
        with(&|b| b.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 5.4 + 1e-9, align: CellAlign::Left })),
        symbol,
    ));
    cases.push((with(&|b| b.cells[11].rect_mm[0] = -16.275 + 1e-9), symbol));
    cases.push((with(&label_cap(12.0)), "a cell has room for its value below its label"));
    cases.push((
        with(&|b| b.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 11.65 + 1e-9, align: CellAlign::Left })),
        "a cell has room for its value below its label",
    ));
    cases.push((with(&at([-180.0, 0.0, -178.0, 14.0])), "a cell has room for its value below its label"));
    cases.push((
        with(&|b| b.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 17.0, align: CellAlign::Left })),
        "a cell has room for its value below its label",
    ));
    // The title's value box is 7.975 mm high inside its lines. A line filling it has its descenders
    // 2.39 mm below the box, past the 1 mm padding; the most it holds centred is 9.975 / 1.6 mm, its
    // descenders (3/10 of it) then on the outline's inner edge.
    let title_most = 9.975 / 1.6;
    for cap in [0.0, -5.0, 7.975, title_most + 1e-6, f64::NAN, f64::INFINITY] {
        cases.push((with(&value_cap(cap)), "a value's cap height is above 0 and one line of it fits its value box"));
    }
    // The cell content's own rule, under this module's name.
    cases.push((
        with(&|b| b.cells[0].kind = text(5.0, CellAlign::Left, Fit::default(), vec![Part::Text(String::new()); 65])),
        "a cell has at most 64 parts",
    ));
    let control = vec![Part::Text("a\u{0}".into())];
    cases.push((
        with(&|b| b.cells[0].kind = text(5.0, CellAlign::Left, Fit::default(), control.clone())),
        "a cell's text has no control character but a line break",
    ));
    // A sheet table's row source, which a title block doesn't have, even beside other parts.
    let row = vec![field(Source::Component, "name"), Part::Text(" ".into()), field(Source::Row, "item")];
    cases.push((with(&|b| b.cells[0].kind = text(5.0, CellAlign::Left, Fit::default(), row.clone())), "a title block's cells have no row to read"));
    // A unit on a field, which a title block would drop.
    let mut grams = field(Source::Component, "mass");
    if let Part::Field { format, .. } = &mut grams {
        format.unit = Some("g".into());
    }
    cases.push((
        with(&|b| b.cells[0].kind = text(5.0, CellAlign::Left, Fit::default(), vec![grams.clone()])),
        "a title block's field is shown as its source gives it",
    ));
    let many = |n: usize| {
        let cell = |i: usize| Cell {
            name: format!("c{i}"),
            rect_mm: [-10.0 * (i + 1) as f64, 0.0, -10.0 * i as f64, 10.0],
            label: None,
            kind: text(1.0, CellAlign::Left, Fit::default(), vec![]),
        };
        TitleBlock { size_mm: Vec2::new(1000.0, 10.0), outline_line_mm: 0.7, cell_line_mm: 0.35, cells: (0..n).map(cell).collect() }
    };
    cases.push((many(MAX_CELLS + 1), "a title block has at most 64 cells"));
    for (block, message) in cases {
        assert_eq!(block.validate(), Err(Invalid(message)), "{block:?}");
        assert_eq!(block.layout(&a3), Err(Invalid(message)), "{block:?}");
    }
    // And their limits are accepted.
    let accepted = [
        many(MAX_CELLS),
        TitleBlock { size_mm: Vec2::new(1.0, 1.0), cells: vec![], ..iso_7200_block() },
        TitleBlock { size_mm: Vec2::new(1000.0, 1000.0), cells: vec![], ..iso_7200_block() },
        // The widest outline on its own: the default's text doesn't fit inside a 10 mm line.
        TitleBlock { outline_line_mm: 10.0, cells: vec![], ..iso_7200_block() },
        with(&|b| b.cell_line_mm = 1e-9),
        with(&named("a")),
        with(&named("title_2")),
        with(&named(longest)),
        with(&value_cap(title_most - 1e-6)),
        with(&|b| b.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 4.125 - 1e-9, align: CellAlign::Left })),
        with(&|b| b.cells[11].rect_mm[0] = -17.925 - 1e-9),
        with(&|b| b.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 5.4 - 1e-9, align: CellAlign::Left })),
        with(&|b| b.cells[11].rect_mm[0] = -16.275 - 1e-9),
        with(&label_text("a".repeat(4096))),
        with(&|b| b.cells[0].label = None),
    ];
    for block in accepted {
        block.validate().unwrap();
    }
}

#[test]
fn a_block_round_trips_through_json_and_unknown_fields_are_refused() {
    let block = iso_7200_block();
    let value = serde_json::to_value(&block).unwrap();
    assert_eq!(value["size_mm"], json!([180.0, 61.0]));
    assert_eq!((value["outline_line_mm"].clone(), value["cell_line_mm"].clone()), (json!(0.7), json!(0.35)));
    assert_eq!(
        value["cells"][5],
        json!({
            "name": "sheet",
            "rect_mm": [-30.0, 14.0, 0.0, 24.0],
            "label": {"text": {"message": "drawing.paper.cell.sheet"}, "cap_mm": 2.5, "align": "start"},
            "kind": {"text": {
                "content": [
                    {"field": {"source": "sheet", "key": "number", "format": {"unit": null, "decimals": null}}},
                    {"text": "/"},
                    {"field": {"source": "sheet", "key": "count", "format": {"unit": null, "decimals": null}}}
                ],
                "cap_mm": 3.5,
                "align": "centre",
                "fit": {"max_chars": 9, "wide_max_chars": null, "wrap": false}
            }}
        })
    );
    assert_eq!(value["cells"][11]["kind"], json!("projection_symbol"));
    let read = |v: serde_json::Value| serde_json::from_value::<TitleBlock>(v);
    assert_eq!(read(value.clone()).unwrap(), block);
    // Not given: no label, left-aligned, nothing to fit.
    let mut plain = value.clone();
    for key in ["align", "fit"] {
        plain["cells"][0]["kind"]["text"].as_object_mut().unwrap().remove(key);
    }
    plain["cells"][0].as_object_mut().unwrap().remove("label");
    let plain = read(plain).unwrap();
    assert_eq!((plain.cells[0].label.clone(), text_of(&plain.cells[0]).align, text_of(&plain.cells[0]).fit), (None, CellAlign::Left, Fit::default()));
    for at in ["", "/cells/0", "/cells/0/label", "/cells/0/kind/text", "/cells/0/kind/text/fit"] {
        let mut v = value.clone();
        v.pointer_mut(at).unwrap()["scale"] = json!(1);
        assert!(read(v).is_err(), "an unknown field at {at:?}");
    }
    for (at, bad) in [
        ("/cells/11/kind", json!("logo")),
        ("/cells/11/kind", json!("projection")),
        ("/cells/11/kind", json!({"projection_symbol": {"angle": "third"}})),
        ("/cells/11/kind", json!({"kind": "projection_symbol"})),
        ("/cells/0/rect_mm", json!([-180.0, 0.0, -68.0])),
        ("/cells/0/rect_mm", json!({"x0": -180.0})),
        ("/cells/0/name", json!(1)),
        ("/size_mm", json!([180.0])),
    ] {
        let mut v = value.clone();
        *v.pointer_mut(at).unwrap() = bad.clone();
        assert!(read(v).is_err(), "{at}: {bad}");
    }
}

#[test]
fn a_drawing_border_that_isnt_finite_holds_no_block() {
    let block = iso_7200_block();
    let a3 = iso(PaperSize::A3, Orientation::Landscape);
    for drawing_border in [Aabb2::EMPTY, rect(410.0, 10.0, 10.0, 287.0), rect(f64::NAN, 10.0, 410.0, 287.0), rect(10.0, 10.0, f64::INFINITY, 287.0)] {
        let sheet = SheetLayout { drawing_border, ..a3.clone() };
        assert_eq!(block.layout(&sheet), Err(Invalid("a title block fits inside the drawing border")), "{drawing_border:?}");
    }
}

/// Random changes to the default's numbers, hostile ones among them: a definition is accepted or
/// refused without panicking, and an accepted one placed on a sheet it fits (any standard size,
/// either way, with or without the filing margin, any drawing border line) keeps every cell inside
/// the outline, apart from the others, with its label and value box inside it, and every value box
/// padded from the drawing border's line. Each round mutates one of the block's cells at random, so the
/// rounds grow with the cell count (4000 for twelve cells, 6000 for eighteen) to keep as many mutations
/// on each cell, and the same floors on how many are accepted and laid out.
#[test]
fn fuzzed_definitions_never_panic_and_an_accepted_one_lays_out_inside_its_outline() {
    const NUMBERS: [f64; 9] = [0.0, -0.0, 1e-9, 1e5, -1e5, 1000.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    let mut rng = Lcg(0x7b1c);
    let (mut accepted, mut laid_out) = (0, 0);
    for _ in 0..6000 {
        let mut block = iso_7200_block();
        for _ in 0..1 + (rng.unit() * 3.0) as usize {
            let i = (rng.unit() * 18.0) as usize % 18;
            let n = if rng.unit() < 0.3 { NUMBERS[(rng.unit() * 9.0) as usize % 9] } else { (rng.unit() - 0.5) * 20.0 };
            let cell = &mut block.cells[i];
            match (rng.unit() * 8.0) as usize {
                0 => block.size_mm.x += n,
                1 => block.size_mm.y = n,
                2 => block.outline_line_mm = n,
                3 => {
                    if let CellKind::Text(text) = &mut cell.kind {
                        text.cap_mm += n;
                    }
                }
                4 => cell.label = Some(Label { text: PaperText::typed("x"), cap_mm: n, align: CellAlign::Left }),
                k => cell.rect_mm[(k + i) % 4] += n,
            }
        }
        if block.validate().is_err() {
            continue;
        }
        accepted += 1;
        let size = PaperSize::ALL[(rng.unit() * PaperSize::ALL.len() as f64) as usize % PaperSize::ALL.len()];
        let orientation = if rng.unit() < 0.5 { Orientation::Landscape } else { Orientation::Portrait };
        let sheet = if rng.unit() < 0.5 { iso(size, orientation) } else { filing(size, orientation) };
        let line_mm = [0.25, 0.7, 2.0, 5.0, 10.0][(rng.unit() * 5.0) as usize % 5];
        let sheet = SheetLayout { drawing_border_line_mm: line_mm, ..sheet };
        let Ok(layout) = block.layout(&sheet) else { continue };
        laid_out += 1;
        let outline = layout.outline.inflated(1e-9);
        let clear = sheet.drawing_border.inflated(-line_mm / 2.0 - PADDING_MM + 1e-9);
        for (i, (cell, placed)) in block.cells.iter().zip(&layout.cells).enumerate() {
            assert!(outline.contains(placed.rect.min) && outline.contains(placed.rect.max), "{} {:?}", cell.name, placed.rect);
            assert!(layout.cells.iter().take(i).all(|other| !other.rect.overlaps(&placed.rect)), "{}", cell.name);
            let inside = placed.rect.inflated(1e-9);
            assert!(inside.contains(placed.value_box.min) && inside.contains(placed.value_box.max), "{}", cell.name);
            let room = placed.value_box.size();
            assert!(room.x > 0.0 && room.y > 0.0 && clear.contains(placed.value_box.min) && clear.contains(placed.value_box.max), "{}", cell.name);
            if let Some(at) = placed.label_at {
                assert!(inside.contains(at), "{}", cell.name);
            }
            match &cell.kind {
                CellKind::Text(text) => {
                    let (_, warning) = place_lines(placed.value_box, 1, text.cap_mm, text.cap_mm * 1.6, text.align.on_paper(false), false).unwrap();
                    assert_eq!((warning, placed.symbol_mm), (None, None), "{}", cell.name);
                }
                CellKind::ProjectionSymbol => assert_eq!(placed.symbol_mm, symbol_size(room), "{room:?}"),
            }
        }
    }
    // Fewer lay out than accepted: about two in five meet a 5 or 10 mm border line, which leaves most blocks no room.
    assert!(accepted > 400 && laid_out > 200, "{accepted} accepted, {laid_out} laid out");
}

/// The ISO 7200 block's nineteen cells, by name: the twelve of the layout approved on #3875, then
/// ISO 7200's six and the units (#20121). The legal owner is the drawing's `organization`, and the general
/// tolerances start empty, for a shop's own.
#[test]
fn the_iso_7200_blocks_cells() {
    let block = iso_7200_block();
    let names: Vec<&str> = block.cells.iter().map(|c| c.name.as_str()).collect();
    let expected = [
        "title",
        "identification_number",
        "created_by",
        "approved_by",
        "date_of_issue",
        "sheet",
        "material",
        "finish",
        "mass",
        "legal_owner",
        "general_tolerances",
        "projection",
        "scale",
        "document_type",
        "document_status",
        "language",
        "revision",
        "units",
        "department",
    ];
    assert_eq!(names, expected);
    let content = |name: &str| text_of(block.cells.iter().find(|c| c.name == name).unwrap()).content.clone();
    assert_eq!(content("legal_owner"), Content(vec![field(Source::Drawing, "organization")]));
    assert_eq!(content("general_tolerances"), Content(Vec::new()));
    assert_eq!(content("finish"), Content(vec![field(Source::Component, "finish")]), "the part's finish property, not a free one");
}

/// The built-in block's lines on A3 landscape, worked out by hand: the outline (230, 10) to
/// (410, 71), then the four lines across the whole block at y 59, 44, 34 and 24, then the ten up and
/// down, cells' edges joined where they meet: x 252, 294, 324 and 362 across the top row, x 342 in
/// the top row and again between the bottom and the first line, 289 and 348 between the second and
/// third lines, 310 from the third line to the top row's line and 380 from the second line to it.
/// Each shared edge is drawn once, 34 records, and the scene takes them. The projection symbol is the
/// drawing's to draw.
#[test]
fn the_built_in_blocks_lines_on_a3() {
    let sheet = iso(PaperSize::A3, Orientation::Landscape);
    let group = iso_7200_block().layout(&sheet).unwrap().paper(7);
    assert_eq!((group.object, group.kind), (7, ObjectKind::TitleBlock));
    let drawn: Vec<(Vec<[f64; 4]>, bool, f64)> = group
        .items
        .iter()
        .take(16)
        .map(|item| match item {
            Item::Stroke { path, closed, width_mm, .. } => {
                (path.iter().map(|s| [s.start().x, s.start().y, s.end().x, s.end().y]).collect(), *closed, *width_mm)
            }
            _ => panic!("a title block's lines are strokes"),
        })
        .collect();
    let line = |x0: f64, y0: f64, x1: f64, y1: f64| (vec![[x0, y0, x1, y1]], false, 0.35);
    let outline = vec![[230.0, 10.0, 410.0, 10.0], [410.0, 10.0, 410.0, 71.0], [410.0, 71.0, 230.0, 71.0], [230.0, 71.0, 230.0, 10.0]];
    let expected = vec![
        (outline, true, 0.7),
        line(230.0, 59.0, 410.0, 59.0),
        line(230.0, 44.0, 410.0, 44.0),
        line(230.0, 34.0, 410.0, 34.0),
        line(230.0, 24.0, 410.0, 24.0),
        line(252.0, 59.0, 252.0, 71.0),
        line(289.0, 24.0, 289.0, 34.0),
        line(294.0, 59.0, 294.0, 71.0),
        line(310.0, 34.0, 310.0, 59.0),
        line(324.0, 59.0, 324.0, 71.0),
        line(342.0, 10.0, 342.0, 24.0),
        line(342.0, 59.0, 342.0, 71.0),
        line(348.0, 24.0, 348.0, 34.0),
        line(362.0, 59.0, 362.0, 71.0),
        line(380.0, 24.0, 380.0, 59.0),
        line(388.0, 59.0, 388.0, 71.0),
    ];
    assert_eq!(drawn, expected);
    assert_eq!(group.records(), 36);
    let size_mm = Vec2::new(420.0, 297.0);
    crate::paper::Scene::new(size_mm, vec![group]).validate().unwrap();
}

/// Cells that don't tile the block still have every edge drawn, and edges that overlap along one
/// line are one stroke: two cells side by side over one as wide as both, with a gap beside it.
#[test]
fn edges_that_overlap_along_a_line_are_one_stroke() {
    let mut block = iso_7200_block();
    let at = |name: &str, block: &TitleBlock| block.cells.iter().position(|c| c.name == name).unwrap();
    // Leave only the title and identification cells, the title 10 mm short of the left side.
    block.cells.retain(|c| c.name == "title" || c.name == "identification_number");
    let title = at("title", &block);
    block.cells[title].rect_mm[0] = -170.0;
    let layout = block.layout(&iso(PaperSize::A3, Orientation::Landscape)).unwrap();
    let lines: Vec<[f64; 4]> = layout
        .paper(1)
        .items
        .iter()
        .skip(1)
        .map(|item| match item {
            Item::Stroke { path, .. } => [path[0].start().x, path[0].start().y, path[0].end().x, path[0].end().y],
            _ => panic!("strokes"),
        })
        .collect();
    // Their tops are one line across from 240 to the right side; the title's left side and the
    // shared side are each one line up.
    assert_eq!(lines, [[240.0, 24.0, 410.0, 24.0], [240.0, 10.0, 240.0, 24.0], [342.0, 10.0, 342.0, 24.0]]);
}

/// A symbol cell takes the largest of table A.1's sizes whose symbol, 5.5 h by 2.5 h to its centre
/// lines' ends, fits its value box: each size at its exact room, and the size below it a hair short of it.
#[test]
fn a_symbol_cell_takes_the_largest_size_that_fits() {
    let mut smaller = None;
    for h in SYMBOL_SIZES_MM {
        let room = Vec2::new(5.5 * h, 2.5 * h);
        assert_eq!(symbol_size(room), Some(h));
        assert_eq!(symbol_size(room - Vec2::new(1e-9, 0.0)), smaller);
        assert_eq!(symbol_size(room - Vec2::new(0.0, 1e-9)), smaller);
        smaller = Some(h);
    }
    assert_eq!(symbol_size(Vec2::new(1000.0, 1000.0)), Some(20.0));
    assert_eq!(symbol_size(Vec2::new(f64::NAN, 100.0)), None);
}

/// The built-in block on A3: its projection cell's value box runs from (381.175, 45.175) to
/// (408.65, 54.325), 27.475 by 9.15 mm, so it holds the 3.5 mm symbol (19.25 by 8.75 mm to its
/// centre lines' ends; 5 mm would be 27.5 by 12.5 mm), centred. The lines are the same in either
/// projection and only the symbol follows it. The block itself never fixes the angle: its cell says
/// only that it holds the symbol, and an angle written into it is refused.
#[test]
fn the_built_in_blocks_projection_cell_holds_the_3_5_mm_symbol() {
    let block = iso_7200_block();
    let layout = block.layout(&iso(PaperSize::A3, Orientation::Landscape)).unwrap();
    let cell = cell_named(&block, &layout, "projection");
    assert!(near(cell.value_box, rect(381.175, 45.175, 408.65, 54.325)), "{:?}", cell.value_box);
    assert_eq!(cell.symbol_mm, Some(3.5));
    assert_eq!(layout.cells.iter().filter(|c| c.symbol_mm.is_some()).count(), 1);
    // The layout draws only the block's lines: the outline and fifteen more. The symbol is the drawing's.
    assert_eq!(layout.paper(7).items.len(), 16);
    assert_eq!(serde_json::to_value(&block.cells[11].kind).unwrap(), json!("projection_symbol"));
    for fixed in [json!("first_angle_symbol"), json!({"projection_symbol": "first"})] {
        assert!(serde_json::from_value::<CellKind>(fixed.clone()).is_err(), "{fixed}");
    }
}

/// Every definition valid before the symbol grew to 5.5 h by 2.5 h stays valid: a projection cell
/// whose value box is exactly the old smallest room, 15.4 by 7.35 mm (the 3.5 mm symbol at 4.4 h by
/// 2.1 h), validates and lays out, holding the 2.5 mm symbol.
#[test]
fn a_cell_with_the_old_smallest_room_still_holds_a_symbol() {
    // The built-in block's projection cell cut to 17.925 mm wide under a 4.3 mm label.
    let mut block = iso_7200_block();
    block.cells[11].label = Some(Label { text: PaperText::typed("Projection"), cap_mm: 4.3, align: CellAlign::Left });
    block.cells[11].rect_mm[0] = -17.925;
    block.validate().unwrap();
    let layout = block.layout(&iso(PaperSize::A3, Orientation::Landscape)).unwrap();
    let cell = cell_named(&block, &layout, "projection");
    let room = cell.value_box.size();
    assert!((room.x - 15.4).abs() < 1e-9 && (room.y - 7.35).abs() < 1e-9, "{room:?}");
    assert_eq!(cell.symbol_mm, Some(2.5));
}

#[test]
fn mass_unit_round_trips_and_invalid_values_are_refused() {
    let base = serde_json::to_value(iso_7200_block()).unwrap();
    let mass_at = "/cells/8/kind/text";
    assert!(base.pointer(mass_at).unwrap().get("mass_unit").is_none(), "omitted when None");

    for (raw, expected) in [("kg", MassUnit::Kg), ("g", MassUnit::G), ("auto", MassUnit::Auto), ("both", MassUnit::Both)] {
        let mut v = base.clone();
        v.pointer_mut(mass_at).unwrap()["mass_unit"] = json!(raw);
        let parsed: TitleBlock = serde_json::from_value(v).unwrap();
        parsed.validate().unwrap();
        let text = text_of(&parsed.cells[8]);
        assert_eq!((text.mass_unit, text.mass_unit()), (Some(expected), expected));
        let saved = serde_json::to_value(&parsed).unwrap();
        assert_eq!(saved.pointer(mass_at).unwrap()["mass_unit"], json!(raw));
    }

    let mut nulled = base.clone();
    nulled.pointer_mut(mass_at).unwrap()["mass_unit"] = serde_json::Value::Null;
    let parsed_null: TitleBlock = serde_json::from_value(nulled).unwrap();
    assert_eq!((text_of(&parsed_null.cells[8]).mass_unit, text_of(&parsed_null.cells[8]).mass_unit()), (None, MassUnit::Kg));
    assert_eq!(serde_json::to_value(&parsed_null).unwrap(), base);

    for bad in [json!("KG"), json!("lb"), json!(""), json!(42), json!(true), json!([]), json!({}), json!({"kg": {}})] {
        let mut v = base.clone();
        v.pointer_mut(mass_at).unwrap()["mass_unit"] = bad.clone();
        assert!(serde_json::from_value::<TitleBlock>(v).is_err(), "{bad}");
    }

    for (at, bad) in [("/cells/8", json!("g")), ("/cells/11", json!("g")), ("/cells/11/kind", json!({"projection_symbol": {"mass_unit": "g"}}))] {
        let mut v = base.clone();
        if at.ends_with("/kind") {
            *v.pointer_mut(at).unwrap() = bad.clone();
        } else {
            v.pointer_mut(at).unwrap()["mass_unit"] = bad.clone();
        }
        assert!(serde_json::from_value::<TitleBlock>(v).is_err(), "{at}: {bad}");
    }
}
