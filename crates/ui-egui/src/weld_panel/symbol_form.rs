//! The weld symbol's editor (its own window, [`symbol_window`]): the symbol is the form. The marks
//! at the arrow's corner on the left, the two sides of the reference line in the middle with the
//! line drawn between them, the tail on the right, the symbol and the weld's section drawn large
//! below. Every row reads and writes the same record as the bead; the text is English for now
//! (it moves to the message catalogs before the weld tool ships).
use super::*;
use solidcraft_feature_weld::symbol_drawing as weld;

/// Keeps a typed text one plain line within the bytes the document takes for it.
pub(super) fn one_line(text: &mut String, bytes: usize) {
    let stray = |c: char| c.is_control() || (c.is_whitespace() && c != ' ');
    if text.chars().any(stray) {
        *text = text.chars().map(|c| if stray(c) { ' ' } else { c }).collect();
    }
    if text.len() > bytes {
        let mut end = bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// The convention the symbol is drawn in: the ones the document knows.
fn standard(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld::SYMBOL_STANDARDS;
    // (one that is not in the list lights none of it)
    let current = SYMBOL_STANDARDS.iter().position(|name| *name == state.symbol_standard).unwrap_or(SYMBOL_STANDARDS.len());
    let mut selected = current;
    let (names, targets) = symbol::standards();
    render(sink, [Field::segments("symbol_standard", "Standard", &mut selected, &names, &targets)]);
    if selected != current
        && let Some(name) = SYMBOL_STANDARDS.get(selected)
    {
        state.symbol_standard = (*name).into();
    }
}

/// The joint standard's number and the weld's code, where the standard chosen writes them on the symbol; no other
/// asks for them.
fn joint_texts(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld::MAX_JOINT_TEXT_BYTES;
    if !symbol::layout(state).writes_text() {
        return;
    }
    render(
        sink,
        [
            Field::text("symbol_joint_standard", tr!("ui.weld.joint_standard"), &mut state.joint_standard, ""),
            Field::text("symbol_weld_code", tr!("ui.weld.weld_code"), &mut state.weld_code, ""),
            Field::hint("symbol_joint_texts", tr!("ui.weld.joint_texts.hint")),
        ],
    );
    one_line(&mut state.joint_standard, MAX_JOINT_TEXT_BYTES);
    one_line(&mut state.weld_code, MAX_JOINT_TEXT_BYTES);
}

/// The weld is on the arrow side, and on the other side, as the record keeps them: one side, or
/// the arrow side with `both_sides`.
fn sides_on(state: &WeldPanelState) -> (bool, bool) {
    if state.both_sides { (true, true) } else { (state.side != 1, state.side == 1) }
}

fn set_sides(state: &mut WeldPanelState, arrow: bool, other: bool) {
    state.both_sides = arrow && other;
    state.side = usize::from(other && !arrow);
}

/// What sits on the reference line on a side: the contour over the weld's sign and its size. The
/// other side's own weld (`other`) has rows of its own.
fn on_the_line(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, other: bool) {
    let reveal = false;
    let (contour, partial, sizes) = if other {
        ("symbol_other_contour", "symbol_other_partial", "symbol_other_size")
    } else {
        ("symbol_contour", "symbol_partial", "symbol_size")
    };
    // every type's contour is offered: one the type takes none of is said in the corner
    finish_choice(sink, state, contour, "Contour");
    if !other {
        finishing_choice(sink, state);
    }
    // a groove weld that does not go through is sized by its depth s on its own side (ISO
    // 2553:2019 5.4.1, 5.4.2)
    if state.weld_type == WeldType::Butt {
        render(sink, [Field::toggle(partial, "Partial penetration (s)", &mut state.partial_penetration)]);
    }
    // the size the symbol carries: a fillet's throat or leg (or its two legs), a groove weld's
    // depth when it does not go through
    let letters: Vec<&'static str> = match state.weld_type {
        WeldType::Fillet if state.legs_unequal() => vec!["z1", "z2"],
        WeldType::Fillet => vec![if state.size_by_leg { "z" } else { "a" }],
        WeldType::Butt if state.partial_penetration => vec!["s"],
        _ => Vec::new(),
    };
    if !letters.is_empty() || reveal {
        let empty = size::stand_ins(state, &letters, &size::kept_leg_text(state));
        let before = (state.weld_type == WeldType::Fillet).then(|| size::equal_size(state).to_owned());
        {
            let (rows, focus) = size::size_rows(state, &letters, &empty);
            render(sink, [Field::accessory(sizes, crate::tool_form::Accessory::WeldSize(SizeSection { sketch: None, rows, focus, reveal }))]);
        }
        if let Some(before) = before {
            size::follow_leg(state, &before);
        }
    }
}

/// How the face is finished after welding, by the letters the standard has for it: offered with a contour,
/// whose sign the letter stands by (JIS Z 3021:2016 4.5.1.A, Table 3 No. 14 to 17).
fn finishing_choice(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let methods = symbol::finishings(state);
    if methods.is_empty() {
        return;
    }
    let name = |method: &str| match method {
        "chipping" => tr!("ui.weld.finishing.chipping"),
        "grinding" => tr!("ui.weld.finishing.grinding"),
        "machining" => tr!("ui.weld.finishing.machining"),
        "polishing" => tr!("ui.weld.finishing.polishing"),
        _ => "",
    };
    let named = |(method, letter): &(&str, &str)| if letter.is_empty() { name(method).to_owned() } else { format!("{} ({letter})", name(method)) };
    let named: Vec<String> = methods.iter().map(named).collect();
    let mut names = vec![tr!("ui.weld.finishing.none")];
    names.extend(named.iter().map(String::as_str));
    let before = methods.iter().position(|(method, _)| *method == state.finishing).map_or(0, |n| n + 1);
    let mut chosen = before;
    render(sink, [Field::choice("symbol_finishing", tr!("ui.weld.finishing"), &mut chosen, &names)]);
    if chosen != before {
        state.finishing = chosen.checked_sub(1).and_then(|n| methods.get(n)).map(|(method, _)| (*method).to_owned()).unwrap_or_default();
    }
}

/// The arrow side of the reference line: whether the weld is there, and what it carries.
pub(super) fn arrow_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_arrow", "Arrow side", |sink| {
        // offered whatever the parts are: what they cannot build is said in the corner
        let (arrow, other) = sides_on(state);
        let mut on = arrow;
        render(sink, [Field::toggle("symbol_on_arrow", "Weld on the arrow side", &mut on)]);
        if on != arrow {
            // a weld is on one side at least: taken off here it goes to the other side
            set_sides(state, on, other || !on);
        }
        if sides_on(state).0 {
            on_the_line(sink, state, false);
        }
    });
}

