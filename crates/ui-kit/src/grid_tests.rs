use super::*;
use crate::table_row_height;
use egui::{Event, Key, Modifiers};
use solidcraft_ui_registry as registry;

/// A small in-memory table: rows of three cells (Name and Value editable, Note read-only).
struct Sheet {
    keys: Vec<String>,
    cells: Vec<[String; 3]>,
    /// Paste may add rows below the last.
    grows: bool,
    /// Value refuses to be empty.
    value_required: bool,
    /// The Value column's kind.
    value_kind: CellKind,
    /// Cells built this frame.
    drawn: usize,
    /// The Name column's room for its controls: wider than the screen makes the grid overflow.
    min_width: f32,
}

impl Sheet {
    fn new(rows: usize) -> Self {
        Sheet {
            keys: (0..rows).map(|r| format!("r{r}")).collect(),
            cells: (0..rows).map(|r| [format!("name{r}"), format!("{r} mm"), format!("note{r}")]).collect(),
            grows: false,
            value_required: false,
            value_kind: CellKind::Text,
            drawn: 0,
            min_width: 0.0,
        }
    }

    /// Apply one gesture's edits, as the app runs one command for them.
    fn apply(&mut self, edits: &[Edit]) {
        // New rows count from the rows there were when the gesture was made.
        let base = self.keys.len();
        for edit in edits {
            let row = match edit.row() {
                RowRef::Existing(key) => self.keys.iter().position(|k| k == key).unwrap(),
                RowRef::New(n) => {
                    while self.keys.len() <= base + n {
                        self.keys.push(format!("new{}", self.keys.len()));
                        self.cells.push(Default::default());
                    }
                    base + n
                }
            };
            self.cells[row][edit.col()] = edit.text().to_owned();
        }
    }

    fn cell(&self, row: usize, col: usize) -> &str {
        &self.cells[row][col]
    }
}

impl GridSource for Sheet {
    fn columns(&self) -> Vec<GridColumn> {
        vec![
            GridColumn::new("name", "Name", 1.0, CellKind::Text).flex().min_content_width(self.min_width),
            GridColumn::new("value", "Value", 1.0, self.value_kind.clone()).flex(),
            GridColumn::new("note", "Note", 1.0, CellKind::ReadOnly).flex(),
        ]
    }
    fn row_count(&self) -> usize {
        self.keys.len()
    }
    fn row_key(&self, row: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.keys[row])
    }
    fn text(&self, row: usize, col: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.cells[row][col])
    }
    fn set_cell(&mut self, _row: usize, col: usize, text: &str) -> Result<(), String> {
        if self.value_required && col == 1 && text.trim().is_empty() { Err("needs a value".into()) } else { Ok(()) }
    }
    fn add_row(&self) -> Option<Cow<'_, str>> {
        self.grows.then_some(Cow::Borrowed("Add row"))
    }
    fn drawn(&mut self, _ui: &Ui, _row: usize, _col: usize, _response: &Response, _editing: bool) {
        self.drawn += 1;
    }
}

const COMMAND: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

/// One frame of the grid `g` over `sheet`, with `events` and `modifiers` held.
fn run(ctx: &egui::Context, sheet: &mut Sheet, events: Vec<Event>, modifiers: Modifiers) -> (GridOutput, egui::FullOutput) {
    registry::clear_handles();
    sheet.drawn = 0;
    let mut out = GridOutput::default();
    let mut held = vec![Event::ModifiersChanged(modifiers)];
    held.extend(events);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(480.0, 400.0))),
        events: held,
        focused: true,
        ..Default::default()
    };
    let full = crate::test_support::raw_frame(ctx, input, |ui| {
        crate::scope(ui, |ui| out = Grid::new("g").show(ui, sheet));
    });
    (out, full)
}

fn frame(ctx: &egui::Context, sheet: &mut Sheet, events: Vec<Event>) -> GridOutput {
    run(ctx, sheet, events, Modifiers::NONE).0
}

fn key_with(key: Key, modifiers: Modifiers) -> Vec<Event> {
    vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
    ]
}

/// Press `key` with `modifiers`, apply what the gesture handed back, and let the grid settle.
fn press(ctx: &egui::Context, sheet: &mut Sheet, key: Key, modifiers: Modifiers) -> GridOutput {
    let (out, _) = run(ctx, sheet, key_with(key, modifiers), modifiers);
    sheet.apply(&out.edits);
    frame(ctx, sheet, vec![]);
    out
}

fn centre(sheet_row: &str, column: &str) -> egui::Pos2 {
    registry::rect_of(&format!("grid:g:{sheet_row}:{column}")).unwrap_or_else(|| panic!("no cell {sheet_row}:{column}")).center()
}

fn click(ctx: &egui::Context, sheet: &mut Sheet, at: egui::Pos2, modifiers: Modifiers) {
    let events = vec![
        Event::PointerMoved(at),
        Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers },
        Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers },
    ];
    run(ctx, sheet, events, modifiers);
    frame(ctx, sheet, vec![]);
}

fn selection(ctx: &egui::Context) -> (usize, usize, usize, usize) {
    Grid::selection(ctx, Grid::state_of("g")).unwrap()
}

