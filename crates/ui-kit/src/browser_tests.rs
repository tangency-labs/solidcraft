//! The Browser driven by a fake host, no app: what each click, key and drag returns. The host keeps
//! its own selection, visibility and folds, and applies the panel's events after each frame, as an
//! app does.
use super::*;
use crate::menu::Item;
use crate::test_support::{context, each_shape, raw_frame};
use crate::{Status, StatusTip};
use egui::{Event as Input, Modifiers, PointerButton, RawInput};
use serde_json::json;
use std::cell::{Cell, RefCell};

const BODIES: [(NodeId, &str); 3] = [(2, "A"), (3, "B"), (4, "C")];
const GROUP: NodeId = 5;
const SETTINGS: NodeId = 6;
/// The item inside G, when the host has it (`in_g`).
const D: NodeId = 7;

fn group_menu() -> Vec<Item> {
    vec![Item::action("ui.rename", "Rename", "rename"), Item::sep(), Item::action("ui.ungroup", "Ungroup", "folder").with(json!({ "group": 5 }))]
}

/// #27402: Right on an open row goes to its first item and Left on an item goes back to the row
/// holding it; on a row that can fold they still open and close it first.
#[test]
fn right_goes_into_an_open_row_and_left_back_to_the_row_holding_the_item() {
    use egui::Key::{ArrowLeft, ArrowRight};
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.host.borrow_mut().g_child = true;
    rig.frame(Vec::new());
    rig.click(rig.at("row:G"));
    assert_eq!(rig.key(ArrowRight, Modifiers::NONE), vec![Event::Select { id: 9, how: How::Only }]);
    assert_eq!(rig.key(ArrowLeft, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }]);
    assert_eq!(rig.key(ArrowLeft, Modifiers::NONE), vec![Event::Fold { id: GROUP, open: false }]);
    // A closed row at the top has nowhere to go.
    rig.frame(Vec::new());
    assert_eq!(rig.key(ArrowLeft, Modifiers::NONE), Vec::new());
    assert_eq!(rig.key(ArrowRight, Modifiers::NONE), vec![Event::Fold { id: GROUP, open: true }]);
    // A body's folder can't be selected, so Left stays on the body.
    rig.click(rig.at("row:A"));
    assert_eq!(rig.key(ArrowLeft, Modifiers::NONE), Vec::new());
}

/// Left and Right arriving together on an open row close it and go nowhere: its items are about
/// to be hidden.
#[test]
fn left_and_right_in_one_frame_do_not_go_into_the_closing_row() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.host.borrow_mut().g_child = true;
    rig.frame(Vec::new());
    rig.click(rig.at("row:G"));
    let press = |key| Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let events = rig.frame(vec![press(egui::Key::ArrowLeft), press(egui::Key::ArrowRight)]);
    assert_eq!(events, vec![Event::Fold { id: GROUP, open: false }]);
}

/// The keys move over the rows on screen: a query typed this frame is not drawn yet, so its
/// matches are not reachable until it is.
#[test]
fn the_keys_do_not_reach_a_match_that_is_not_drawn_yet() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.search.set(true);
    rig.frame(Vec::new());
    rig.state.borrow_mut().set_query("c");
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    rig.click(rig.at("row:C"));
    rig.state.borrow_mut().set_query("a");
    rig.frame(Vec::new());
    // C is the last row drawn, so Down stays on it rather than reaching A.
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 4, how: How::Only }]);
}

/// The fake host: a Bodies folder holding A, B and C (and `extra` more), a group G, and a
/// settings row that is no item.
struct Host {
    selected: Vec<NodeId>,
    hidden: Vec<NodeId>,
    folds: FoldMemory,
    extra: usize,
    /// How the bodies are renamed.
    rename: Rename,
    /// When C's drag starts, the host adds this undrawn item to the set, with its own data.
    hidden_in_drag: Option<NodeId>,
    /// G's own drop rule: the one zone it takes.
    g_takes: Option<Zone>,
    /// B is laid out by the host itself, out of view: passed, not drawn.
    pass_b: bool,
    /// G holds an item D.
    in_g: bool,
    /// G holds one item while open.
    g_child: bool,
    /// G has no fold: its rows are always shown.
    g_flat: bool,
    /// Each row's response this frame.
    outs: RefCell<Vec<(NodeId, RowOut)>>,
}

impl Default for Host {
    fn default() -> Self {
        Host {
            selected: Vec::new(),
            hidden: Vec::new(),
            folds: FoldMemory::default(),
            extra: 0,
            rename: Rename::Inline,
            hidden_in_drag: None,
            g_takes: None,
            pass_b: false,
            in_g: false,
            g_child: false,
            g_flat: false,
            outs: RefCell::new(Vec::new()),
        }
    }
}

impl Host {
    /// One row, its response kept; on C's drag start the host hands the panel its own set.
    fn emit(&self, rows: &mut Rows<'_>, node: Node<'_>) {
        let id = node.id;
        let out = rows.row(node);
        if out.drag_started
            && id == 4
            && let Some(hidden) = self.hidden_in_drag
        {
            rows.drag_with(vec![4, hidden], Some(Payload::new("C and a closed group's item")));
        }
        self.outs.borrow_mut().push((id, out));
    }

    fn rows(&self, rows: &mut Rows<'_>) {
        self.outs.borrow_mut().clear();
        let open = self.folds.is_open("bodies", true);
        self.emit(
            rows,
            Node {
                id: 1,
                key: "bodies",
                row: Row { fold: Some(open), eye: Some(!self.hidden.contains(&1)), icon: "folder", label: "Bodies", ..Default::default() },
                click_folds: true,
                drops: Drops { before: false, into: true },
                ..Default::default()
            },
        );
        if open {
            let extra: Vec<(NodeId, String)> = (0..self.extra).map(|i| (100 + i as NodeId, format!("Body {i}"))).collect();
            let mut bodies: Vec<(NodeId, &str)> = BODIES.to_vec();
            bodies.extend(extra.iter().map(|(id, label)| (*id, label.as_str())));
            for (id, label) in bodies {
                if id == 3 && self.pass_b {
                    let rect = Rect::from_min_size(rows.ui().cursor().min, egui::vec2(120.0, 20.0));
                    rows.pass(id, 1, Selectable::Yes(0), rect);
                    continue;
                }
                self.emit(
                    rows,
                    Node {
                        id,
                        key: label,
                        row: Row {
                            depth: 1,
                            eye: Some(!self.hidden.contains(&id)),
                            icon: "body",
                            label,
                            name: true,
                            selected: self.selected.contains(&id),
                            ..Default::default()
                        },
                        select: Selectable::Yes(0),
                        rename: self.rename,
                        drag: Some(0),
                        drops: Drops { before: true, into: false },
                        ..Default::default()
                    },
                );
            }
        }
        let g_takes = self.g_takes;
        let g_rule = move |_: &Dragged, zone: Zone| Some(zone) == g_takes;
        self.emit(
            rows,
            Node {
                id: GROUP,
                accept: g_takes.is_some().then_some(&g_rule as &dyn Fn(&Dragged, Zone) -> bool),
                key: "g",
                row: Row {
                    fold: (!self.g_flat).then(|| self.folds.is_open("g", true)),
                    icon: "folder",
                    label: "G",
                    name: true,
                    ..Default::default()
                },
                select: Selectable::Yes(1),
                drag: Some(1),
                drops: Drops { before: true, into: true },
                menu: NodeMenu::Items(&group_menu),
                ..Default::default()
            },
        );
        if self.in_g && self.folds.is_open("g", true) {
            self.emit(
                rows,
                Node {
                    id: D,
                    key: "D",
                    row: Row { depth: 1, icon: "body", label: "D", selected: self.selected.contains(&D), ..Default::default() },
                    select: Selectable::Yes(0),
                    ..Default::default()
                },
            );
        }
        if self.g_child && self.folds.is_open("g", true) {
            let row = Row { depth: 1, icon: "body", label: "In G", ..Default::default() };
            self.emit(rows, Node { id: 9, key: "in_g", row, select: Selectable::Yes(0), ..Default::default() });
        }
        self.emit(
            rows,
            Node {
                id: SETTINGS,
                key: "settings",
                row: Row { icon: "settings", label: "Settings", ..Default::default() },
                menu: NodeMenu::Host,
                ..Default::default()
            },
        );
    }

    fn apply(&mut self, events: &[Event]) {
        for event in events {
            match event {
                Event::Select { id, how } => match how {
                    How::Only => self.selected = vec![*id],
                    How::Toggle if self.selected.contains(id) => self.selected.retain(|s| s != id),
                    How::Toggle => self.selected.push(*id),
                    How::Range(ids) => self.selected.clone_from(ids),
                    How::RangeAdd(ids) => {
                        for id in ids {
                            if !self.selected.contains(id) {
                                self.selected.push(*id);
                            }
                        }
                    }
                },
                Event::Eye { id, visible: false } => self.hidden.push(*id),
                Event::Eye { id, visible: true } => self.hidden.retain(|h| h != id),
                Event::Fold { id, open } => {
                    let key = if *id == 1 { "bodies" } else { "g" };
                    self.folds.set_open(key, true, *open);
                }
                _ => {}
            }
        }
    }
}

