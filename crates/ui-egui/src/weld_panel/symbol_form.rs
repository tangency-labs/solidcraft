//! The weld symbol's editor (its own window, [`symbol_window`]): the symbol is the form. The marks
//! at the arrow's corner on the left, the two sides of the reference line in the middle with the
//! line drawn between them, the tail on the right, the symbol and the weld's section drawn large
//! below. Every row reads and writes the same record as the bead; the text is English for now
//! (it moves to the message catalogs before the weld tool ships).
use super::*;
use solidcraft_feature_weld::symbol_drawing as weld;

/// Keeps a typed text one plain line within the bytes the document takes for it.
fn one_line(text: &mut String, bytes: usize) {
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
    let current = SYMBOL_STANDARDS.iter().position(|name| *name == state.symbol_standard).unwrap_or(0);
    let mut selected = current;
    render(
        sink,
        [Field::segments(
            "symbol_standard",
            "Standard",
            &mut selected,
            &[tr!("ui.weld.standard.iso_a"), tr!("ui.weld.standard.iso_b"), tr!("ui.weld.standard.aws")],
            &["weld:symbol:standard:iso_a", "weld:symbol:standard:iso_b", "weld:symbol:standard:aws"],
        )],
    );
    if selected != current
        && let Some(name) = SYMBOL_STANDARDS.get(selected)
    {
        state.symbol_standard = (*name).into();
    }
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

/// What sits on the reference line on a side: the contour over the weld's sign and its size.
fn on_the_line(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let reveal = false;
    if finished(state.weld_type) {
        finish_choice(sink, state, "symbol_contour", "Contour");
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
        let leg = size::kept_leg_text(state);
        let before = (state.weld_type == WeldType::Fillet).then(|| size::equal_size(state).to_owned());
        {
            let (rows, focus) = size::size_rows(state, &letters, &leg);
            render(sink, [Field::accessory("symbol_size", crate::tool_form::Accessory::WeldSize(SizeSection { sketch: None, rows, focus, reveal }))]);
        }
        if let Some(before) = before {
            size::follow_leg(state, &before);
        }
    }
}

/// The arrow side of the reference line: whether the weld is there, and what it carries.
pub(super) fn arrow_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_arrow", "Arrow side", |sink| {
        if sided(state) {
            let (arrow, other) = sides_on(state);
            let mut on = arrow;
            render(sink, [Field::toggle("symbol_on_arrow", "Weld on the arrow side", &mut on)]);
            if on != arrow {
                // a weld is on one side at least: taken off here it goes to the other side
                set_sides(state, on, other || !on);
            }
            if !sides_on(state).0 {
                return;
            }
        }
        on_the_line(sink, state);
    });
}

/// The other side of the reference line. A weld on both sides is one record: the same size and
/// contour on each, set on the arrow side.
pub(super) fn other_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_other", "Other side", |sink| {
        if !sided(state) {
            render(sink, [Field::hint("symbol_one_side", "This weld has one side: the arrow side.")]);
            return;
        }
        let (arrow, other) = sides_on(state);
        let mut on = other;
        render(sink, [Field::toggle("symbol_on_other", "Weld on the other side", &mut on)]);
        if on != other {
            set_sides(state, arrow || !on, on);
        }
        let (arrow, other) = sides_on(state);
        if other && !arrow {
            on_the_line(sink, state);
        } else if other {
            render(sink, [Field::hint("symbol_same", "The same size and contour as the arrow side.")]);
        }
    });
}

/// The reference line, drawn between the two sides: the arrow at its left end, the tail's fork at
/// its right, and the dashed line of ISO 2553 system A on the side the convention puts it.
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
    painter.add(egui::Shape::convex_polygon(vec![tip, tip + back + across, tip + back - across], t.form_ink, egui::Stroke::NONE));
    // the tail
    for up in [-1.0, 1.0] {
        painter.line_segment([egui::pos2(right, y), egui::pos2(right + t.space_12, y + up * t.space_8)], stroke);
    }
    if let weld::Convention::Iso2553_2019A { identification } = symbol::convention(state) {
        let off = if matches!(identification, weld::IdentificationLine::Below) { t.space_6 } else { -t.space_6 };
        painter.extend(egui::Shape::dashed_line(&[egui::pos2(left, y + off), egui::pos2(right, y + off)], stroke, t.space_8, t.space_4));
    }
}

/// The marks at the arrow's corner, which change the symbol only, and what the weld is.
pub(super) fn marks(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    group_titled(host, "symbol_marks", "Marks", |sink| {
        render(sink, [Field::toggle("symbol_field_weld", tr!("ui.weld.field"), &mut state.field_weld)]);
        // all around is a fillet's mark: a bead round the whole joint
        if state.weld_type == WeldType::Fillet {
            render(sink, [Field::toggle("symbol_all_around", tr!("ui.weld.all_around"), &mut state.all_around)]);
        } else {
            state.all_around = false;
        }
        render(sink, [Field::hint("symbol_marks_hint", "Marks on the symbol only: they do not change the bead.")]);
    });
    group_titled(host, "symbol_weld", "Weld", |sink| weld_type(sink, state, event));
}

/// The weld's type, and a groove weld's backing strip.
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
    // a groove weld's backing strip: ISO 2553's M (left in place) and MR (taken off)
    if state.weld_type == WeldType::Butt {
        let current = match state.root {
            3 => 1,
            4 => 2,
            _ => 0,
        };
        let mut selected = current;
        render(sink, [Field::choice("symbol_backing", "Backing", &mut selected, &["None", "M: strip left in place", "MR: strip taken off"])]);
        if selected != current {
            state.root = match selected {
                1 => 3,
                2 => 4,
                _ => 0,
            };
        }
        if selected > 0 {
            render(sink, [Field::hint("symbol_backing_hint", "Backing strip: click the strip as a third part.")]);
        }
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
        [Field::text("symbol_filler", "Filler", &mut state.filler, "e.g. ISO 14341-A G 3Si1"), Field::text("symbol_note", "Note", &mut state.tail_text, "")],
    );
    one_line(&mut state.filler, 128);
    one_line(&mut state.tail_text, 256);
    render(
        sink,
        [Field::accessory(
            "symbol_more",
            crate::tool_form::Accessory::Disclosure { label: "Advanced: WPS, NDT note", expanded: &mut state.symbol_more_open },
        )],
    );
    if state.symbol_more_open {
        render(sink, [Field::text("symbol_wps", "WPS", &mut state.wps, ""), Field::text("symbol_ndt_note", "NDT note", &mut state.ndt_note, "")]);
        one_line(&mut state.wps, 64);
        one_line(&mut state.ndt_note, 256);
    }
    render(sink, [Field::hint("symbol_tail_hint", "Only the process is drawn in the tail yet. The rest is kept with the weld.")]);
}

/// The tail: its own block, on the right of the reference line.
pub(super) fn tail_block(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_tail", "Tail", |sink| tail(sink, state));
}

/// The top of the editor: the convention the symbol is drawn in, and what cannot be drawn yet.
pub(super) fn top(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    let title = format!("{} · {}", state.number, tr(state.weld_type.info().label));
    group_titled(host, "symbol", &title, |sink| {
        standard(sink, state);
        if let Some(reason) = symbol::undrawn(state) {
            render(sink, [Field::hint("symbol_undrawn", tr(reason))]);
        }
        render(sink, [Field::hint("symbol_help", "The symbol is the form: set each side of the line, the marks and the tail. It is the same record as the bead.")]);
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