/// A sheet of `rows`, drawn once, with the cursor on its first cell and the grid holding the keyboard.
fn focused(rows: usize) -> (egui::Context, Sheet) {
    let ctx = crate::test_support::context();
    let mut sheet = Sheet::new(rows);
    frame(&ctx, &mut sheet, vec![]);
    click(&ctx, &mut sheet, centre("r0", "name"), Modifiers::NONE);
    assert_eq!(selection(&ctx), (0, 0, 0, 0), "a click puts the cursor on the cell");
    (ctx, sheet)
}

fn copied(full: &egui::FullOutput) -> Option<String> {
    full.platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    })
}

#[test]
fn arrows_tab_enter_home_and_end_move_the_cursor() {
    let (ctx, mut sheet) = focused(4);
    let at = |ctx: &egui::Context| {
        let (r, _, c, _) = selection(ctx);
        (r, c)
    };
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::NONE);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(at(&ctx), (1, 1));
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(at(&ctx), (1, 2), "arrows stop at the row's end");
    press(&ctx, &mut sheet, Key::Tab, Modifiers::NONE);
    assert_eq!(at(&ctx), (2, 0), "Tab wraps to the next row");
    press(&ctx, &mut sheet, Key::Tab, Modifiers::SHIFT);
    assert_eq!(at(&ctx), (1, 2), "Shift+Tab wraps back");
    press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
    assert_eq!(at(&ctx), (2, 2), "Enter goes down the column");
    press(&ctx, &mut sheet, Key::Enter, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::Enter, Modifiers::SHIFT);
    assert_eq!(at(&ctx), (0, 2), "Shift+Enter goes up");
    press(&ctx, &mut sheet, Key::Home, Modifiers::NONE);
    assert_eq!(at(&ctx), (0, 0));
    press(&ctx, &mut sheet, Key::End, COMMAND);
    assert_eq!(at(&ctx), (3, 2), "Ctrl+End: the table's last cell");
    press(&ctx, &mut sheet, Key::ArrowUp, COMMAND);
    assert_eq!(at(&ctx), (0, 2), "Ctrl+Up: the column's top");
    assert!(sheet.cells.iter().enumerate().all(|(r, c)| c[0] == format!("name{r}")), "moving changes nothing");
}

#[test]
fn shift_arrows_shift_click_and_drag_select_ranges() {
    let (ctx, mut sheet) = focused(5);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::SHIFT);
    assert_eq!(selection(&ctx), (0, 1, 0, 1), "Shift+arrows grow the range from the anchor");
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(selection(&ctx), (2, 2, 1, 1), "a plain arrow collapses it");
    click(&ctx, &mut sheet, centre("r4", "note"), Modifiers::SHIFT);
    assert_eq!(selection(&ctx), (2, 4, 1, 2), "Shift+click extends from the anchor");
    // Press on one cell, move to another with the button down, release.
    let (from, to) = (centre("r1", "name"), centre("r3", "value"));
    run(
        &ctx,
        &mut sheet,
        vec![
            Event::PointerMoved(from),
            Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        ],
        Modifiers::NONE,
    );
    for step in 1..=4 {
        let at = from + (to - from) * (step as f32 / 4.0);
        run(&ctx, &mut sheet, vec![Event::PointerMoved(at)], Modifiers::NONE);
    }
    run(
        &ctx,
        &mut sheet,
        vec![Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
        Modifiers::NONE,
    );
    frame(&ctx, &mut sheet, vec![]);
    assert_eq!(selection(&ctx), (1, 3, 0, 1), "a drag selects the cells it crosses");
    assert!(Grid::editing(&ctx, Grid::state_of("g")).is_none(), "a drag never opens an editor");
    press(&ctx, &mut sheet, Key::A, COMMAND);
    assert_eq!(selection(&ctx), (0, 4, 0, 2), "Ctrl+A selects everything");
}

/// Esc collapses a range to its cursor, and the grid keeps the keyboard (#16127). egui drops the
/// focus on Esc unless the grid's focus filter keeps it, and then the grid never saw the Esc.
#[test]
fn escape_collapses_a_range_and_the_grid_keeps_the_keyboard() {
    let (ctx, mut sheet) = focused(3);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(selection(&ctx), (0, 1, 0, 0), "Shift+Down makes a range");
    press(&ctx, &mut sheet, Key::Escape, Modifiers::NONE);
    assert_eq!(selection(&ctx), (1, 1, 0, 0), "Esc collapses it to the cursor");
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(selection(&ctx), (1, 1, 1, 1), "and the arrows still move the cursor");
}