struct Rig {
    ctx: egui::Context,
    time: Cell<f64>,
    host: RefCell<Host>,
    state: RefCell<BrowserState>,
    keyboard: Cell<bool>,
    enter_opens: Cell<bool>,
    /// Enter was still unread after the panel drew, for the window to use.
    enter_left: Cell<bool>,
    search: Cell<bool>,
    /// Whether G takes a drop inside it (the host's rule).
    into_g: Cell<bool>,
    height: Cell<f32>,
    /// The panel's options under test.
    per_row: Cell<bool>,
    scroll: Cell<bool>,
    active: Cell<bool>,
    /// The drop rule also asks for this scope (another document's drags never land).
    scope_rule: Cell<bool>,
    drawn: RefCell<Vec<Drawn>>,
    content_height: Cell<f32>,
}

impl Rig {
    fn new() -> Rig {
        let rig = Rig {
            ctx: crate::test_support::context(),
            time: Cell::new(0.0),
            host: RefCell::new(Host::default()),
            state: RefCell::new(BrowserState::default()),
            keyboard: Cell::new(false),
            enter_opens: Cell::new(true),
            enter_left: Cell::new(false),
            search: Cell::new(false),
            into_g: Cell::new(true),
            height: Cell::new(500.0),
            per_row: Cell::new(false),
            scroll: Cell::new(true),
            active: Cell::new(true),
            scope_rule: Cell::new(false),
            drawn: RefCell::new(Vec::new()),
            content_height: Cell::new(0.0),
        };
        rig.frame(Vec::new());
        rig
    }

    fn frame_with(&self, events: Vec<Input>, modifiers: Modifiers) -> Vec<Event> {
        solidcraft_ui_registry::clear_handles();
        self.time.set(self.time.get() + 1.0 / 60.0);
        let events = std::iter::once(Input::ModifiersChanged(modifiers)).chain(events).collect();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
            time: Some(self.time.get()),
            events,
            focused: true,
            ..Default::default()
        };
        let mut out = Output::default();
        let _ = crate::test_support::raw_frame(&self.ctx, input, |ui| {
            ui.set_width(280.0);
            let host = self.host.borrow();
            let mut state = self.state.borrow_mut();
            let (into_g, scope_rule) = (self.into_g.get(), self.scope_rule.get());
            let accept = move |dragged: &Dragged, target: NodeId, zone: Zone| {
                (into_g || !(target == GROUP && zone == Zone::Into)) && (!scope_rule || dragged.source.scope == 7)
            };
            let mut browser = Browser::new(&mut state, Style::default(), 7)
                .accept(&accept)
                .keyboard(self.keyboard.get())
                .enter_opens(self.enter_opens.get())
                .events_per_row(self.per_row.get())
                .scroll(self.scroll.get())
                .active(self.active.get());
            if self.search.get() {
                browser = browser.header(Header { title: "Objects", count: "6", collapsible: true, search: Some("Search") });
            }
            out = ui.allocate_ui(vec2(280.0, self.height.get()), |ui| browser.show(ui, |rows| host.rows(rows))).inner;
            self.enter_left.set(ui.input(|i| i.key_pressed(egui::Key::Enter)));
        });
        let mut events = out.events;
        if self.per_row.get() {
            events.extend(self.host.borrow().outs.borrow().iter().flat_map(|(_, row)| row.events.clone()));
        }
        self.host.borrow_mut().apply(&events);
        *self.drawn.borrow_mut() = out.drawn;
        self.content_height.set(out.content_height);
        events
    }

    /// Row `id`'s response in the last frame.
    fn out(&self, id: NodeId) -> RowOut {
        self.host.borrow().outs.borrow().iter().find(|(row, _)| *row == id).map(|(_, out)| out.clone()).unwrap_or_default()
    }

    fn frame(&self, events: Vec<Input>) -> Vec<Event> {
        self.frame_with(events, Modifiers::NONE)
    }

    /// A frame `seconds` after the last one.
    fn wait(&self, seconds: f64) -> Vec<Event> {
        self.time.set(self.time.get() + seconds);
        self.frame(Vec::new())
    }

    fn key(&self, key: egui::Key, modifiers: Modifiers) -> Vec<Event> {
        self.frame_with(vec![Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }], modifiers)
    }

    fn at(&self, name: &str) -> Pos2 {
        solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("{name} is drawn"))
    }

    fn rect(&self, id: NodeId) -> Rect {
        self.drawn.borrow().iter().find(|d| d.id == id).map(|d| d.rect).unwrap_or_else(|| panic!("row {id} is drawn"))
    }

    fn labels(&self) -> Vec<String> {
        self.drawn.borrow().iter().map(|d| d.label.clone()).collect()
    }

    fn press(&self, at: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Vec<Event> {
        self.frame_with(vec![Input::PointerMoved(at), Input::PointerButton { pos: at, button, pressed, modifiers }], modifiers)
    }

    /// A click well after the last one, so the two are never a double click.
    fn click_with(&self, at: Pos2, button: PointerButton, modifiers: Modifiers) -> Vec<Event> {
        self.time.set(self.time.get() + 1.0);
        let mut events = self.frame_with(vec![Input::PointerMoved(at)], modifiers);
        events.extend(self.press(at, button, true, modifiers));
        events.extend(self.press(at, button, false, modifiers));
        events
    }

    fn click(&self, at: Pos2) -> Vec<Event> {
        self.click_with(at, PointerButton::Primary, Modifiers::NONE)
    }

    fn click_mods(&self, at: Pos2, modifiers: Modifiers) -> Vec<Event> {
        self.click_with(at, PointerButton::Primary, modifiers)
    }

    fn double_click(&self, at: Pos2) -> Vec<Event> {
        self.time.set(self.time.get() + 1.0);
        let mut events = self.frame(vec![Input::PointerMoved(at)]);
        for pressed in [true, false, true, false] {
            events.extend(self.press(at, PointerButton::Primary, pressed, Modifiers::NONE));
        }
        events
    }

    /// Press at `from`, move past the drag threshold, then to `to`, and release there.
    fn drag(&self, from: Pos2, to: Pos2) -> Vec<Event> {
        self.time.set(self.time.get() + 1.0);
        let mut events = self.frame(vec![Input::PointerMoved(from)]);
        events.extend(self.press(from, PointerButton::Primary, true, Modifiers::NONE));
        events.extend(self.frame(vec![Input::PointerMoved(from + vec2(0.0, 8.0))]));
        events.extend(self.frame(vec![Input::PointerMoved(to)]));
        events.extend(self.frame(vec![Input::PointerMoved(to)]));
        events.extend(self.press(to, PointerButton::Primary, false, Modifiers::NONE));
        events
    }
}

#[test]
fn a_click_selects_only_that_row_cmd_toggles_and_shift_takes_the_range() {
    let rig = Rig::new();
    let (a, b, c) = (rig.at("row:A"), rig.at("row:B"), rig.at("row:C"));
    assert_eq!(rig.click(a), vec![Event::Select { id: 2, how: How::Only }]);
    assert_eq!(rig.click_mods(c, Modifiers::COMMAND), vec![Event::Select { id: 4, how: How::Toggle }]);
    assert_eq!(rig.host.borrow().selected, vec![2, 4]);
    assert_eq!(rig.click(b), vec![Event::Select { id: 3, how: How::Only }]);
    assert_eq!(rig.click_mods(a, Modifiers::SHIFT), vec![Event::Select { id: 2, how: How::Range(vec![2, 3]) }], "from the anchor, B");
    assert_eq!(rig.click_mods(c, Modifiers::SHIFT | Modifiers::COMMAND), vec![Event::Select { id: 4, how: How::RangeAdd(vec![3, 4]) }]);
    assert_eq!(rig.host.borrow().selected, vec![2, 3, 4]);
    assert_eq!(rig.state.borrow().anchor(), Some(3), "a range keeps its anchor");
}

#[test]
fn a_range_never_mixes_kinds_and_rows_that_are_no_items_only_click() {
    let rig = Rig::new();
    assert_eq!(rig.click(rig.at("row:A")), vec![Event::Select { id: 2, how: How::Only }]);
    // G is another kind of row than the bodies: Shift on it starts over from it.
    assert_eq!(rig.click_mods(rig.at("row:G"), Modifiers::SHIFT), vec![Event::Select { id: GROUP, how: How::Only }]);
    assert_eq!(rig.state.borrow().anchor(), Some(GROUP));
    assert_eq!(rig.click(rig.at("row:Settings")), vec![Event::Click(SETTINGS)], "no selection");
    assert_eq!(rig.host.borrow().selected, vec![GROUP], "the selection is unchanged");
}

