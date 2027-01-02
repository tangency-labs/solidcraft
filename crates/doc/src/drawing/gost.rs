//! GOST (ESKD) sheet formats (#20015): GOST 2.104-2006's frame and its title blocks, Form 1 for a
//! drawing's first sheet, Form 2 for a text document's first sheet and Form 2a for their later
//! sheets, as values of geom's border and title block types. The GOST built-in templates
//! ([`super::template::BUILT_INS`]) are made from them.
//!
//! Every size is from the standard's figures (its text gives none): the frame 20 mm from the sheet's
//! edge on the left, for binding, and 5 mm elsewhere; Form 1 185 x 55 mm, Form 2 185 x 40 mm and Form
//! 2a 185 x 15 mm, so all are as wide as an upright A4's frame. The lines are GOST 2.303's: the
//! outline and the frame a 0.5 mm main line, the thinnest it allows, and the lines inside a thin line
//! half as wide. Only then does a 2.5 mm caption fit a 5 mm row on the outline by the cell text rule.
//!
//! The figures draw some inner lines as main lines; a block has one inner width, so here they are all
//! thin. The captions are written in Russian in the form's cells, set at GOST 2.304's sizes: 2.5 mm,
//! and 1.8 mm in the change table's heading row, where a wider size leaves "Лист" and "Дата" no
//! room. "Изм." is wider than its 7 mm column at 1.8 mm too: it is set smaller to fit, whole, and
//! noted. A built-in form's captions print in the drawing's language as the messages [`caption_message`]
//! and [`caption_prefix`] name, the Russian cell text being their fallback. The frame profile also
//! draws GOST 2.104's additional columns on
//! the left (graphs 19 to 25, turned), their value cells and graph 26, the document's designation
//! repeated upside down at the upper left inside the frame, and the sheet's format under the frame;
//! the "Копировал" field under the block is not drawn yet.

use std::sync::LazyLock;

use solidcraft_geom::cell::{Content, Fit, Format, HAlign, Part, Source};
use solidcraft_geom::drawing_sheet::{CentringMarkStart, DrawingBorderProfile, GridRule, LabelSides, Margins};
use solidcraft_geom::title_block::{Cell, CellKind, TextCell, TitleBlock};
use solidcraft_kernel::api::Vec2;

use super::Sheet;

/// The built-in forms, built once: recognition compares every cell of a block against them.
static BUILT_FORMS: LazyLock<[TitleBlock; 4]> = LazyLock::new(|| [form_1(false), form_1(true), form_2(), form_2a()]);

/// The frame's line and the blocks' outlines: GOST 2.303's thinnest main line.
const MAIN_LINE_MM: f64 = 0.5;
/// The lines inside a block: a thin line, half the main line.
const THIN_LINE_MM: f64 = 0.25;
/// GOST 2.304's lettering sizes the blocks use: its smallest (in the change table's heading row) and
/// the one above it.
const SMALLEST_MM: f64 = 1.8;
const SMALL_MM: f64 = 2.5;
/// The left part's columns, from the block's left edge: graph 14 (Изм.), 15 (Лист), 16 (№ докум.),
/// 17 (Подп.) and 18 (Дата) in the change table, 7, 10, 23, 15 and 10 mm wide. A signatory row joins
/// the first two for graph 10, the role.
const COLUMNS: [f64; 6] = [-185.0, -178.0, -168.0, -145.0, -130.0, -120.0];
/// The change table's columns by name, and the heading row's captions.
const CHANGE_COLUMNS: [(&str, &str); 5] = [("number", "Изм."), ("sheet", "Лист"), ("document", "№ докум."), ("signature", "Подп."), ("date", "Дата")];
/// Form 1's signatory rows, top to bottom, by name and graph 10's caption. The fourth has none, for
/// a role the drawing's own.
const SIGNATORIES: [(&str, &str); 6] = [
    ("developed", "Разраб."),
    ("checked", "Пров."),
    ("technical_check", "Т.контр."),
    ("spare", ""),
    ("standards_check", "Н.контр."),
    ("approved", "Утв."),
];
/// A row of the left part.
const ROW_MM: f64 = 5.0;
/// Form 2's signatory rows, top to bottom, by name and graph 10's caption.
const FORM_2_SIGNATORIES: [(&str, &str); 5] =
    [("developed", "Разраб."), ("checked", "Пров."), ("spare", ""), ("standards_check", "Н.контр."), ("approved", "Утв.")];