#[test]
fn copy_writes_tsv_and_an_excel_block_pastes_back_as_one_gesture() {
    let (ctx, mut sheet) = focused(4);
    sheet.cells[1][0] = "has\ttab".into();
    frame(&ctx, &mut sheet, vec![]);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::SHIFT);
    let (_, full) = run(&ctx, &mut sheet, key_with(Key::C, COMMAND), COMMAND);
    let text = copied(&full).expect("Ctrl+C puts the range on the clipboard");
    assert_eq!(text, "name0\t0 mm\tnote0\r\n\"has\ttab\"\t1 mm\tnote1");
    // Paste that text, as Excel hands it back (with its trailing CRLF), at row 2.
    click(&ctx, &mut sheet, centre("r2", "name"), Modifiers::NONE);
    let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste(format!("{text}\r\n"))], Modifiers::NONE);
    assert_eq!(out.gesture, Some(Gesture::Paste));
    let set = |row: &str, col: usize, text: &str| Edit::Set { row: RowRef::Existing(row.into()), col, text: text.into() };
    assert_eq!(
        out.edits,
        [set("r2", 0, "name0"), set("r2", 1, "0 mm"), set("r3", 0, "has\ttab"), set("r3", 1, "1 mm")],
        "one list, read-only Note skipped"
    );
    sheet.apply(&out.edits);
    assert_eq!((sheet.cell(3, 0), sheet.cell(3, 1), sheet.cell(3, 2)), ("has\ttab", "1 mm", "note3"));
    frame(&ctx, &mut sheet, vec![]);
    assert_eq!(selection(&ctx), (2, 3, 0, 2), "the pasted block becomes the range");
}

#[test]
fn a_paste_past_the_last_row_adds_rows_only_when_the_source_can() {
    let (ctx, mut sheet) = focused(2);
    click(&ctx, &mut sheet, centre("r1", "name"), Modifiers::NONE);
    let block = "a\t1\nb\t2\nc\t3".to_owned();
    let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste(block.clone())], Modifiers::NONE);
    assert_eq!(out.edits.len(), 2, "only the last row takes the paste: {:?}", out.edits);
    assert!(out.notice.is_some(), "the cut-off is said");
    sheet.grows = true;
    frame(&ctx, &mut sheet, vec![]);
    let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste(block)], Modifiers::NONE);
    assert!(out.notice.is_none());
    let new: Vec<_> =
        out.edits.iter().filter(|e| matches!(e.row(), RowRef::New(_))).map(|e| (e.row().clone(), e.col(), e.text().to_owned())).collect();
    assert_eq!(
        new,
        [(RowRef::New(0), 0, "b".into()), (RowRef::New(0), 1, "2".into()), (RowRef::New(1), 0, "c".into()), (RowRef::New(1), 1, "3".into())]
    );
}

#[test]
fn one_value_pasted_over_a_range_fills_it() {
    let (ctx, mut sheet) = focused(3);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste("9 mm\r\n".into())], Modifiers::NONE);
    sheet.apply(&out.edits);
    assert_eq!(out.edits.len(), 3);
    assert!((0..3).all(|r| sheet.cell(r, 1) == "9 mm"));
}

/// #40331: a minus sign typed or pasted into a value cell is written as `-`; a cell of words keeps it.
#[test]
fn a_minus_in_a_value_cell_is_written_as_typed_and_words_keep_theirs() {
    for (kind, pasted) in [(CellKind::Expression, "-5 mm"), (CellKind::Text, "−5 mm")] {
        let (ctx, mut sheet) = focused(3);
        sheet.value_kind = kind;
        frame(&ctx, &mut sheet, vec![]);
        // A block over a name and a value.
        let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste("A−B\t−5 mm".into())], Modifiers::NONE);
        sheet.apply(&out.edits);
        assert_eq!((sheet.cell(0, 0), sheet.cell(0, 1)), ("A−B", pasted));
        // Typed in the cell.
        click(&ctx, &mut sheet, centre("r1", "value"), Modifiers::NONE);
        for key in ["−", "5", " mm"] {
            frame(&ctx, &mut sheet, vec![Event::Text(key.into())]);
        }
        press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
        assert_eq!(sheet.cell(1, 1), pasted);
        // The text that opens the cell, with Enter right after it: over one cell, then over two.
        let opened = if pasted.starts_with('-') { "-7" } else { "−7" };
        for (modifiers, rows) in [(Modifiers::NONE, 0..1), (COMMAND, 0..2)] {
            for row in 0..2 {
                sheet.cells[row][1] = "1".into();
            }
            click(&ctx, &mut sheet, centre("r0", "value"), Modifiers::NONE);
            if modifiers == COMMAND {
                press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
            }
            frame(&ctx, &mut sheet, vec![Event::Text("−7".into())]);
            press(&ctx, &mut sheet, Key::Enter, modifiers);
            assert!((0..2).all(|row| sheet.cell(row, 1) == if rows.contains(&row) { opened } else { "1" }), "{:?}", sheet.cells);
        }
        // Pasted past the last row, into a row the paste adds: as pasted, for the source to read.
        sheet.grows = true;
        frame(&ctx, &mut sheet, vec![]);
        click(&ctx, &mut sheet, centre("r2", "name"), Modifiers::NONE);
        let (out, _) = run(&ctx, &mut sheet, vec![Event::Paste("a\t1\nA−B\t−5 mm".into())], Modifiers::NONE);
        let added: Vec<_> = out.edits.iter().filter(|e| matches!(e.row(), RowRef::New(0))).map(|e| (e.col(), e.text())).collect();
        assert_eq!(added, [(0, "A−B"), (1, "−5 mm")]);
    }
}