#[test]
fn the_fold_arrow_folds_and_a_folder_label_click_folds_too() {
    let rig = Rig::new();
    // The click's frame drew the rows before the host had the event; the host's fold shows in the
    // rows it emits on the next frame.
    assert_eq!(rig.click(rig.at("fold:Bodies")), vec![Event::Fold { id: 1, open: false }]);
    assert_eq!(rig.labels(), ["Bodies", "A", "B", "C", "G", "Settings"], "drawn before the host folded it");
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "G", "Settings"], "the host folded it");
    assert_eq!(rig.click(rig.at("row:Bodies")), vec![Event::Click(1), Event::Fold { id: 1, open: true }]);
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "A", "B", "C", "G", "Settings"]);
}

#[test]
fn a_slower_second_click_on_a_name_opens_the_editor_and_a_double_click_opens_the_row() {
    let rig = Rig::new();
    let a = rig.at("row:A");
    assert_eq!(rig.click(a), vec![Event::Select { id: 2, how: How::Only }]);
    assert_eq!(rig.click(a), Vec::new(), "the second click is held for the double-click delay");
    assert_eq!(rig.state.borrow().renaming(), None);
    assert_eq!(rig.wait(0.4), Vec::new());
    assert_eq!(rig.state.borrow().renaming(), Some(2), "then it renames");
    rig.state.borrow_mut().cancel_rename();

    let b = rig.at("row:B");
    assert_eq!(rig.double_click(b), vec![Event::Select { id: 3, how: How::Only }, Event::Open(3)]);
    assert_eq!(rig.wait(0.4), Vec::new());
    assert_eq!(rig.state.borrow().renaming(), None, "a double-click never renames");
}

#[test]
fn a_modified_click_or_a_click_on_another_row_never_renames() {
    let rig = Rig::new();
    let (a, b) = (rig.at("row:A"), rig.at("row:B"));
    rig.click(a);
    assert_eq!(rig.click_mods(a, Modifiers::COMMAND), vec![Event::Select { id: 2, how: How::Toggle }]);
    rig.click(b);
    rig.click(a);
    rig.wait(0.4);
    assert_eq!(rig.state.borrow().renaming(), None);
}

#[test]
fn the_inline_editor_commits_on_enter_cancels_on_escape_and_reopens_when_refused() {
    let rig = Rig::new();
    rig.state.borrow_mut().start_rename(2, "A");
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert!(solidcraft_ui_registry::handle_at("rename:A").is_some(), "the editor is in A's row");
    rig.frame(vec![Input::Text("Z".into())]);
    let events = rig.key(egui::Key::Enter, Modifiers::NONE);
    assert!(matches!(events.as_slice(), [Event::Rename { id: 2, text }] if text.ends_with('Z')), "{events:?}");
    assert_eq!(rig.state.borrow().renaming(), None);

    rig.state.borrow_mut().refuse_rename(2, "Z", "That name is taken");
    assert_eq!(rig.state.borrow().renaming(), Some(2), "a refused name keeps the editor");
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert_eq!(rig.key(egui::Key::Escape, Modifiers::NONE), Vec::new(), "Escape cancels: nothing is renamed");
    assert_eq!(rig.state.borrow().renaming(), None);
}

#[test]
fn an_eye_click_sets_one_row_and_a_drag_over_the_eyes_is_one_gesture() {
    let rig = Rig::new();
    assert_eq!(rig.click(rig.at("eye:B")), vec![Event::Eye { id: 3, visible: false }]);
    assert_eq!(rig.click(rig.at("eye:B")), vec![Event::Eye { id: 3, visible: true }]);

    let (a, b, c) = (rig.at("eye:A"), rig.at("eye:B"), rig.at("eye:C"));
    let mut events = rig.frame(vec![Input::PointerMoved(a)]);
    events.extend(rig.press(a, PointerButton::Primary, true, Modifiers::NONE));
    events.extend(rig.frame(vec![Input::PointerMoved(b)]));
    events.extend(rig.frame(vec![Input::PointerMoved(c)]));
    events.extend(rig.frame(vec![Input::PointerMoved(c)]));
    events.extend(rig.press(c, PointerButton::Primary, false, Modifiers::NONE));
    assert_eq!(
        events,
        vec![
            Event::EyeGesture(Gesture::Begin),
            Event::Eye { id: 2, visible: false },
            Event::Eye { id: 3, visible: false },
            Event::Eye { id: 4, visible: false },
            Event::EyeGesture(Gesture::End),
        ]
    );
    assert_eq!(rig.host.borrow().hidden, vec![2, 3, 4]);
}

#[test]
fn a_dragged_row_moves_before_a_row_or_into_one_by_the_host_rules() {
    let rig = Rig::new();
    let (a, b, c) = (rig.at("row:A"), rig.at("row:B"), rig.at("row:C"));
    // An unselected row drags alone.
    assert_eq!(
        rig.drag(c, a),
        vec![Event::Move { ids: vec![4], target: 2, zone: Zone::Before, source: Source { scope: 7, presentation: 0 }, data: None }]
    );
    // A selected row drags the selection of its kind.
    rig.click(a);
    rig.click_mods(b, Modifiers::COMMAND);
    assert_eq!(
        rig.drag(b, c),
        vec![Event::Move { ids: vec![2, 3], target: 4, zone: Zone::Before, source: Source { scope: 7, presentation: 0 }, data: None }]
    );
    // G takes a drop before it in its top part, and inside it below that.
    let g = rig.rect(GROUP);
    assert_eq!(
        rig.drag(c, pos2(g.center().x, g.top() + 3.0)),
        vec![Event::Move { ids: vec![4], target: GROUP, zone: Zone::Before, source: Source { scope: 7, presentation: 0 }, data: None }]
    );
    assert_eq!(
        rig.drag(c, g.center()),
        vec![Event::Move { ids: vec![4], target: GROUP, zone: Zone::Into, source: Source { scope: 7, presentation: 0 }, data: None }]
    );
    rig.into_g.set(false);
    assert_eq!(rig.drag(c, g.center()), Vec::new(), "the host's rule refuses it");
    assert_eq!(rig.drag(c, c + vec2(0.0, 4.0)), Vec::new(), "never onto itself");
}

#[test]
fn another_kind_of_drag_passes_over_the_rows_untouched() {
    let rig = Rig::new();
    egui::DragAndDrop::set_payload(&rig.ctx, 9_u32);
    let g = rig.rect(GROUP).center();
    assert_eq!(rig.frame(vec![Input::PointerMoved(g)]), Vec::new());
    assert!(egui::DragAndDrop::payload::<u32>(&rig.ctx).is_some(), "the payload is left for its own target");
    egui::DragAndDrop::clear_payload(&rig.ctx);
}

#[test]
fn a_document_switch_cancels_only_its_own_drag() {
    let ctx = crate::test_support::context();
    egui::DragAndDrop::set_payload(&ctx, Dragged { source: Source { scope: 7, presentation: 0 }, class: 0, ids: vec![2], data: None });
    cancel_drag(&ctx, 8);
    assert!(egui::DragAndDrop::payload::<Dragged>(&ctx).is_some());
    cancel_drag(&ctx, 7);
    assert!(egui::DragAndDrop::payload::<Dragged>(&ctx).is_none());
}

#[test]
fn a_row_menu_returns_the_chosen_item_and_a_host_menu_returns_where_it_opened() {
    let rig = Rig::new();
    assert_eq!(rig.click_with(rig.at("row:G"), PointerButton::Secondary, Modifiers::NONE), Vec::new());
    rig.frame(Vec::new());
    assert_eq!(
        rig.click(rig.at("browser:menu:ui.ungroup")),
        vec![Event::Action { id: GROUP, action: "ui.ungroup".into(), params: Some(json!({ "group": 5 })) }]
    );
    let settings = rig.at("row:Settings");
    assert_eq!(rig.click_with(settings, PointerButton::Secondary, Modifiers::NONE), vec![Event::Menu { id: SETTINGS, at: settings }]);
}

#[test]
fn a_revealed_row_is_scrolled_into_view_and_reported_once() {
    let rig = Rig::new();
    rig.host.borrow_mut().extra = 30;
    rig.height.set(120.0);
    rig.frame(Vec::new());
    rig.state.borrow_mut().reveal(129);
    let mut revealed = Vec::new();
    // The scroll is animated: give it well over its longest run (a third of a second).
    for _ in 0..12 {
        revealed.extend(rig.wait(0.1).into_iter().filter(|e| matches!(e, Event::Revealed(_))));
    }
    assert_eq!(revealed, vec![Event::Revealed(129)]);
    assert!(rig.rect(129).bottom() <= 600.0);
}