/// The built-in message of a caption cell of GOST 2.104's built-in forms, or none for a value,
/// an empty cell or a caption the drawing types itself. The renderer prints that message in the
/// drawing's language in place of the form's Russian caption.
pub fn caption_message(cell: &str) -> Option<&'static str> {
    Some(match cell {
        "change_number_heading" => "drawing.paper.gost.change.number",
        "change_sheet_heading" | "sheet_heading" => "drawing.paper.cell.sheet",
        "sheet_count_heading" => "drawing.paper.gost.sheets",
        "change_document_heading" => "drawing.paper.gost.change.document",
        "change_signature_heading" => "drawing.paper.gost.change.signature",
        "change_date_heading" => "drawing.paper.gost.date",
        "developed_role" => "drawing.paper.gost.role.developed",
        "checked_role" => "drawing.paper.gost.role.checked",
        "technical_check_role" => "drawing.paper.gost.role.technical_check",
        "standards_check_role" => "drawing.paper.gost.role.standards_check",
        "approved_role" => "drawing.paper.gost.role.approved",
        "letter_heading" => "drawing.paper.gost.letter",
        "mass_heading" => "drawing.paper.cell.mass",
        "scale_heading" => "drawing.paper.cell.scale",
        _ => return None,
    })
}

/// The Russian word a cell of GOST 2.104's Form 1 puts before a field, and its built-in message:
/// the sheet number's "Лист " and the sheet count's "Листов ".
pub fn caption_prefix(cell: &str) -> Option<(&'static str, &'static str)> {
    match cell {
        "sheet" => Some(("Лист ", "drawing.paper.cell.sheet")),
        "sheet_count" => Some(("Листов ", "drawing.paper.gost.sheets")),
        _ => None,
    }
}

/// The default lettering of GOST drawings: GOST 2.304's italic lettering. The installed GOST
/// "Type AU" face is upright (its U is for narrow), so the installed GOST Common Italic face is
/// chosen for the slanted lettering the standard asks for.
pub const FONT_FAMILY: &str = "GOST Common Italic";

/// GOST 2.104's frame: 20 mm on the left, 5 mm elsewhere, drawn in a main line, with its additional
/// columns on the left and the sheet format under it. No ISO reference fields, zone labels,
/// centring or trimming marks.
pub fn border() -> DrawingBorderProfile {
    DrawingBorderProfile {
        margins: Margins { left_mm: 20.0, right_mm: 5.0, top_mm: 5.0, bottom_mm: 5.0 },
        filing_margin: false,
        drawing_border_line_mm: MAIN_LINE_MM,
        gost_2_104: true,
        grid: GridRule::None,
        skip_i_and_o: true,
        label_sides: LabelSides::Iso,
        zone_labels: false,
        grid_border_mm: 0.0,
        centring_mark_mm: None,
        centring_mark_start: CentringMarkStart::SheetEdge,
        trimming_mark_mm: None,
        ..DrawingBorderProfile::iso()
    }
}

/// Whether `block` is one of GOST 2.104's built-in forms.
pub fn is_gost_block(block: Option<&TitleBlock>) -> bool {
    block.is_some_and(|block| BUILT_FORMS.iter().any(|built| same_form(block, built)))
}

/// Whether `block` is GOST 2.104's Form 1, a part's or an assembly's.
pub fn is_form_1(block: &TitleBlock) -> bool {
    BUILT_FORMS[..2].iter().any(|built| same_form(block, built))
}

/// Whether `block` is GOST 2.104's Form 2, for a text document's first or title sheet.
pub fn is_form_2(block: &TitleBlock) -> bool {
    same_form(block, &BUILT_FORMS[2])
}

/// A built-in form with cell contents, positions, labels and kinds unchanged: a logo or other
/// cell image is the sheet's own picture, not a customization of the GOST form's structure.
fn same_form(block: &TitleBlock, built: &TitleBlock) -> bool {
    block.size_mm == built.size_mm
        && block.outline_line_mm == built.outline_line_mm
        && block.cell_line_mm == built.cell_line_mm
        && block.cells.len() == built.cells.len()
        && block.cells.iter().zip(&built.cells).all(|(cell, known)| {
            cell.name == known.name
                && cell.rect_mm == known.rect_mm
                && cell.label == known.label
                && match (&cell.kind, &known.kind) {
                    (CellKind::Text(text), CellKind::Text(known)) => {
                        text.content == known.content
                            && text.cap_mm == known.cap_mm
                            && text.align == known.align
                            && text.fit == known.fit
                            && text.mass_unit == known.mass_unit
                            && text.date_format == known.date_format
                    }
                    (kind, known) => kind == known,
                }
        })
}