/// The other side of the reference line. A weld on both sides is the same weld on each, or one
/// of its own on this side (its type, groove, contour and size: ISO 2553:2019 4.4.3, 5.4.2).
pub(super) fn other_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_other", "Other side", |sink| {
        let (arrow, other) = sides_on(state);
        let mut on = other;
        render(sink, [Field::toggle("symbol_on_other", "Weld on the other side", &mut on)]);
        if on != other {
            set_sides(state, arrow || !on, on);
        }
        let (arrow, other) = sides_on(state);
        if !other {
            return;
        }
        if !arrow {
            on_the_line(sink, state, false);
            return;
        }
        let mut own = state.other.is_some();
        render(sink, [Field::toggle("symbol_other_own", "A weld of its own on this side", &mut own)]);
        if own != state.other.is_some() {
            // it starts as the arrow side's weld
            state.other = own.then(|| Box::new(WeldPanelState { other: None, ..state.clone() }));
        }
        match state.other.as_deref_mut() {
            Some(other) => {
                side_shape(sink, other);
                on_the_line(sink, other, true);
            }
            None => {
                render(sink, [Field::hint("symbol_same", "The same weld, size and contour as the arrow side.")]);
            }
        }
    });
}

/// The groove shapes by name, as [`solidcraft_engine::doc::weld::ALL_GROOVES`] lists them.
pub(in crate::weld_panel) const GROOVE_NAMES: &[&str] = &[
    "Square",
    "V",
    "Bevel",
    "U",
    "J",
    "V, broad root face (Y)",
    "Bevel, broad root face (HY)",
    "Double V (X)",
    "Double bevel (K)",
    "Double U",
    "Double J",
    "Flare-bevel (round beside a flat)",
    "Flare-V (two rounds)",
];