#[test]
fn ctrl_d_fills_the_top_row_down_as_one_gesture() {
    let (ctx, mut sheet) = focused(4);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    for _ in 0..3 {
        press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    }
    let out = press(&ctx, &mut sheet, Key::D, COMMAND);
    assert_eq!(out.gesture, Some(Gesture::Fill));
    assert_eq!(out.edits.len(), 3, "rows 1 to 3 take row 0's value: {:?}", out.edits);
    assert!((0..4).all(|r| sheet.cell(r, 1) == "0 mm"));
    // A one-row range takes the row above.
    press(&ctx, &mut sheet, Key::ArrowLeft, Modifiers::NONE);
    sheet.cells[2][0] = "above".into();
    let out = press(&ctx, &mut sheet, Key::D, COMMAND);
    assert_eq!(out.edits, [Edit::Set { row: RowRef::Existing("r3".into()), col: 0, text: "above".into() }]);
}

#[test]
fn typing_edits_enter_commits_and_moves_escape_cancels() {
    let (ctx, mut sheet) = focused(3);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    frame(&ctx, &mut sheet, vec![Event::Text("4".into())]);
    frame(&ctx, &mut sheet, vec![Event::Text("2 mm".into())]);
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")), Some(("r0".into(), 1, "42 mm".into())), "typing replaced the cell");
    let out = press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
    assert_eq!(out.edits, [Edit::Set { row: RowRef::Existing("r0".into()), col: 1, text: "42 mm".into() }]);
    assert!(out.by_key);
    assert_eq!(sheet.cell(0, 1), "42 mm");
    assert_eq!(selection(&ctx), (1, 1, 1, 1), "and moved down");
    // F2 opens with the text selected; Escape cancels and keeps the value.
    press(&ctx, &mut sheet, Key::F2, Modifiers::NONE);
    frame(&ctx, &mut sheet, vec![]);
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")).map(|e| e.2), Some("1 mm".into()));
    frame(&ctx, &mut sheet, vec![Event::Text("x".into())]);
    let out = press(&ctx, &mut sheet, Key::Escape, Modifiers::NONE);
    assert!(out.edits.is_empty() && out.cancelled.is_some());
    assert!(Grid::editing(&ctx, Grid::state_of("g")).is_none());
    assert_eq!(sheet.cell(1, 1), "1 mm");
    // Typing on a read-only cell edits nothing.
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    frame(&ctx, &mut sheet, vec![Event::Text("z".into())]);
    assert!(Grid::editing(&ctx, Grid::state_of("g")).is_none());
}

#[test]
fn escape_closes_a_cell_text_menu_before_cancelling_its_draft() {
    let (ctx, mut sheet) = focused(1);
    press(&ctx, &mut sheet, Key::F2, Modifiers::NONE);
    frame(&ctx, &mut sheet, vec![Event::Text("uncommitted draft".into())]);
    let expected = Grid::editing(&ctx, Grid::state_of("g")).unwrap();
    run(&ctx, &mut sheet, key_with(Key::F10, Modifiers::SHIFT), Modifiers::SHIFT);
    frame(&ctx, &mut sheet, vec![]);
    assert!(crate::Menu::any_open(&ctx));
    let out = press(&ctx, &mut sheet, Key::Escape, Modifiers::NONE);
    assert!(out.cancelled.is_none(), "menu Escape must preserve the pending draft");
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")), Some(expected));
    assert!(!crate::Menu::any_open(&ctx));
    let out = press(&ctx, &mut sheet, Key::Escape, Modifiers::NONE);
    assert!(out.cancelled.is_some(), "the next Escape still cancels the edit");
    assert!(Grid::editing(&ctx, Grid::state_of("g")).is_none());
    assert_eq!(sheet.cell(0, 0), "name0");
}

#[test]
fn ctrl_enter_writes_one_value_to_every_selected_cell() {
    let (ctx, mut sheet) = focused(3);
    // From Note (read-only) down and left: the range holds every column, the cursor is on Name.
    press(&ctx, &mut sheet, Key::End, Modifiers::NONE);
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowLeft, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowLeft, Modifiers::SHIFT);
    frame(&ctx, &mut sheet, vec![Event::Text("same".into())]);
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")).map(|e| e.2), Some("same".into()));
    assert_eq!(selection(&ctx), (0, 1, 0, 2), "typing keeps the range");
    let out = press(&ctx, &mut sheet, Key::Enter, COMMAND);
    assert_eq!(out.gesture, Some(Gesture::CommitAll));
    assert_eq!(out.edits.len(), 4, "Name and Value of both rows, Note is read-only: {:?}", out.edits);
    assert!((0..2).all(|r| sheet.cell(r, 0) == "same" && sheet.cell(r, 1) == "same" && sheet.cell(r, 2) == format!("note{r}")));
}