/// The title block a sheet added after `after` takes when no block is given: GOST 2.104's Form 2a
/// for the later sheets of a GOST drawing or text document whose first sheet has Form 1 or Form 2 on
/// the GOST frame; none to keep the inherited block.
pub fn following_block(after: &Sheet) -> Option<TitleBlock> {
    let first = after.title_block.as_ref()?;
    let on_gost = after.border.as_ref().is_some_and(|profile| profile.gost_2_104);
    (on_gost && (is_form_1(first) || is_form_2(first))).then(|| BUILT_FORMS[3].clone())
}

fn field(source: Source, key: &str) -> Part {
    Part::Field { source, key: key.into(), format: Format::default() }
}

/// A text cell `name` at `rect_mm` showing `parts`, `cap_mm` high, without a label: a GOST caption
/// is a cell of its own.
fn cell(name: String, rect_mm: [f64; 4], cap_mm: f64, align: HAlign, fit: Fit, parts: Vec<Part>) -> Cell {
    Cell {
        name,
        rect_mm,
        label: None,
        kind: CellKind::Text(TextCell {
            content: Content(parts),
            cap_mm,
            align: align.into(),
            fit,
            image: None,
            mass_unit: None,
            date_format: false,
        }),
    }
}

/// `words` as typed parts: none for no words.
fn typed(words: &str) -> Vec<Part> {
    if words.is_empty() { Vec::new() } else { vec![Part::Text(words.into())] }
}

/// A caption: `words` centred, `cap_mm` high.
fn caption(name: String, rect_mm: [f64; 4], cap_mm: f64, words: &str) -> Cell {
    cell(name, rect_mm, cap_mm, HAlign::Centre, Fit::default(), typed(words))
}

/// The change table, its heading row with its top edge at `heading_top` and `rows` rows above it, the
/// lowest numbered 1: graphs 14 to 18, empty for a change's own entries.
fn change_table(rows: usize, heading_top: f64) -> Vec<Cell> {
    let columns = || CHANGE_COLUMNS.iter().zip(COLUMNS.windows(2));
    let mut cells = Vec::with_capacity(5 * (rows + 1));
    for row in (1..=rows).rev() {
        let y0 = heading_top + (row - 1) as f64 * ROW_MM;
        for ((name, _), x) in columns() {
            cells.push(caption(format!("change_{row}_{name}"), [x[0], y0, x[1], y0 + ROW_MM], SMALL_MM, ""));
        }
    }
    for ((name, words), x) in columns() {
        cells.push(caption(format!("change_{name}_heading"), [x[0], heading_top - ROW_MM, x[1], heading_top], SMALLEST_MM, words));
    }
    cells
}