/// The order the lists show [`GROOVE_NAMES`] in: by name.
pub(in crate::weld_panel) const GROOVE_ORDER: [usize; 13] = [2, 6, 8, 10, 9, 7, 11, 12, 4, 0, 3, 1, 5];

/// The list of the groove shapes, in [`GROOVE_ORDER`].
pub(in crate::weld_panel) fn groove_choice(sink: &mut FieldsSink<'_>, id: &'static str, label: &'static str, groove: &mut usize) {
    let names = GROOVE_ORDER.map(|g| GROOVE_NAMES[g]);
    let mut at = GROOVE_ORDER.iter().position(|g| g == groove).unwrap_or(0);
    render(sink, [Field::choice(id, label, &mut at, &names)]);
    if let Some(&chosen) = GROOVE_ORDER.get(at) {
        *groove = chosen;
    }
}

/// The other side's own weld type, and a groove weld's groove shape (the arrow side's is read from
/// the plates; this one is the symbol's).
fn side_shape(sink: &mut FieldsSink<'_>, other: &mut WeldPanelState) {
    let names: Vec<&str> = TYPES.iter().map(|info| tr(info.label)).collect();
    let current = TYPES.iter().position(|info| info.weld_type == other.weld_type).unwrap_or(0);
    let mut selected = current;
    render(sink, [Field::choice("symbol_other_type", "Type", &mut selected, &names)]);
    if selected != current
        && let Some(info) = TYPES.get(selected)
    {
        other.pick_type(info.weld_type);
    }
    if other.weld_type == WeldType::Butt {
        groove_choice(sink, "symbol_other_groove", "Groove", &mut other.groove);
    }
}

/// What the symbol asks for that the weld type or the parts as read cannot build, in words. Each
/// option stays offered; these are said in the editor's corner ([`notice`]).
pub(in crate::weld_panel) fn not_built(state: &WeldPanelState) -> Vec<String> {
    let mut said = Vec::new();
    let name = |state: &WeldPanelState| tr(state.weld_type.info().label).to_owned();
    let other = sides_on(state).1;
    // (a fillet all around or closed round its joint keeps its side: the other side is the inside
    // of a tube or a box section)
    if other && !matches!(state.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge) {
        said.push(format!("{} welds are built where they are picked, on no side: the other side is on the symbol only.", name(state)));
    }
    if state.fills_relief() {
        let none = if state.weld_type == WeldType::Butt { "ends" } else { "legs, width, depth, ends" };
        said.push(format!("This weld fills a corner's relief: it has no {none} or all around, so those go back to none."));
    }
    // (where it does not close on the parts picked, the builder says so)
    let goes_round = match state.weld_type {
        WeldType::Fillet | WeldType::Tack => true,
        WeldType::Edge => !state.floating,
        WeldType::Butt => state.hollow_joint,
        _ => false,
    };
    if state.all_around && !goes_round {
        said.push("All around is built on fillets, tacks, edge welds on parts and a box section's end: here it is a mark on the symbol.".to_owned());
    }
    for side in std::iter::once(state).chain(state.other.as_deref().filter(|_| state.both_sides)) {
        if !finished(side.weld_type) && side.face != Face::Standard {
            said.push(format!("{} welds take no contour: the one chosen is neither built nor drawn.", name(side)));
        }
    }
    said
}

/// `said` in a small yellow box in the window's top right corner, `width` wide; nothing when empty.
pub(super) fn notice(ui: &mut Ui, said: &[String], width: f32, t: &Tokens) {
    if said.is_empty() {
        return;
    }
    let pad = t.space_4;
    let galleys: Vec<_> = said
        .iter()
        .map(|line| ui.painter().layout(line.clone(), egui::FontId::proportional(t.font_small), t.form_ink, (width - 2.0 * pad).max(0.0)))
        .collect();
    let height = galleys.iter().map(|g| g.size().y + pad).sum::<f32>() + pad;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let rect = egui::Rect::from_min_max(egui::pos2((row.right() - width).max(row.left()), row.top()), row.right_bottom());
    let painter = ui.painter();
    painter.rect_filled(rect, t.radius_sm, t.warning.gamma_multiply(0.18));
    painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.warning), egui::StrokeKind::Inside);
    let mut y = rect.top() + pad;
    for galley in galleys {
        let h = galley.size().y;
        painter.galley(egui::pos2(rect.left() + pad, y), galley, t.form_ink);
        y += h + pad;
    }
}