#[test]
fn delete_clears_and_a_refused_cell_keeps_its_value_with_the_reason() {
    let (ctx, mut sheet) = focused(2);
    sheet.value_required = true;
    press(&ctx, &mut sheet, Key::ArrowDown, Modifiers::SHIFT);
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::SHIFT);
    let out = press(&ctx, &mut sheet, Key::Delete, Modifiers::NONE);
    assert_eq!(out.gesture, Some(Gesture::Clear));
    assert_eq!(out.edits, [Edit::Clear { row: RowRef::Existing("r0".into()), col: 0 }, Edit::Clear { row: RowRef::Existing("r1".into()), col: 0 }]);
    assert_eq!(out.refused.as_deref(), Some("needs a value"));
    assert_eq!((sheet.cell(0, 0), sheet.cell(0, 1)), ("", "0 mm"));
    // A refused commit by Enter keeps the edit open.
    press(&ctx, &mut sheet, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(selection(&ctx), (0, 0, 1, 1));
    press(&ctx, &mut sheet, Key::F2, Modifiers::NONE);
    // F2 selected the text: Delete in the box empties it.
    frame(&ctx, &mut sheet, key_with(Key::Delete, Modifiers::NONE));
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")).map(|e| e.2), Some(String::new()));
    let out = press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
    assert_eq!(out.refused.as_deref(), Some("needs a value"));
    assert!(Grid::editing(&ctx, Grid::state_of("g")).is_some(), "the edit stays open to correct");
}

#[test]
fn refuse_reopens_a_keyboard_commit_with_its_text() {
    let (ctx, mut sheet) = focused(2);
    frame(&ctx, &mut sheet, vec![Event::Text("taken".into())]);
    let (out, _) = run(&ctx, &mut sheet, key_with(Key::Enter, Modifiers::NONE), Modifiers::NONE);
    assert_eq!(out.edits.len(), 1);
    // The app's command said no: nothing applied, the edit comes back.
    Grid::refuse(&ctx, Grid::state_of("g"), "there is already one");
    frame(&ctx, &mut sheet, vec![]);
    assert_eq!(Grid::editing(&ctx, Grid::state_of("g")), Some(("r0".into(), 0, "taken".into())));
    assert_eq!(sheet.cell(0, 0), "name0");
}

#[test]
fn editing_grid_cell_has_one_inside_focus_or_error_ring_without_corner_fragments() {
    let (ctx, mut sheet) = focused(2);
    sheet.value_required = true;
    press(&ctx, &mut sheet, Key::ArrowRight, Modifiers::NONE);
    press(&ctx, &mut sheet, Key::F2, Modifiers::NONE);
    let t = solidcraft_theme::Tokens::get();
    for error in [false, true] {
        if error {
            frame(&ctx, &mut sheet, key_with(Key::Delete, Modifiers::NONE));
            let out = press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
            assert_eq!(out.refused.as_deref(), Some("needs a value"));
        }
        let (_, output) = run(&ctx, &mut sheet, vec![], Modifiers::NONE);
        let rect = registry::rect_of("grid:g:r0:value").unwrap();
        let mut rings = Vec::new();
        for s in &output.shapes {
            crate::test_support::each_shape(&s.shape, &mut |shape| {
                if let egui::Shape::Rect(r) = shape
                    && r.stroke.width > 0.0
                    && r.rect.width() <= rect.width() + 8.0
                    && r.rect.intersects(rect)
                {
                    assert!(s.clip_rect.contains_rect(r.rect), "no clipped outer ring: {r:?}");
                    rings.push(r.clone());
                }
            });
        }
        assert_eq!(rings.len(), 1, "error {error}: {rings:?}");
        assert_eq!(rings[0].rect, rect);
        assert_eq!(rings[0].stroke_kind, egui::StrokeKind::Inside);
        assert_eq!(rings[0].corner_radius, egui::CornerRadius::same(t.control_radius));
        assert_eq!(rings[0].stroke, if error { egui::Stroke::new(1.0, t.form_error) } else { egui::Stroke::new(1.5, crate::selection_ink(&t)) });
    }
}

#[test]
fn only_the_visible_rows_of_ten_thousand_are_built() {
    let ctx = crate::test_support::context();
    let mut sheet = Sheet::new(10_000);
    frame(&ctx, &mut sheet, vec![]);
    let started = std::time::Instant::now();
    for _ in 0..10 {
        frame(&ctx, &mut sheet, vec![]);
    }
    let per_frame = started.elapsed().as_secs_f64() * 100.0;
    let visible = (400.0 / table_row_height()).ceil() as usize + 1;
    assert!(sheet.drawn <= visible * 3, "{} cells built for about {visible} visible rows", sheet.drawn);
    assert!(registry::rect_of("dialog:table:g:r9999").is_none());
    eprintln!("10,000-row grid: {per_frame:.2} ms a frame");
}

#[test]
fn every_cell_reads_as_column_and_row_with_its_value() {
    let ctx = crate::test_support::context();
    ctx.enable_accesskit();
    let mut sheet = Sheet::new(2);
    frame(&ctx, &mut sheet, vec![]);
    let (_, full) = run(&ctx, &mut sheet, vec![], Modifiers::NONE);
    let tree = full.platform_output.accesskit_update.expect("accesskit is on");
    let cell = tree.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Value, r1")).expect("a cell named by column and row");
    assert_eq!(cell.value(), Some("1 mm"));
    assert!(registry::rect_of("grid:g:r1:value").is_some(), "and a stable handle");
    assert!(registry::rect_of("dialog:table:g:r1:cell:Value").is_some(), "the table's own handles stay");
}