/// #30727: rows dragged to the bottom edge of their scroll area and held there scroll it, so they
/// can be dropped where they were out of view; a press held still by that edge for a click's time
/// scrolls nothing.
#[test]
fn rows_dragged_and_held_at_the_bottom_edge_scroll_them() {
    let rig = Rig::new();
    rig.host.borrow_mut().extra = 30;
    rig.height.set(120.0);
    rig.frame(Vec::new());
    let top = rig.rect(1).top();
    let a = rig.at("row:A");
    let edge = pos2(a.x, top + 116.0);
    let folder_top = || rig.drawn.borrow().iter().find(|d| d.id == 1).map(|d| d.rect.top());
    // Pressed by the edge and held still for half a second, within egui's click time: a click,
    // not a drag to the edge.
    rig.frame(vec![Input::PointerMoved(edge)]);
    rig.press(edge, PointerButton::Primary, true, Modifiers::NONE);
    for _ in 0..30 {
        rig.frame(vec![Input::PointerMoved(edge)]);
    }
    assert_eq!(folder_top(), Some(top), "a press held still scrolls nothing");
    rig.press(edge, PointerButton::Primary, false, Modifiers::NONE);
    // A's row dragged down to the edge and held there.
    rig.time.set(rig.time.get() + 1.0);
    rig.frame(vec![Input::PointerMoved(a)]);
    rig.press(a, PointerButton::Primary, true, Modifiers::NONE);
    rig.frame(vec![Input::PointerMoved(a + vec2(0.0, 8.0))]);
    for _ in 0..30 {
        rig.frame(vec![Input::PointerMoved(edge)]);
    }
    assert!(folder_top().is_none_or(|t| t < top - 40.0), "held at the bottom edge, the rows scrolled down: {:?} from {top}", folder_top());
    rig.press(edge, PointerButton::Primary, false, Modifiers::NONE);
}

/// #30727: a row pressed by the bottom edge, dragged away and brought back to where it was pressed
/// is still dragged, so held there it scrolls the rows.
#[test]
fn a_drag_brought_back_to_its_press_point_by_the_edge_still_scrolls() {
    let rig = Rig::new();
    rig.host.borrow_mut().extra = 30;
    rig.height.set(120.0);
    rig.frame(Vec::new());
    let top = rig.rect(1).top();
    let a = rig.at("row:A");
    // The row under this point, near the bottom edge, is pressed and dragged up, then back.
    let low = pos2(a.x, top + 112.0);
    rig.time.set(rig.time.get() + 1.0);
    rig.frame(vec![Input::PointerMoved(low)]);
    rig.press(low, PointerButton::Primary, true, Modifiers::NONE);
    // Away for a few frames, as a hand moves (the drag starts on the first of them), then back.
    for step in 1..=4 {
        rig.frame(vec![Input::PointerMoved(low - vec2(0.0, 10.0 * step as f32))]);
    }
    for _ in 0..30 {
        rig.frame(vec![Input::PointerMoved(low)]);
    }
    let folder_top = rig.drawn.borrow().iter().find(|d| d.id == 1).map(|d| d.rect.top());
    assert!(folder_top.is_none_or(|t| t < top - 40.0), "back at its press point by the edge, the drag still scrolls: {folder_top:?} from {top}");
    rig.press(low, PointerButton::Primary, false, Modifiers::NONE);
}

#[test]
fn keyboard_and_search_are_off_by_default() {
    let rig = Rig::new();
    rig.click(rig.at("row:A"));
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), Vec::new());
    assert!(solidcraft_ui_registry::handle_at("browser:search").is_none(), "no header, no search");
}

#[test]
fn with_the_keyboard_on_arrows_move_the_selection_and_enter_opens() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    assert_eq!(rig.click(rig.at("row:A")), vec![Event::Select { id: 2, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 3, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::SHIFT), vec![Event::Select { id: 4, how: How::Range(vec![3, 4]) }]);
    assert_eq!(rig.key(egui::Key::Enter, Modifiers::NONE), vec![Event::Open(4)]);
    // A press outside the panel takes the keys back.
    rig.click(pos2(390.0, 590.0));
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), Vec::new());
}

/// Left and Right go out of and into a row as in a file tree: Right on an open row steps to its
/// first item, Left on an item steps out to the row holding it, and on an open row they fold.
#[test]
fn with_the_keyboard_on_left_and_right_go_out_of_and_into_a_row() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.host.borrow_mut().in_g = true;
    rig.frame(Vec::new());
    assert_eq!(rig.click(rig.at("row:G")), vec![Event::Select { id: GROUP, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Select { id: D, how: How::Only }], "into G");
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), Vec::new(), "D holds nothing");
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }], "out to G");
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), vec![Event::Fold { id: GROUP, open: false }], "an open G folds first");
    // The host draws the fold it applied after the frame.
    rig.frame(Vec::new());
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), Vec::new(), "nothing holds G");
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Fold { id: GROUP, open: true }], "a closed G opens first");
    rig.frame(Vec::new());
    // Going out moves the keyboard and a Shift range's anchor to G, as a click on G does.
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Select { id: D, how: How::Only }]);
    assert_eq!((rig.state.borrow().cursor, rig.state.borrow().anchor), (Some(D), Some(D)));
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }]);
    assert_eq!((rig.state.borrow().cursor, rig.state.borrow().anchor), (Some(GROUP), Some(GROUP)));
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), vec![Event::Select { id: 4, how: How::Only }], "Up goes on from G");
}

/// With every row a stop, rows not drawn are still rows to the keyboard: Down steps onto a row the
/// host passes over out of view, and the key's scroll is taken by that row so it comes into view;
/// Right into a branch finds an item passed over. Off, Down jumps past it, as #17931 did.
#[test]
fn the_keyboard_moves_over_rows_passed_over_out_of_view() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.host.borrow_mut().pass_b = true;
    rig.frame(Vec::new());
    rig.click(rig.at("row:A"));
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 3, how: How::Only }], "onto B, passed over");
    assert_eq!(rig.state.borrow().scroll_to, None, "B took the scroll to it");
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 4, how: How::Only }]);
    let row = |id: NodeId, depth: usize| KeyRow { id, depth, select: Selectable::Yes(0), fold: None, rename: Rename::Never, name: String::new() };
    // What `pass` and `skip` leave for the keyboard: the branch's first item, not yet drawn.
    assert_eq!(first_stop_inside(&[row(1, 0), row(2, 1), row(3, 1)], 0), Some(1));
}

/// While searching, the keyboard moves over the rows the search shows only: Up from C goes to the
/// Bodies folder, past A and B, which the search hides.
#[test]
fn while_searching_the_keyboard_skips_the_rows_the_search_hides() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.search.set(true);
    rig.frame(Vec::new());
    rig.state.borrow_mut().set_query("c");
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "C"]);
    assert_eq!(rig.click(rig.at("row:C")), vec![Event::Select { id: 4, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), Vec::new(), "up to the Bodies folder, which selects nothing");
    assert_eq!(rig.state.borrow().cursor, Some(1));
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 4, how: How::Only }], "down past A and B");
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), Vec::new(), "out to the Bodies folder");
    assert_eq!(rig.state.borrow().cursor, Some(1));
}

/// Right goes into a row with no fold whose rows are always shown (the Render workspace's
/// Output), as Left comes out of it.
#[test]
fn right_goes_into_a_row_without_a_fold() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    {
        let mut host = rig.host.borrow_mut();
        host.g_child = true;
        host.g_flat = true;
    }
    rig.frame(Vec::new());
    rig.click(rig.at("row:In G"));
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }], "out to G");
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Select { id: 9, how: How::Only }], "back in");
}

/// The arrow keys stop on folders and rows that are no item too, which take the keyboard and select
/// nothing: Left from B goes out to its Bodies folder, closes it and then has nowhere to go; Right
/// opens it and goes in to A; Up and Down step onto the folder and the Settings row.
#[test]
fn the_keys_stop_on_folders_and_rows_that_are_no_item() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.click(rig.at("row:B"));
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), Vec::new(), "out to Bodies: no selection");
    assert_eq!((rig.state.borrow().cursor, rig.state.borrow().anchor), (Some(1), Some(3)), "the keyboard is on Bodies, B anchors Shift");
    assert!(rig.state.borrow().keyed, "a key put it there: Bodies is outlined");
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), vec![Event::Fold { id: 1, open: false }], "an open folder closes");
    rig.frame(Vec::new());
    assert_eq!(rig.key(egui::Key::ArrowLeft, Modifiers::NONE), Vec::new(), "nothing holds Bodies");
    assert_eq!(rig.state.borrow().cursor, Some(1));
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Fold { id: 1, open: true }], "a closed folder opens");
    rig.frame(Vec::new());
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), vec![Event::Select { id: 2, how: How::Only }], "in to A");
    assert_eq!(rig.key(egui::Key::ArrowRight, Modifiers::NONE), Vec::new(), "A holds nothing");
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), Vec::new(), "Up from A onto Bodies");
    assert_eq!(rig.state.borrow().cursor, Some(1));
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), Vec::new(), "no row above Bodies");
    assert_eq!(rig.state.borrow().cursor, Some(1));
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 2, how: How::Only }], "Down from Bodies");
    rig.key(egui::Key::ArrowDown, Modifiers::NONE);
    rig.key(egui::Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), Vec::new(), "onto Settings, no item");
    assert_eq!(rig.state.borrow().cursor, Some(SETTINGS));
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), Vec::new(), "the last row");
    assert_eq!(rig.state.borrow().cursor, Some(SETTINGS));
    assert_eq!(rig.key(egui::Key::Enter, Modifiers::NONE), Vec::new(), "Enter on a row that is no item");
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), vec![Event::Select { id: GROUP, how: How::Only }]);
}