/// The reference line, drawn between the two sides: the arrow at its left end, the tail's fork at
/// its right, and the dashed line of a standard that has one (ISO 2553 system A) on its side.
pub(super) fn reference_line(ui: &mut Ui, state: &WeldPanelState, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height * 2.0), Sense::hover());
    if rect.width() <= t.space_24 * 4.0 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let stroke = egui::Stroke::new(t.space_2 * 0.75, t.form_ink);
    let y = rect.center().y;
    let (left, right) = (rect.left() + t.space_24 * 1.5, rect.right() - t.space_24);
    painter.line_segment([egui::pos2(left, y), egui::pos2(right, y)], stroke);
    // the arrow, down to the joint
    let tip = egui::pos2(rect.left() + t.space_4, rect.bottom() - t.space_2);
    painter.line_segment([egui::pos2(left, y), tip], stroke);
    let back = egui::vec2(left - tip.x, y - tip.y).normalized() * t.space_8;
    let across = egui::vec2(-back.y, back.x) * 0.4;
    let layout = symbol::layout(state);
    let behind = if layout.half_arrow() { egui::Vec2::ZERO } else { across };
    painter.add(egui::Shape::convex_polygon(vec![tip, tip + back + across, tip + back - behind], t.form_ink, egui::Stroke::NONE));
    // the tail, where the standard has one
    for up in [-1.0, 1.0].into_iter().filter(|_| !layout.writes_text()) {
        painter.line_segment([egui::pos2(right, y), egui::pos2(right + t.space_12, y + up * t.space_8)], stroke);
    }
    if let Some(identification) = symbol::convention(state).ok().and_then(weld::Convention::identification) {
        let off = if matches!(identification, weld::IdentificationLine::Below) { t.space_6 } else { -t.space_6 };
        painter.extend(egui::Shape::dashed_line(&[egui::pos2(left, y + off), egui::pos2(right, y + off)], stroke, t.space_8, t.space_4));
    }
}

/// The marks at the arrow's corner (field weld, all around), and what the weld is.
pub(super) fn marks(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    group_titled(host, "symbol_marks", "Marks", |sink| {
        render(sink, [Field::toggle("symbol_field_weld", tr!("ui.weld.field"), &mut state.field_weld)]);
        // all around, offered on every weld: a fillet's bead is built round the whole joint, on
        // the others it is a mark (said in the corner)
        render(sink, [Field::toggle("symbol_all_around", tr!("ui.weld.all_around"), &mut state.all_around)]);
        if symbol::three_sides_offered(state) {
            render(sink, [Field::toggle("symbol_three_sides", tr!("ui.weld.three_sides"), &mut state.three_sides)]);
        }
        let hint = "Field weld is a mark on the symbol only. All around also builds a fillet's bead round the standing part and an edge weld's round the plates.";
        render(sink, [Field::hint("symbol_marks_hint", hint)]);
    });
    group_titled(host, "symbol_weld", "Weld", |sink| weld_type(sink, state, event));
}

/// The weld's type.
fn weld_type(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    let names: Vec<&str> = TYPES.iter().map(|info| tr(info.label)).collect();
    let current = TYPES.iter().position(|info| info.weld_type == state.weld_type).unwrap_or(0);
    let mut selected = current;
    render(sink, [Field::choice("symbol_type", "Type", &mut selected, &names)]);
    if selected != current
        && let Some(info) = TYPES.get(selected)
    {
        state.pick_type(info.weld_type);
        *event = WeldPanelEvent::TypePicked(info.weld_type);
    }
}