/// A grid says how much wider its columns are than what it shows: none when they fit, and the
/// difference when a column needs more room than the screen has, so a host can grow by that much.
#[test]
fn overflow_is_how_much_wider_the_columns_are_than_the_grid() {
    let ctx = egui::Context::default();
    let mut sheet = Sheet::new(2);
    assert_eq!(frame(&ctx, &mut sheet, vec![]).overflow, 0.0, "flexible columns fit");
    sheet.min_width = 900.0;
    frame(&ctx, &mut sheet, vec![]);
    let overflow = frame(&ctx, &mut sheet, vec![]).overflow;
    let viewport = registry::rect_of("dialog:table:g:viewport").expect("the grid's viewport");
    let content = registry::count_of("dialog:table:g:content_width").expect("the grid's content width") as f32;
    assert!(overflow > 900.0 - 480.0, "{overflow}");
    assert!((overflow - (content - viewport.width())).abs() < 1.0, "{overflow} against {content} - {}", viewport.width());
}

/// A favourite and its original row can share a table without sharing widget identity or edits.
#[test]
fn sections_share_one_table_but_keep_independent_editors_for_repeated_row_keys() {
    let ctx = crate::test_support::context();
    let mut first = Sheet::new(1);
    let mut second = Sheet::new(1);
    second.grows = true;
    let mut draw = |events: Vec<Event>| {
        registry::clear_handles();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 500.0))),
            events,
            focused: true,
            ..Default::default()
        };
        crate::test_support::raw_frame(&ctx, input, |ui| {
            crate::scope(ui, |ui| {
                let columns = first.columns();
                let layout: Vec<_> = columns.iter().map(|c| c.layout(None)).collect();
                table_custom(ui, "sections", &layout, "Empty", |ui, table| {
                    table.headers(ui, |_, _| false);
                    for (id, sheet) in [("first", &mut first), ("second", &mut second)] {
                        table.group(ui, id, id, sheet.row_count(), &mut true);
                        let out = Grid::new(id).show_in(ui, table, sheet, |_, _, _| {});
                        sheet.apply(&out.edits);
                    }
                });
            });
        });
    };
    draw(vec![]);
    draw(vec![]);
    let first_row = registry::rect_of("dialog:table:sections:first:r0").unwrap();
    let second_row = registry::rect_of("dialog:table:sections:second:r0").unwrap();
    assert!(first_row.bottom() < second_row.top());
    for section in ["first", "second"] {
        let cell = registry::rect_of(&format!("dialog:table:sections:{section}:r0:cell:Value")).unwrap();
        assert_eq!(cell.x_range(), registry::rect_of("dialog:column:sections:Value").unwrap().x_range());
        assert_eq!(registry::rect_of(&format!("dialog:column:{section}:Value")), registry::rect_of("dialog:column:sections:Value"));
        assert_eq!(registry::rect_of(&format!("dialog:table:{section}:r0:cell:Value")), Some(cell));
        assert_eq!(registry::rect_of(&format!("dialog:table:{section}:r0")), registry::rect_of(&format!("dialog:table:sections:{section}:r0")));
    }
    assert_eq!(registry::rect_of("dialog:table:second:add"), registry::rect_of("dialog:table:sections:add"));
    assert!(registry::handle_at("dialog:table:second:add").is_some());
    Grid::select(&ctx, Grid::state_of("second"), "r0", 0, 1);
    draw(vec![]);
    draw(vec![Event::Text("changed".into())]);
    draw(vec![]);
    draw(key_with(Key::Enter, Modifiers::NONE));
    draw(vec![]);
    assert_eq!(first.cell(0, 1), "0 mm");
    assert_eq!(second.cell(0, 1), "changed");
    assert!(Grid::editing(&ctx, Grid::state_of("first")).is_none());
}

/// A pin-table fixture with text, choice dropdown, check and read-only columns.
struct PinSheet {
    rows: Vec<(String, String, bool)>,
    drawn: usize,
}

impl PinSheet {
    fn new(count: usize) -> Self {
        PinSheet {
            rows: (0..count).map(|i| (format!("PA{i}"), if i.is_multiple_of(2) { "Input" } else { "Output" }.into(), i.is_multiple_of(3))).collect(),
            drawn: 0,
        }
    }
}