/// GOST 2.104's Form 1, for a drawing's first sheet: on the left the change table (four rows and its
/// heading) over six signatory rows, each a role, a name, a signature and a date; on the right graphs 2
/// (the designation, the drawing's number), 1 (the name, the component's), 3 (the material, on a part's
/// drawing only: `assembly` leaves it empty), 4 (the letter, three cells), 5 (the mass), 6 (the scale),
/// 7 and 8 (the sheet and the count) and 9 (the organisation). The developer's name and date and the
/// checker's name come from the newest revision; the developer falls back to the model's author
/// until a revision names its designer, and the other entries start empty, to be typed.
pub fn form_1(assembly: bool) -> TitleBlock {
    use HAlign::{Centre, Left};
    use Source::{Component, Drawing, Revision, Sheet};
    let mut cells = change_table(4, 35.0);
    let reads = |row: &str, column: &str| match (row, column) {
        ("developed", "name") => vec![field(Revision, "designer")],
        ("developed", "date") => vec![field(Revision, "date")],
        ("checked", "name") => vec![field(Revision, "checker")],
        _ => Vec::new(),
    };
    for (at, (row, role)) in SIGNATORIES.into_iter().enumerate() {
        let y1 = 30.0 - at as f64 * ROW_MM;
        let (y0, x) = (y1 - ROW_MM, COLUMNS);
        cells.push(cell(format!("{row}_role"), [x[0], y0, x[2], y1], SMALL_MM, Left, Fit::default(), typed(role)));
        for (column, x0, x1) in [("name", x[2], x[3]), ("signature", x[3], x[4]), ("date", x[4], x[5])] {
            cells.push(cell(format!("{row}_{column}"), [x0, y0, x1, y1], SMALL_MM, Left, Fit::default(), reads(row, column)));
        }
    }
    let centred = Fit { wrap: true, middle: true, ..Fit::default() };
    let material = if assembly { Vec::new() } else { vec![field(Component, "material")] };
    let mut right = vec![
        cell("identification_number".into(), [-120.0, 40.0, 0.0, 55.0], 5.0, Centre, Fit::default(), vec![field(Drawing, "number")]),
        cell("title".into(), [-120.0, 15.0, -50.0, 40.0], 5.0, Centre, centred, vec![field(Component, "name")]),
        cell("material".into(), [-120.0, 0.0, -50.0, 15.0], 3.5, Centre, centred, material),
        caption("letter_heading".into(), [-50.0, 35.0, -35.0, 40.0], SMALL_MM, "Лит."),
        caption("mass_heading".into(), [-35.0, 35.0, -18.0, 40.0], SMALL_MM, "Масса"),
        caption("scale_heading".into(), [-18.0, 35.0, 0.0, 40.0], SMALL_MM, "Масштаб"),
    ];
    // Graph 4 has a cell for each letter; one 2.5 mm letter fits the 5 mm column inside its padding.
    for (letter, x0) in [(1, -50.0), (2, -45.0), (3, -40.0)] {
        right.push(caption(format!("letter_{letter}"), [x0, 20.0, x0 + 5.0, 35.0], SMALL_MM, ""));
    }
    right.extend([
        // 3.5 mm, as the scale beside it: a longer mass with its unit still shrinks to fit.
        cell("mass".into(), [-35.0, 20.0, -18.0, 35.0], 3.5, Centre, Fit::default(), vec![field(Component, "mass")]),
        cell("scale".into(), [-18.0, 20.0, 0.0, 35.0], 3.5, Centre, Fit::default(), vec![field(Sheet, "scale")]),
        cell("sheet".into(), [-50.0, 15.0, -30.0, 20.0], SMALL_MM, Left, Fit::default(), vec![Part::Text("Лист ".into()), field(Sheet, "number")]),
        cell(
            "sheet_count".into(),
            [-30.0, 15.0, 0.0, 20.0],
            SMALL_MM,
            Left,
            Fit::default(),
            vec![Part::Text("Листов ".into()), field(Sheet, "count")],
        ),
        cell("legal_owner".into(), [-50.0, 0.0, 0.0, 15.0], 3.5, Centre, centred, vec![field(Drawing, "organization")]),
    ]);
    cells.extend(right);
    TitleBlock { size_mm: Vec2::new(185.0, 55.0), outline_line_mm: MAIN_LINE_MM, cell_line_mm: THIN_LINE_MM, cells }
}

/// GOST 2.104's Form 2, for the first or title sheet of a text document: on the left the change table
/// (two rows and its heading) over five signatory rows, each a role, a name, a signature and a date;
/// on the right graphs 2 (the designation, the drawing's number), 1 (the name, the component's), 4
/// (the letter, three cells), 7 and 8 (the sheet and the count, each under its caption) and 9 (the
/// organisation). It has no material cell. The developer's name and date and the checker's name come
/// from the newest revision; the other entries start empty, to be typed.
pub fn form_2() -> TitleBlock {
    use HAlign::{Centre, Left};
    use Source::{Component, Drawing, Revision, Sheet};
    let mut cells = change_table(2, 30.0);
    let reads = |row: &str, column: &str| match (row, column) {
        ("developed", "name") => vec![field(Revision, "designer")],
        ("developed", "date") => vec![field(Revision, "date")],
        ("checked", "name") => vec![field(Revision, "checker")],
        _ => Vec::new(),
    };
    for (at, (row, role)) in FORM_2_SIGNATORIES.into_iter().enumerate() {
        let y1 = 25.0 - at as f64 * ROW_MM;
        let (y0, x) = (y1 - ROW_MM, COLUMNS);
        cells.push(cell(format!("{row}_role"), [x[0], y0, x[2], y1], SMALL_MM, Left, Fit::default(), typed(role)));
        for (column, x0, x1) in [("name", x[2], x[3]), ("signature", x[3], x[4]), ("date", x[4], x[5])] {
            cells.push(cell(format!("{row}_{column}"), [x0, y0, x1, y1], SMALL_MM, Left, Fit::default(), reads(row, column)));
        }
    }
    let centred = Fit { wrap: true, middle: true, ..Fit::default() };
    let mut right = vec![
        cell("identification_number".into(), [-120.0, 25.0, 0.0, 40.0], 5.0, Centre, Fit::default(), vec![field(Drawing, "number")]),
        cell("title".into(), [-120.0, 0.0, -50.0, 25.0], 5.0, Centre, centred, vec![field(Component, "name")]),
        caption("letter_heading".into(), [-50.0, 20.0, -35.0, 25.0], SMALL_MM, "Лит."),
        caption("sheet_heading".into(), [-35.0, 20.0, -20.0, 25.0], SMALL_MM, "Лист"),
        caption("sheet_count_heading".into(), [-20.0, 20.0, 0.0, 25.0], SMALL_MM, "Листов"),
    ];
    for (letter, x0) in [(1, -50.0), (2, -45.0), (3, -40.0)] {
        right.push(caption(format!("letter_{letter}"), [x0, 15.0, x0 + 5.0, 20.0], SMALL_MM, ""));
    }
    right.extend([
        cell("sheet".into(), [-35.0, 15.0, -20.0, 20.0], SMALL_MM, Centre, Fit::default(), vec![field(Sheet, "number")]),
        cell("sheet_count".into(), [-20.0, 15.0, 0.0, 20.0], SMALL_MM, Centre, Fit::default(), vec![field(Sheet, "count")]),
        cell("legal_owner".into(), [-50.0, 0.0, 0.0, 15.0], 3.5, Centre, centred, vec![field(Drawing, "organization")]),
    ]);
    cells.extend(right);
    TitleBlock { size_mm: Vec2::new(185.0, 40.0), outline_line_mm: MAIN_LINE_MM, cell_line_mm: THIN_LINE_MM, cells }
}