/// The tail: how the weld is made and checked. Kept with the weld.
fn tail(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld::{POSITIONS, QUALITY_STANDARDS};
    {
        let processes = look::named(state.weld_type);
        let mut labels: Vec<&str> = processes.iter().map(|(_, name)| *name).collect();
        // a saved weld's own process (a variant or a hybrid) stays in the list
        let own = state.process.clone();
        let current = match processes.iter().position(|(number, _)| *number == own) {
            Some(index) => index,
            None => {
                labels.push(if own.is_empty() { "Not set" } else { own.as_str() });
                labels.len().saturating_sub(1)
            }
        };
        let mut selected = current;
        render(sink, [Field::choice("symbol_process", "Process", &mut selected, &labels)]);
        if selected != current
            && let Some((number, _)) = processes.get(selected)
        {
            state.process = (*number).into();
        }
    }
    {
        let levels: Vec<String> = QUALITY_STANDARDS.iter().flat_map(|standard| ["B", "C", "D"].map(|level| format!("{standard}-{level}"))).collect();
        let mut labels = vec!["Not set"];
        labels.extend(levels.iter().map(String::as_str));
        let current = levels.iter().position(|level| *level == state.quality).map_or(0, |index| index + 1);
        let mut selected = current;
        render(sink, [Field::choice("symbol_quality", "Quality", &mut selected, &labels)]);
        if selected != current {
            state.quality = selected.checked_sub(1).and_then(|index| levels.get(index)).cloned().unwrap_or_default();
        }
    }
    {
        let mut labels = vec!["Not set"];
        labels.extend(POSITIONS.iter().copied());
        let current = POSITIONS.iter().position(|name| *name == state.position).map_or(0, |index| index + 1);
        let mut selected = current;
        render(sink, [Field::choice("symbol_position", "Position", &mut selected, &labels)]);
        if selected != current {
            state.position = selected.checked_sub(1).and_then(|index| POSITIONS.get(index)).map(|name| (*name).to_owned()).unwrap_or_default();
        }
    }
    render(
        sink,
        [
            Field::text("symbol_filler", "Filler", &mut state.filler, "e.g. ISO 14341-A G 3Si1"),
            Field::text("symbol_wps", "WPS", &mut state.wps, ""),
            Field::text("symbol_note", "Note", &mut state.tail_text, ""),
        ],
    );
    one_line(&mut state.filler, 128);
    one_line(&mut state.wps, 64);
    one_line(&mut state.tail_text, 256);
    if symbol::layout(state).writes_text() {
        render(sink, [Field::hint("symbol_tail_hint", tr!("ui.weld.tail_in_lists"))]);
        return;
    }
    // (one item or none has nothing to stand below)
    if symbol::tail_has_items(state) {
        let before = symbol::tail_lines(state);
        let mut lines = before;
        render(sink, [Field::toggle("symbol_tail_lines", tr!("ui.weld.tail_lines"), &mut lines)]);
        if lines != before {
            symbol::set_tail_lines(state, lines);
        }
    }
    render(sink, [Field::hint("symbol_tail_hint", "The tail shows process, quality, position, filler, WPS and note, in that order.")]);
}

/// The tail: its own block, on the right of the reference line.
pub(in crate::weld_panel) fn tail_block(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_tail", "Tail", |sink| tail(sink, state));
}

/// The top of the editor: the convention the symbol is drawn in.
pub(in crate::weld_panel) fn top(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    let title = format!("{} · {}", state.number, tr(state.weld_type.info().label));
    group_titled(host, "symbol", &title, |sink| {
        standard(sink, state);
        joint_texts(sink, state);
        render(
            sink,
            [Field::hint(
                "symbol_help",
                "The symbol is the form: set each side of the line, the marks and the tail. It is the same record as the bead.",
            )],
        );
    });
}

/// The weld's section with its sizes named, beside the symbol drawn large.
pub(super) fn section(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_section", "Section", |sink| {
        let sketch = Some((size::figure(state.weld_type), crate::weld_figures::from_panel(state)));
        render(
            sink,
            [Field::accessory(
                "symbol_section_figure",
                crate::tool_form::Accessory::WeldSize(SizeSection { sketch, rows: Vec::new(), focus: &mut state.focus_dimension, reveal: false }),
            )],
        );
        render(sink, [Field::hint("symbol_footer", "Changes apply to the bead and the symbol at once.")]);
    });
}