impl GridSource for PinSheet {
    fn columns(&self) -> Vec<GridColumn> {
        vec![
            GridColumn::new("pin", "Pin", 0.5, CellKind::ReadOnly),
            GridColumn::new("name", "Name", 1.2, CellKind::Text).flex(),
            GridColumn::new("dir", "Direction", 1.0, CellKind::Choice(vec!["Input".into(), "Output".into(), "Power".into()])),
            GridColumn::new("inv", "Invert", 0.5, CellKind::Check),
        ]
    }
    fn row_count(&self) -> usize {
        self.rows.len()
    }
    fn row_key(&self, row: usize) -> Cow<'_, str> {
        Cow::Owned(format!("p{row}"))
    }
    fn text(&self, row: usize, col: usize) -> Cow<'_, str> {
        match col {
            0 => Cow::Owned((row + 1).to_string()),
            1 => Cow::Borrowed(&self.rows[row].0),
            2 => Cow::Borrowed(&self.rows[row].1),
            3 => Cow::Borrowed(if self.rows[row].2 { "true" } else { "false" }),
            _ => Cow::Borrowed(""),
        }
    }
    fn set_cell(&mut self, row: usize, col: usize, text: &str) -> Result<(), String> {
        match col {
            1 => self.rows[row].0 = text.to_owned(),
            2 => self.rows[row].1 = text.to_owned(),
            3 => self.rows[row].2 = text == "true",
            _ => {}
        }
        Ok(())
    }
    fn add_row(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed("Add pin"))
    }
    fn drawn(&mut self, _ui: &Ui, _row: usize, _col: usize, _response: &Response, _editing: bool) {
        self.drawn += 1;
    }
}

#[test]
fn compact_grid_shows_more_rows_and_keeps_editors_and_choices_unclipped() {
    for dark in [false, true] {
        let t = solidcraft_theme::Tokens::themed(dark, solidcraft_theme::ColorVision::default());
        let _tokens = solidcraft_theme::scoped_tokens(t);
        for ppp in [1.0, 2.0] {
            let ctx = crate::test_support::context();
            ctx.set_pixels_per_point(ppp);
            ctx.global_style_mut(|s| s.animation_time = 0.0);
            let mut regular = PinSheet::new(200);
            let mut compact = PinSheet::new(200);
            let mut now = 0.0_f64;
            let mut run_one = |id: &str, density: TableDensity, sheet: &mut PinSheet, events: Vec<Event>, modifiers: Modifiers| {
                registry::clear_handles();
                sheet.drawn = 0;
                now += 1.0;
                let mut out = GridOutput::default();
                let mut held = vec![Event::ModifiersChanged(modifiers)];
                held.extend(events);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(520.0, 360.0))),
                    time: Some(now),
                    events: held,
                    focused: true,
                    ..Default::default()
                };
                let full = crate::test_support::raw_frame(&ctx, input, |ui| {
                    crate::scope(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt(("scroll", id)).max_height(360.0).show(ui, |ui| {
                            out = Grid::new(id).density(density).show(ui, sheet);
                        });
                    });
                });
                (out, full)
            };
            run_one("reg_pins", TableDensity::Regular, &mut regular, vec![], Modifiers::NONE);
            let regular_rows = regular.drawn / 4;
            let reg_r0 = registry::rect_of("dialog:table:reg_pins:p0").unwrap();
            assert_eq!(reg_r0.height(), table_row_height());

            run_one("cmp_pins", TableDensity::Compact, &mut compact, vec![], Modifiers::NONE);
            let compact_rows = compact.drawn / 4;
            let cmp_r0 = registry::rect_of("dialog:table:cmp_pins:p0").unwrap();
            let cmp_r1 = registry::rect_of("dialog:table:cmp_pins:p1").unwrap();
            assert_eq!(cmp_r0.height(), crate::compact_table_row_height());
            assert_eq!(cmp_r0.bottom(), cmp_r1.top());
            assert!(compact_rows > regular_rows, "dark={dark} ppp={ppp}: compact ({compact_rows}) must show more rows than regular ({regular_rows})");
            assert!(registry::rect_of("dialog:table:cmp_pins:p199").is_none(), "off-screen rows stay virtualised");

            // Jump to the last row with Ctrl+End: reveal_row scrolls it into view using compact height.
            let cell = registry::rect_of("grid:cmp_pins:p0:name").unwrap().center();
            run_one(
                "cmp_pins",
                TableDensity::Compact,
                &mut compact,
                vec![
                    Event::PointerMoved(cell),
                    Event::PointerButton { pos: cell, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
                    Event::PointerButton { pos: cell, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
                ],
                Modifiers::NONE,
            );
            run_one("cmp_pins", TableDensity::Compact, &mut compact, vec![], Modifiers::NONE);
            assert_eq!(Grid::selection(&ctx, Grid::state_of("cmp_pins")), Some((0, 0, 1, 1)));
            run_one("cmp_pins", TableDensity::Compact, &mut compact, key_with(Key::End, COMMAND), COMMAND);
            for _ in 0..8 {
                run_one("cmp_pins", TableDensity::Compact, &mut compact, vec![], Modifiers::NONE);
            }
            assert_eq!(Grid::selection(&ctx, Grid::state_of("cmp_pins")), Some((199, 199, 3, 3)));
            let last = registry::rect_of("dialog:table:cmp_pins:p199").expect("Ctrl+End reveals row 199");
            assert_eq!(last.height(), crate::compact_table_row_height());
            assert!(last.top() >= 0.0 && last.bottom() <= 360.0, "row 199 scrolled into the 360 pt viewport: {last:?}");
            assert!(registry::rect_of("dialog:table:cmp_pins:p0").is_none(), "row 0 scrolled out of view");

            // Move left to the Name column (col 1) on row 199, open inline editor, verify no vertical clipping and commit.
            run_one("cmp_pins", TableDensity::Compact, &mut compact, key_with(Key::ArrowLeft, Modifiers::NONE), Modifiers::NONE);
            run_one("cmp_pins", TableDensity::Compact, &mut compact, key_with(Key::ArrowLeft, Modifiers::NONE), Modifiers::NONE);
            assert_eq!(Grid::selection(&ctx, Grid::state_of("cmp_pins")), Some((199, 199, 1, 1)));
            run_one("cmp_pins", TableDensity::Compact, &mut compact, key_with(Key::F2, Modifiers::NONE), Modifiers::NONE);
            let (_, edit_out) = run_one("cmp_pins", TableDensity::Compact, &mut compact, vec![Event::Text("MOSI".into())], Modifiers::NONE);
            let edit_rect = registry::rect_of("grid:cmp_pins:p199:name").unwrap();
            assert!(edit_rect.height() <= crate::compact_table_row_height());
            let mosi = edit_out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "MOSI" => Some((s.clip_rect, text)),
                    _ => None,
                })
                .expect("edited text is painted");
            let text_rect = egui::Rect::from_min_size(mosi.1.pos, mosi.1.galley.size());
            assert!(
                mosi.0.top() <= text_rect.top() + 0.5 && mosi.0.bottom() >= text_rect.bottom() - 0.5,
                "dark={dark} ppp={ppp}: compact editor text clipped: {text_rect:?} vs {:?}",
                mosi.0
            );
            let (out, _) = run_one("cmp_pins", TableDensity::Compact, &mut compact, key_with(Key::Enter, Modifiers::NONE), Modifiers::NONE);
            assert_eq!(out.edits, [Edit::Set { row: RowRef::Existing("p199".into()), col: 1, text: "MOSI".into() }]);
        }
    }
}