/// The keys go on from a folder clicked, which shows no outline (only a key shows one). On a
/// folder, Enter and F2 do nothing, since Enter acts as a click.
#[test]
fn a_folder_click_gives_the_keyboard_and_enter_on_a_folder_does_nothing() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.click(rig.at("row:B"));
    rig.frame(Vec::new());
    rig.click(rig.at("row:Bodies"));
    assert_eq!((rig.state.borrow().cursor, rig.state.borrow().keyed), (Some(1), false), "on Bodies, not outlined");
    rig.frame(Vec::new());
    rig.click(rig.at("fold:Bodies"));
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "A", "B", "C", "G", "Settings"], "open again");
    assert_eq!(rig.key(egui::Key::Enter, Modifiers::NONE), Vec::new(), "Enter on a folder");
    assert_eq!(rig.key(egui::Key::F2, Modifiers::NONE), Vec::new(), "F2 on a folder");
    assert!(rig.state.borrow().editor.is_none());
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 2, how: How::Only }], "Down from Bodies");
    // A click on an item after a key takes the outline away.
    rig.key(egui::Key::ArrowUp, Modifiers::NONE);
    assert!(rig.state.borrow().keyed);
    rig.click(rig.at("row:C"));
    assert!(!rig.state.borrow().keyed);
}

/// With events per row, a key's event waits for its row: a row the host only laid out out of view
/// gets it once it is drawn, and an event that waited too long is dropped.
#[test]
fn with_events_per_row_a_row_laid_out_out_of_view_gets_its_key_event_once_drawn() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.per_row.set(true);
    rig.host.borrow_mut().pass_b = true;
    rig.frame(Vec::new());
    assert_eq!(rig.click(rig.at("row:A")), vec![Event::Select { id: 2, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), Vec::new(), "B is not drawn: its event waits");
    rig.host.borrow_mut().pass_b = false;
    assert_eq!(rig.frame(Vec::new()), vec![Event::Select { id: 3, how: How::Only }], "B is drawn and gets it");
    assert_eq!(rig.frame(Vec::new()), Vec::new(), "once only");
    rig.host.borrow_mut().pass_b = true;
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 4, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::ArrowUp, Modifiers::NONE), Vec::new());
    rig.wait(2.0);
    rig.host.borrow_mut().pass_b = false;
    assert_eq!(rig.frame(Vec::new()), Vec::new(), "too late: dropped");
}

/// Going out and in, and Up and Down stop on every row, folders and label rows included; going in
/// never leaves the row's branch, and a row that is gone has none.
#[test]
fn going_out_and_in_and_up_and_down_stop_on_all_rows() {
    let row = |id: NodeId, depth: usize, item: bool, folder: bool| KeyRow {
        id,
        depth,
        select: if item { Selectable::Yes(0) } else { Selectable::No },
        fold: folder.then_some(true),
        rename: Rename::Never,
        name: String::new(),
    };
    // Assembly 1 > label 2 > part 3, part 4; assembly 5 > label 6 (empty); part 7 at the top;
    // assembly 8 > folder 9 > part 10.
    let keys = [
        row(1, 0, true, true),
        row(2, 1, false, false),
        row(3, 2, true, false),
        row(4, 2, true, false),
        row(5, 0, true, true),
        row(6, 1, false, false),
        row(7, 0, true, false),
        row(8, 0, true, true),
        row(9, 1, false, true),
        row(10, 2, true, false),
    ];
    assert_eq!(parent_stop(&keys, 3), Some(1), "out of part 4 to the label");
    assert_eq!(parent_stop(&keys, 9), Some(8), "out of part 10 to its folder");
    assert_eq!(parent_stop(&keys, 8), Some(7), "out of the folder to assembly 8");
    assert_eq!(parent_stop(&keys, 0), None, "nothing holds the assembly");
    assert_eq!(first_stop_inside(&keys, 0), Some(1), "into assembly 1: the label");
    assert_eq!(first_stop_inside(&keys, 4), Some(5), "into assembly 5: its label");
    assert_eq!(first_stop_inside(&keys, 6), None, "part 7 holds nothing: not assembly 8 below it");
    assert_eq!(first_stop_inside(&keys, 9), None, "the last row");
    assert_eq!(next_stop(&keys, Some(0), true), Some(1), "down onto the label");
    assert_eq!(next_stop(&keys, Some(9), false), Some(8), "up onto the folder");
    assert_eq!(next_stop(&keys, Some(9), true), Some(9), "the last item stays");
    assert_eq!(next_stop(&keys[1..2], Some(0), true), None, "a label at the end stays, unselected");
    assert_eq!(next_stop(&keys, None, true), Some(0), "no row under the keyboard: the first");
    assert_eq!(next_stop(&keys, None, false), Some(9), "or the last");
    assert_eq!(parent_stop(&keys, 99), None, "a row that is gone");
    assert_eq!(first_stop_inside(&keys, 99), None);
    assert_eq!(next_stop(&[], None, true), None, "no rows");
}

/// With Enter left to the window (a form open beside the panel), Enter after a row click opens
/// nothing and stays unread for the form's OK; the arrows still move through the rows.
#[test]
fn with_enter_left_to_the_window_enter_opens_no_row_and_the_arrows_still_move() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.enter_opens.set(false);
    assert_eq!(rig.click(rig.at("row:A")), vec![Event::Select { id: 2, how: How::Only }]);
    assert_eq!(rig.key(egui::Key::Enter, Modifiers::NONE), Vec::new(), "Enter does not open A");
    assert!(rig.enter_left.get(), "Enter is still there for the window");
    assert_eq!(rig.key(egui::Key::ArrowDown, Modifiers::NONE), vec![Event::Select { id: 3, how: How::Only }]);
    rig.enter_opens.set(true);
    assert_eq!(rig.key(egui::Key::Enter, Modifiers::NONE), vec![Event::Open(3)]);
    assert!(!rig.enter_left.get(), "the panel used Enter");
}

#[test]
fn with_search_on_the_rows_are_the_matches_and_the_rows_above_them() {
    let rig = Rig::new();
    rig.search.set(true);
    rig.frame(Vec::new());
    assert!(solidcraft_ui_registry::handle_at("browser:search").is_some());
    rig.state.borrow_mut().set_query("c");
    rig.frame(Vec::new());
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "C"]);
    rig.state.borrow_mut().set_query("");
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "A", "B", "C", "G", "Settings"]);
    // The header folds the card.
    rig.click(rig.at("browser:header"));
    assert!(rig.state.borrow().collapsed());
    assert_eq!(rig.labels(), Vec::<String>::new());
}

#[test]
fn fold_memory_keeps_rows_opened_or_closed_by_hand_whichever_way_they_start() {
    let mut folds = FoldMemory::default();
    assert!(folds.is_open("a", true));
    assert!(!folds.is_open("b", false));
    assert!(folds.set_open("a", true, false));
    assert!(!folds.set_open("a", true, false), "no change");
    assert!(!folds.is_open("a", true));
    assert!(folds.toggle("b", false));
    assert!(folds.is_open("b", false));
    folds.apply(false, ["a", "b"]);
    assert!(!folds.is_open("a", true) && !folds.is_open("b", false));
}

#[test]
fn order_before_moves_the_dragged_entries_before_the_target_or_to_the_end() {
    assert_eq!(order_before(&[1, 2, 3, 4], &[4, 1], Some(&3)), vec![2, 4, 1, 3]);
    assert_eq!(order_before(&[1, 2, 3], &[1], None), vec![2, 3, 1]);
    assert_eq!(order_before(&[1, 2, 3], &[2], Some(&9)), vec![1, 3, 2], "an unknown target is the end");
}

#[test]
fn a_host_renamed_row_asks_the_host_on_a_slow_click_and_on_request() {
    let rig = Rig::new();
    rig.host.borrow_mut().rename = Rename::Host;
    let a = rig.at("row:A");
    rig.click(a);
    assert_eq!(rig.click(a), Vec::new(), "the slow second click is held");
    assert_eq!(rig.wait(0.4), vec![Event::RenameRequested(2)]);
    assert_eq!(rig.state.borrow().renaming(), None, "the host opens its own editor");
    // A rename asked for elsewhere (F2, a menu) goes the row's way.
    rig.state.borrow_mut().request_rename(3);
    assert_eq!(rig.frame(Vec::new()), vec![Event::RenameRequested(3)]);
    rig.host.borrow_mut().rename = Rename::Inline;
    rig.state.borrow_mut().request_rename(3);
    assert_eq!(rig.frame(Vec::new()), Vec::new());
    assert_eq!(rig.state.borrow().renaming(), Some(3), "an inline row opens the kit's editor");
    let out = rig.out(3);
    assert!(out.widget.is_some() && out.label_rect.is_some(), "a host editor has the row's id and name area");
}