/// GOST 2.104's Form 2a, for a drawing's later sheets: the change table (two rows and its heading) on
/// the left, graph 2 (the designation, the drawing's number) and graph 7 (the sheet, under its
/// caption) on the right.
pub fn form_2a() -> TitleBlock {
    let mut cells = change_table(2, 5.0);
    let number = vec![field(Source::Drawing, "number")];
    cells.push(cell("identification_number".into(), [-120.0, 0.0, -10.0, 15.0], 5.0, HAlign::Centre, Fit::default(), number));
    // 1.8 mm, as "Лист" at 2.5 mm is wider than the 10 mm column inside its padding.
    cells.push(caption("sheet_heading".into(), [-10.0, 8.0, 0.0, 15.0], SMALLEST_MM, "Лист"));
    let sheet = vec![field(Source::Sheet, "number")];
    cells.push(cell("sheet".into(), [-10.0, 0.0, 0.0, 8.0], 3.5, HAlign::Centre, Fit::default(), sheet));
    TitleBlock { size_mm: Vec2::new(185.0, 15.0), outline_line_mm: MAIN_LINE_MM, cell_line_mm: THIN_LINE_MM, cells }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_logo(mut block: TitleBlock) -> TitleBlock {
        let cell = block.cells.iter_mut().find(|cell| cell.name == "identification_number").unwrap();
        let CellKind::Text(text) = &mut cell.kind else { panic!("a text cell") };
        text.image = Some(7);
        block
    }

    #[test]
    fn a_logo_does_not_hide_which_gost_form_a_block_is() {
        let form1 = with_logo(form_1(false));
        assert!(is_form_1(&form1));
        assert!(is_gost_block(Some(&form1)));
        let template = crate::drawing::template::built_in("gost-a3-part").unwrap().unwrap();
        let mut sheet = (*template.sheets[0]).clone();
        sheet.title_block = Some(form1);
        assert_eq!(following_block(&sheet), Some(form_2a()), "a later sheet still follows a logo-bearing Form 1");
        let form2 = with_logo(form_2());
        assert!(is_form_2(&form2));
        assert!(is_gost_block(Some(&form2)));
        sheet.title_block = Some(form2);
        assert_eq!(following_block(&sheet), Some(form_2a()), "a later sheet still follows a logo-bearing Form 2");
        assert!(is_gost_block(Some(&with_logo(form_2a()))));

        // A structural customization is still not mistaken for a built-in form.
        let mut moved = form_1(false);
        moved.cells[0].rect_mm[0] += 1.0;
        assert!(!is_gost_block(Some(&moved)));
        let mut renamed = form_1(false);
        renamed.cells[0].name.push_str("_custom");
        assert!(!is_gost_block(Some(&renamed)));
        let mut changed = form_1(false);
        let cell = changed.cells.iter_mut().find(|cell| cell.name == "identification_number").unwrap();
        let CellKind::Text(text) = &mut cell.kind else { panic!("a text cell") };
        text.cap_mm += 0.1;
        assert!(!is_form_1(&changed));
    }
}