#[test]
fn embedded_grid_inherits_compact_density_from_its_outer_table() {
    let ctx = crate::test_support::context();
    let mut sheet = Sheet::new(4);
    registry::clear_handles();
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))), focused: true, ..Default::default() };
    crate::test_support::raw_frame(&ctx, input, |ui| {
        crate::scope(ui, |ui| {
            let columns = sheet.columns();
            let layout: Vec<_> = columns.iter().map(|c| c.layout(None)).collect();
            table_custom(ui, "outer_compact", &layout, "Empty", |ui, table| {
                table.compact();
                table.headers(ui, |_, _| false);
                table.group(ui, "grp", "Group", sheet.row_count(), &mut true);
                Grid::new("inner").show_in(ui, table, &mut sheet, |_, _, _| {});
            });
        });
    });
    let r0 = registry::rect_of("dialog:table:outer_compact:inner:r0").unwrap();
    let r1 = registry::rect_of("dialog:table:outer_compact:inner:r1").unwrap();
    assert_eq!(r0.height(), crate::compact_table_row_height());
    assert_eq!(r1.height(), crate::compact_table_row_height());
    assert_eq!(r0.bottom(), r1.top());
}

/// A cell that holds a value paints a real minus sign, at rest and while it is edited; what it edits
/// and copies keeps the `-`. A cell of words paints its text as it is.
#[test]
fn a_value_cell_paints_a_minus_sign_and_copies_a_hyphen() {
    for (kind, minus) in [(CellKind::Number { unit: "mm".into() }, true), (CellKind::Expression, true), (CellKind::Text, false)] {
        for text in ["-5 mm", "-0.001 mm"] {
            let painted = if minus { text.replace('-', "−") } else { text.to_owned() };
            let (ctx, mut sheet) = focused(2);
            sheet.value_kind = kind.clone();
            sheet.cells[0][1] = text.into();
            sheet.cells[0][0] = "-5 name".into();
            let texts = |full: &egui::FullOutput| crate::test_support::text_shapes(full).map(|t| t.galley.text().to_owned()).collect::<Vec<_>>();
            click(&ctx, &mut sheet, centre("r0", "value"), Modifiers::NONE);
            let at_rest = texts(&run(&ctx, &mut sheet, vec![], Modifiers::NONE).1);
            assert!(at_rest.contains(&painted), "{kind:?} at rest: {at_rest:?}");
            assert!(at_rest.contains(&"-5 name".to_owned()), "{kind:?}: a name is painted as it is: {at_rest:?}");
            let (_, full) = run(&ctx, &mut sheet, key_with(Key::C, COMMAND), COMMAND);
            assert_eq!(copied(&full).as_deref(), Some(text), "{kind:?}: what the cell copies");
            press(&ctx, &mut sheet, Key::F2, Modifiers::NONE);
            let in_edit = texts(&run(&ctx, &mut sheet, vec![], Modifiers::NONE).1);
            assert!(in_edit.contains(&painted), "{kind:?} in edit: {in_edit:?}");
            assert_eq!(Grid::editing(&ctx, Grid::state_of("g")).map(|edit| edit.2).as_deref(), Some(text), "{kind:?}: the text being edited");
            let out = press(&ctx, &mut sheet, Key::Enter, Modifiers::NONE);
            assert!(out.edits.is_empty(), "{kind:?}: looking at a cell writes nothing: {:?}", out.edits);
            assert_eq!(sheet.cell(0, 1), text);
        }
    }
}