#[test]
fn with_events_per_row_each_row_hands_back_its_own_and_the_frame_none() {
    let rig = Rig::new();
    rig.per_row.set(true);
    rig.frame(Vec::new());
    assert_eq!(rig.click(rig.at("row:B")), vec![Event::Select { id: 3, how: How::Only }]);
    let b = rig.out(3);
    assert!(b.clicked && b.hovered);
    assert_eq!(b.events, vec![Event::Select { id: 3, how: How::Only }], "B's response holds B's click");
    assert!(rig.out(2).events.is_empty());
    // While a drag hovers a row that would take it, its response says where it would land.
    let c = rig.at("row:C");
    let g = rig.rect(GROUP).center();
    rig.frame(vec![Input::PointerMoved(c)]);
    rig.press(c, PointerButton::Primary, true, Modifiers::NONE);
    rig.frame(vec![Input::PointerMoved(c + vec2(0.0, 8.0))]);
    assert!(rig.out(4).drag_started);
    rig.frame(vec![Input::PointerMoved(g)]);
    rig.frame(vec![Input::PointerMoved(g)]);
    assert_eq!(rig.out(GROUP).drop_zone, Some(Zone::Into));
    assert_eq!(rig.out(3).drop_zone, None);
    let dropped = rig.press(g, PointerButton::Primary, false, Modifiers::NONE);
    assert!(matches!(dropped.as_slice(), [Event::Move { target: GROUP, zone: Zone::Into, .. }]), "{dropped:?}");
}

#[test]
fn a_drag_carries_its_source_and_the_hosts_set_and_data_and_the_host_rule_decides() {
    let rig = Rig::new();
    rig.host.borrow_mut().hidden_in_drag = Some(99);
    let (a, c) = (rig.at("row:A"), rig.at("row:C"));
    let events = rig.drag(c, a);
    let [Event::Move { ids, target: 2, zone: Zone::Before, source, data: Some(data) }] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!(ids, &vec![4, 99], "the host's set, with an item no row draws");
    assert_eq!(*source, Source { scope: 7, presentation: 0 });
    assert_eq!(data.get::<&str>(), Some(&"C and a closed group's item"));

    // Another presentation of the same document: the host's rule takes it.
    rig.scope_rule.set(true);
    let g = rig.rect(GROUP).center();
    let other = Dragged { source: Source { scope: 7, presentation: 3 }, class: 0, ids: vec![50], data: None };
    egui::DragAndDrop::set_payload(&rig.ctx, other.clone());
    rig.frame(vec![Input::PointerMoved(g)]);
    let events = rig.press(g, PointerButton::Primary, false, Modifiers::NONE);
    assert_eq!(events, vec![Event::Move { ids: vec![50], target: GROUP, zone: Zone::Into, source: other.source, data: None }]);
    // Another document: refused by the same rule.
    egui::DragAndDrop::set_payload(&rig.ctx, Dragged { source: Source { scope: 8, presentation: 0 }, ..other });
    rig.frame(vec![Input::PointerMoved(g)]);
    assert_eq!(rig.press(g, PointerButton::Primary, false, Modifiers::NONE), Vec::new());
}

#[test]
fn without_a_scroll_area_the_rows_take_the_room_they_need() {
    let rig = Rig::new();
    rig.height.set(60.0);
    rig.frame(Vec::new());
    assert!(!rig.labels().contains(&"Settings".to_owned()), "a scroll area clips the rows to its height");
    rig.scroll.set(false);
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "A", "B", "C", "G", "Settings"]);
    assert!(rig.content_height.get() > 60.0);
}

#[test]
fn an_inactive_presentation_draws_and_emits_nothing_and_ends_its_gestures() {
    let rig = Rig::new();
    // An eye drag under way ends when its presentation goes.
    let (a, b) = (rig.at("eye:A"), rig.at("eye:B"));
    rig.frame(vec![Input::PointerMoved(a)]);
    rig.press(a, PointerButton::Primary, true, Modifiers::NONE);
    assert_eq!(rig.frame(vec![Input::PointerMoved(b)]).first(), Some(&Event::EyeGesture(Gesture::Begin)));
    rig.active.set(false);
    assert_eq!(rig.frame(vec![Input::PointerMoved(b)]), vec![Event::EyeGesture(Gesture::End)]);
    assert!(rig.labels().is_empty(), "nothing is drawn");
    assert!(rig.ctx.dragged_id().is_none());
    assert_eq!(rig.press(b, PointerButton::Primary, false, Modifiers::NONE), Vec::new());

    // A row drag it began is cancelled.
    rig.active.set(true);
    rig.frame(Vec::new());
    let c = rig.at("row:C");
    rig.frame(vec![Input::PointerMoved(c)]);
    rig.press(c, PointerButton::Primary, true, Modifiers::NONE);
    rig.frame(vec![Input::PointerMoved(c + vec2(0.0, 8.0))]);
    assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&rig.ctx));
    rig.active.set(false);
    assert_eq!(rig.frame(vec![Input::PointerMoved(c + vec2(0.0, 12.0))]), Vec::new());
    assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&rig.ctx));
    assert!(rig.ctx.dragged_id().is_none());
}

#[test]
fn a_rows_own_drop_rule_decides_and_its_top_part_falls_back_to_inside() {
    let rig = Rig::new();
    let (c, g) = (rig.at("row:C"), rig.rect(GROUP));
    // G takes drops only before it: over its middle a drop never lands before it.
    rig.host.borrow_mut().g_takes = Some(Zone::Before);
    assert_eq!(rig.drag(c, g.center()), Vec::new());
    let events = rig.drag(c, pos2(g.center().x, g.top() + 3.0));
    assert!(matches!(events.as_slice(), [Event::Move { target: GROUP, zone: Zone::Before, .. }]), "{events:?}");
    // Its own rule overrides the panel's: inside only, even in its top part.
    rig.host.borrow_mut().g_takes = Some(Zone::Into);
    rig.into_g.set(false);
    let events = rig.drag(c, pos2(g.center().x, g.top() + 3.0));
    assert!(matches!(events.as_slice(), [Event::Move { target: GROUP, zone: Zone::Into, .. }]), "{events:?}");
}

#[test]
fn a_rows_response_has_its_widget_response_and_whether_a_press_was_on_a_control() {
    let rig = Rig::new();
    rig.click(rig.at("row:B"));
    let b = rig.out(3);
    assert!(b.response.as_ref().is_some_and(|r| b.rect == Some(r.rect)));
    assert!(b.eye_rect.is_some_and(|eye| eye.contains(rig.at("eye:B"))), "the eye's area holds the eye");
    assert!(!b.on_control);
    let eye = rig.at("eye:B");
    rig.frame(vec![Input::PointerMoved(eye)]);
    rig.press(eye, PointerButton::Primary, true, Modifiers::NONE);
    assert!(rig.out(3).on_control, "the press is on the eye");
    rig.press(eye, PointerButton::Primary, false, Modifiers::NONE);
}

#[test]
fn a_row_the_host_passes_over_keeps_its_place_in_a_range() {
    let rig = Rig::new();
    rig.host.borrow_mut().pass_b = true;
    rig.frame(Vec::new());
    assert_eq!(rig.labels(), ["Bodies", "A", "C", "G", "Settings"], "B is not drawn");
    rig.click(rig.at("row:A"));
    assert_eq!(rig.click_mods(rig.at("row:C"), Modifiers::SHIFT), vec![Event::Select { id: 4, how: How::Range(vec![2, 3, 4]) }]);
}

#[test]
fn the_gestures_of_a_presentation_not_drawn_end_from_the_context() {
    let rig = Rig::new();
    let (a, b) = (rig.at("eye:A"), rig.at("eye:B"));
    rig.frame(vec![Input::PointerMoved(a)]);
    rig.press(a, PointerButton::Primary, true, Modifiers::NONE);
    assert_eq!(rig.frame(vec![Input::PointerMoved(b)]).first(), Some(&Event::EyeGesture(Gesture::Begin)));
    let ended = end_gestures(&rig.ctx, &mut rig.state.borrow_mut(), Source { scope: 7, presentation: 0 });
    assert_eq!(ended, vec![Event::EyeGesture(Gesture::End)]);
    assert!(rig.ctx.dragged_id().is_none());
    assert!(end_gestures(&rig.ctx, &mut rig.state.borrow_mut(), Source { scope: 7, presentation: 0 }).is_empty(), "once");
}

/// A key counts with the modifiers it was pressed with, though they are let go of (or taken up)
/// before the frame ends: a quick Shift+Down extends the selection and a quick Ctrl+Enter opens the
/// row, once.
#[test]
fn a_key_keeps_the_modifiers_it_was_pressed_with() {
    let press = |key, modifiers| Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.click(rig.at("row:A"));
    let quick = rig.frame_with(vec![press(egui::Key::ArrowDown, Modifiers::SHIFT)], Modifiers::NONE);
    assert_eq!(quick, vec![Event::Select { id: 3, how: How::Range(vec![2, 3]) }], "Shift was held for the key");
    let late = rig.frame_with(vec![press(egui::Key::ArrowDown, Modifiers::NONE)], Modifiers::SHIFT);
    assert_eq!(late, vec![Event::Select { id: 4, how: How::Only }], "Shift came after the key");
    let late = rig.frame_with(vec![press(egui::Key::ArrowUp, Modifiers::NONE)], Modifiers::COMMAND);
    assert_eq!(late, vec![Event::Select { id: 3, how: How::Only }], "Ctrl came after the key");
    let quick = rig.frame_with(vec![press(egui::Key::Enter, Modifiers::COMMAND)], Modifiers::NONE);
    assert_eq!(quick, vec![Event::Open(3)], "Ctrl+Enter opens the row");
    assert!(!rig.enter_left.get(), "and nothing after the panel sees that Enter");
}

/// Enter is the panel's only on an item while it has the keyboard, and a press while the panel is
/// hidden takes the keyboard away; a hidden frame without one leaves it.
#[test]
fn enter_is_the_panels_on_an_item_and_a_press_while_hidden_takes_the_keyboard() {
    let rig = Rig::new();
    rig.keyboard.set(true);
    rig.frame(Vec::new());
    let source = Source { scope: 7, presentation: 0 };
    assert!(!rig.state.borrow().enter_opens_row(&rig.ctx), "no row was clicked yet");
    rig.click(rig.at("row:A"));
    assert!(rig.state.borrow().focused() && rig.state.borrow().enter_opens_row(&rig.ctx), "on an item");
    rig.click(rig.at("row:Bodies"));
    assert!(rig.state.borrow().focused() && !rig.state.borrow().enter_opens_row(&rig.ctx), "a folder is not opened by Enter");
    rig.frame(Vec::new());
    end_gestures(&rig.ctx, &mut rig.state.borrow_mut(), source);
    assert!(rig.state.borrow().focused(), "hidden for a frame, with nothing pressed");
    let _ = rig.ctx.run_ui(
        egui::RawInput {
            events: vec![Input::PointerButton { pos: pos2(900.0, 900.0), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }],
            ..Default::default()
        },
        |ui| {
            end_gestures(ui.ctx(), &mut rig.state.borrow_mut(), source);
        },
    );
    assert!(!rig.state.borrow().focused(), "the press was somewhere else");
}

/// A trailing badge follows its row's name and stays clear of the count, also when the name is
/// cut off to fit (#22361): the badge used to land on the count.
#[test]
fn a_badge_after_a_cut_off_name_stays_clear_of_the_count() {
    let ctx = egui::Context::default();
    for (label, cut) in [("Power", false), ("Basic components and connectors", true)] {
        solidcraft_ui_registry::clear_handles();
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() };
        let out = crate::test_support::raw_frame(&ctx, input, |ui| {
            ui.set_width(170.0);
            tree_row(ui, ui.scope_id().with(label), &Row { label, name: true, compact: true, count: "48", badges: &["lock"], ..Default::default() });
        });
        let count = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "48" => Some(clipped.shape.visual_bounding_rect()),
                _ => None,
            })
            .expect("the count is drawn");
        let name = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() != "48" => Some((text.galley.elided, clipped.shape.visual_bounding_rect())),
                _ => None,
            })
            .expect("the name is drawn");
        let badge = solidcraft_ui_registry::rect_of(&format!("row_badge:lock:{label}")).expect("the badge is drawn");
        assert_eq!(name.0, cut, "{label}: the name is cut off only when it does not fit");
        assert!(badge.left() >= name.1.right(), "{label}: badge {badge:?} overlaps the name {:?}", name.1);
        assert!(badge.right() <= count.left(), "{label}: badge {badge:?} overlaps the count {count:?}");
    }
}

/// A short name beside a longer secondary text ("Mount   Bracket left:1 – Bracket right:1") shows it
/// whole when the row has room for both; a long name still keeps most of the row, and the
/// secondary text is then cut to its share.
#[test]
fn a_short_name_leaves_its_room_to_the_secondary_text() {
    let ctx = egui::Context::default();
    let secondary = "Bracket left:1 – Bracket right:1";
    for (label, whole) in [("Mount", true), ("A very long joint name that needs the row", false)] {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0))), ..Default::default() };
        let out = crate::test_support::raw_frame(&ctx, input, |ui| {
            ui.set_width(300.0);
            tree_row(ui, ui.scope_id().with(label), &Row { label, name: true, secondary, eye: Some(true), ..Default::default() });
        });
        let elided = out
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("Bracket") => Some(text.galley.elided),
                _ => None,
            })
            .expect("the secondary text is drawn");
        assert_eq!(!elided, whole, "{label}: the secondary text is whole only when the name leaves room for it");
    }
}

/// #31170: a row with both a warning and a hidden folder says both in its tooltip.
#[test]
fn a_rows_status_tooltip_keeps_the_note_about_its_hidden_folder() {
    let hovered = |tail: &str, eye_note: Option<&str>| {
        let ctx = context();
        ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        let status = StatusTip { head: "Base".into(), warning: Some("A face was refused".into()), tail: tail.into(), ..Default::default() };
        let mut at = egui::Pos2::ZERO;
        let mut texts = Vec::new();
        for frame in 0..8 {
            let events = if frame == 0 { vec![] } else { vec![egui::Event::PointerMoved(at)] };
            let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                let row =
                    Row { label: "Base", eye: Some(true), eye_note, status: Some(Status::Warning), status_tip: Some(&status), ..Default::default() };
                at = tree_row(ui, ui.scope_id().with("row"), &row).rect.unwrap().center();
            });
            texts.clear();
            for clipped in &output.shapes {
                each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape {
                        texts.push(text.galley.text().to_string());
                    }
                });
            }
        }
        texts.join("\n")
    };
    for tail in ["", "Open the report"] {
        let plain = hovered(tail, None);
        assert!(plain.contains("A face was refused") && plain.contains(tail) && !plain.contains("Hidden by"), "{plain}");
        let noted = hovered(tail, Some("Hidden by the folder Bodies."));
        for part in ["A face was refused", tail, "Hidden by the folder Bodies."] {
            assert!(noted.contains(part), "{part}: {noted}");
        }
    }
}

/// Nested tree rows paint optional faint vertical indentation guides and optional colour-coded
/// vertical tabs independently via explicit `Row` / `browser::Style` options (`Preferences › Layout`,
/// #27671), leaving other `tree_row` callers unchanged.
#[test]
fn nested_rows_paint_indent_guides_under_ancestor_chevrons() {
    let vlines_in = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(f32, f32, f32)> {
        let mut out = Vec::new();
        for clipped in shapes {
            if let egui::Shape::LineSegment { points: [a, b], .. } = &clipped.shape
                && (a.x - b.x).abs() < 0.01
                && (b.y - a.y).abs() > 1.0
            {
                out.push((a.x, a.y.min(b.y), a.y.max(b.y)));
            }
        }
        out
    };
    let tabs_in = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(Rect, egui::Color32)> {
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(r)
                    if r.stroke.width == 0.0
                        && r.rect.width() >= 1.5
                        && r.rect.width() <= 3.0
                        && r.rect.height() >= 12.0
                        && r.rect.height() <= 17.0 =>
                {
                    Some((r.rect, r.fill))
                }
                _ => None,
            })
            .collect()
    };

    let ctx = egui::Context::default();

    // Off by default: neither indentation guides nor colour tabs are drawn.
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() };
    let out = crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(220.0);
        for (depth, label) in [(0, "Root"), (1, "Sub"), (2, "Leaf")] {
            tree_row(ui, ui.scope_id().with(("default", label)), &Row { depth, label, fold: Some(true), ..Default::default() });
        }
    });
    assert!(vlines_in(&out.shapes).is_empty(), "guides are off by default");
    assert!(tabs_in(&out.shapes).is_empty(), "colour tabs are off by default");

    // Guides enabled only: one vertical guide per ancestor aligned with each ancestor chevron.
    for compact in [false, true] {
        solidcraft_ui_registry::clear_handles();
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() };
        let mut rects = Vec::new();
        let mut folds = Vec::new();
        let out = crate::test_support::raw_frame(&ctx, input, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_width(220.0);
            for (depth, label) in [(0, "Root"), (1, "Sub"), (2, "Leaf"), (3, "Deep")] {
                let resp = tree_row(
                    ui,
                    ui.scope_id().with((compact, label)),
                    &Row { depth, compact, label, fold: Some(true), indent_guides: true, ..Default::default() },
                );
                rects.push(resp.rect.unwrap());
                folds.push(resp.fold_at.unwrap().x);
            }
        });
        let lines = vlines_in(&out.shapes);
        assert!(tabs_in(&out.shapes).is_empty(), "compact={compact}: guides-only draws no colour tabs");
        for (depth, rect) in rects.iter().enumerate() {
            let row_lines: Vec<f32> = lines
                .iter()
                .filter(|&&(_, top, bottom)| (top - rect.top()).abs() < 1.0 && (bottom - rect.bottom()).abs() < 1.0)
                .map(|&(x, _, _)| x)
                .collect();
            assert_eq!(row_lines.len(), depth, "compact={compact} depth={depth}: expected {depth} guides, got {row_lines:?}");
            for (level, &gx) in row_lines.iter().enumerate() {
                assert!(
                    (gx - folds[level]).abs() <= 1.0,
                    "compact={compact} depth={depth} level={level}: guide x={gx} should align with ancestor chevron x={}",
                    folds[level]
                );
            }
        }
    }

    // Deeply nested rows in a narrow container never paint guides past the row's right edge.
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() };
    let mut narrow_rect = Rect::NOTHING;
    let out = crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.set_width(50.0);
        narrow_rect = tree_row(ui, ui.scope_id().with("deep_narrow"), &Row { depth: 12, label: "Deep", indent_guides: true, ..Default::default() })
            .rect
            .unwrap();
    });
    let lines = vlines_in(&out.shapes);
    assert!(!lines.is_empty(), "narrow nested row still draws the guides that fit");
    assert!(lines.len() < 12, "guides beyond the narrow row's right edge are skipped");
    assert!(lines.iter().all(|&(x, _, _)| x < narrow_rect.right()), "every guide stays inside the row: {lines:?} vs {narrow_rect:?}");

    // Colour tabs only (no guidelines): draws a vertical colour tab beside each item and zero
    // vertical guide lines.
    let accent = egui::Color32::from_rgb(214, 122, 42);
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() };
    let out = crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(220.0);
        for (depth, label) in [(0, "Root"), (1, "Sub"), (2, "Leaf")] {
            tree_row(
                ui,
                ui.scope_id().with(("tabs_only", label)),
                &Row { depth, label, fold: Some(true), color_tabs: true, tab_color: Some(accent), ..Default::default() },
            );
        }
    });
    assert!(vlines_in(&out.shapes).is_empty(), "tabs-only mode draws no vertical guide lines");
    let tabs = tabs_in(&out.shapes);
    assert_eq!(tabs.len(), 3, "tabs-only mode draws one colour tab per row: {tabs:?}");
    assert!(tabs.iter().all(|&(_, fill)| fill == accent), "colour tabs use the provided tab colour");
    assert!(tabs[1].0.left() > tabs[0].0.left() && tabs[2].0.left() > tabs[1].0.left());

    // Both enabled via `browser::Style` in the Browser panel: draws vertical guide lines left of
    // each colour tab, while an unrelated `tree_row` outside the Browser stays plain.
    let mut state = BrowserState::default();
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 240.0))), ..Default::default() };
    let mut rects = Vec::new();
    let mut folds = Vec::new();
    let mut external_rect = Rect::NOTHING;
    let out = crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.set_width(220.0);
        let style = Style { indent_guides: true, color_tabs: true, ..Default::default() };
        Browser::new(&mut state, style, 1).scroll(false).show(ui, |rows| {
            for (id, depth, label) in [(1, 0, "Root"), (2, 1, "Sub"), (3, 2, "Leaf")] {
                let r = rows.row(Node {
                    id,
                    key: label,
                    row: Row { depth, label, fold: Some(true), tab_color: Some(accent), ..Default::default() },
                    ..Default::default()
                });
                rects.push(r.rect.unwrap());
                folds.push(r.fold_at.unwrap().x);
            }
        });
        external_rect = tree_row(ui, ui.scope_id().with("wear_row"), &Row { depth: 1, label: "Wear", ..Default::default() }).rect.unwrap();
    });
    let lines = vlines_in(&out.shapes);
    let tabs = tabs_in(&out.shapes);
    assert_eq!(tabs.len(), 3, "only the 3 Browser rows paint colour tabs, not external tree_row: {tabs:?}");
    assert!(tabs[1].0.left() > tabs[0].0.left(), "depth 1 tab is indented past depth 0");
    assert!(tabs[2].0.left() > tabs[1].0.left(), "depth 2 tab is indented past depth 1");
    assert!(
        tabs.iter().all(|(t, _)| !t.intersects(external_rect)),
        "external non-Browser tree_row receives no colour tab: {tabs:?} vs {external_rect:?}"
    );
    assert!(
        lines.iter().all(|&(_, top, bottom)| bottom <= external_rect.top() + 0.5 || top >= external_rect.bottom() - 0.5),
        "external non-Browser tree_row receives no indent guides"
    );
    for (depth, ((row_rect, fold_x), (tab_rect, _))) in rects.iter().zip(folds.iter()).zip(tabs.iter()).enumerate() {
        let row_lines: Vec<f32> = lines
            .iter()
            .filter(|&&(_, top, bottom)| (top - row_rect.top()).abs() < 1.0 && (bottom - row_rect.bottom()).abs() < 1.0)
            .map(|&(x, _, _)| x)
            .collect();
        assert_eq!(row_lines.len(), depth);
        assert!(tab_rect.left() > *fold_x, "depth={depth}: colour tab {tab_rect:?} sits right of fold chevron x={fold_x}");
        assert!(row_lines.iter().all(|&gx| gx < tab_rect.left()), "depth={depth}: guides {row_lines:?} stay left of tab {tab_rect:?}");
    }

    // When a narrow container cannot fit a deeply nested row's colour tab, the row preserves the
    // standard component colour bar instead of dropping it.
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() };
    let bar_color = egui::Color32::from_rgb(12, 134, 210);
    let out = crate::test_support::raw_frame(&ctx, input, |ui| {
        ui.set_width(50.0);
        tree_row(
            ui,
            ui.scope_id().with("narrow_selected_tab"),
            &Row {
                depth: 12,
                label: "Deep",
                selected: true,
                colour_bar: Some(bar_color),
                indent_guides: true,
                color_tabs: true,
                ..Default::default()
            },
        );
    });
    assert!(tabs_in(&out.shapes).is_empty(), "colour tab skipped when narrow row cannot fit it");
    assert!(
        out.shapes.iter().any(|clipped| matches!(&clipped.shape, egui::Shape::Rect(r) if r.fill == bar_color)),
        "component colour bar is preserved when the colour tab does not fit"
    );
}

/// #38925: the row, the eye and the area that takes its click grow with the icons, and the whole
/// area shows while the pointer is over it.
#[test]
fn the_eye_grows_with_the_icons_and_shows_its_area() {
    for (scale, eye_left) in [1.0, 1.5, 2.0].into_iter().flat_map(|s| [(s, false), (s, true)]) {
        let ctx = context();
        let icon_scale = crate::IconScale::new(scale);
        let at = format!("scale {scale}, eye left {eye_left}");
        let frame = |time: f64, events: Vec<Input>| {
            solidcraft_ui_registry::clear_handles();
            let mut out = crate::RowResp::default();
            let input =
                RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 100.0))), time: Some(time), events, ..Default::default() };
            raw_frame(&ctx, input, |ui| {
                let row = Row {
                    label: "Body",
                    icon: "body",
                    fold: Some(true),
                    eye: Some(true),
                    radio: Some(false),
                    status: Some(Status::Warning),
                    badges: &["lock"],
                    eye_left,
                    icon_scale,
                    ..Default::default()
                };
                assert_eq!(tree_row_rect(ui, &row).height(), crate::TREE_ROW_HEIGHT + 16.0 * (scale - 1.0), "{at}: the row holds its icon");
                out = tree_row(ui, ui.scope_id().with("row"), &row);
            });
            out
        };
        let eye = frame(0.0, Vec::new()).eye_rect.unwrap();
        let area = || solidcraft_ui_registry::rect_of("eye_area:Body");
        assert_eq!(eye.width(), 19.0 * scale, "{at}");
        assert!(area().is_none(), "{at}: shown only under the pointer");
        for (n, spot) in [eye.right_top() + vec2(-1.0, 2.0), eye.right_bottom() - vec2(1.0, 2.0)].into_iter().enumerate() {
            let time = 1.0 + n as f64;
            let press = |pressed| Input::PointerButton { pos: spot, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(time, vec![Input::PointerMoved(spot)]);
            frame(time + 0.02, Vec::new());
            assert_eq!(area().unwrap().width(), eye.width(), "{at}: what shows is what takes the click");
            frame(time + 0.04, vec![press(true)]);
            let out = frame(time + 0.06, vec![press(false)]);
            assert!(out.eye && !out.clicked && !out.radio, "{at}: a click at {spot:?} in {eye:?} is the eye's");
        }
    }
}

/// #38925: the buttons at a row's right end (Select and Update of a named selection) grow with the
/// icons and stay inside the row. A compact row keeps its size.
#[test]
fn a_rows_buttons_grow_with_the_icons() {
    for (scale, compact) in [(1.0, false), (1.5, false), (2.0, false), (2.0, true)] {
        let ctx = context();
        let at = format!("scale {scale}, compact {compact}");
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 100.0))), ..Default::default() };
        let mut whole = Rect::NOTHING;
        raw_frame(&ctx, input, |ui| {
            let actions = [crate::TreeAction { icon: "select", hover_only: false, label: "Select", reason: None, target: "test:select" }];
            let row = Row { label: "Set", actions: &actions, compact, icon_scale: crate::IconScale::new(scale), ..Default::default() };
            whole = tree_row(ui, ui.scope_id().with("row"), &row).rect.unwrap();
        });
        let button = solidcraft_ui_registry::rect_of("test:select").unwrap();
        let scale = if compact { 1.0 } else { scale };
        assert_eq!(button.height(), 24.0 + 16.0 * (scale - 1.0), "{at}");
        assert!(whole.expand(0.01).contains_rect(button), "{at}: {button:?} in {whole:?}");
    }
}
