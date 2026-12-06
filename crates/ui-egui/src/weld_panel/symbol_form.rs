//! The Symbol section: the weld's symbol as rows, in the order of its editor, around the live
//! drawing pinned under the panel. Every row reads and writes the same record as the bead; the
//! text is English for now (it moves to the message catalogs before the weld tool ships).
use super::*;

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

/// What sits on the reference line: the side, the contour, the size and the type.
fn on_the_line(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState, event: &mut WeldPanelEvent, reveal: bool) {
    if sided(state.weld_type) {
        side_choice(sink, state, "symbol_side", "Weld on", &["weld:symbol:side:arrow", "weld:symbol:side:other", "weld:symbol:side:both"]);
    }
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
    render(sink, [Field::content("symbol_tail", Content::Heading("Tail"))]);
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

/// The weld's symbol, defined by rows. Closed until asked for; a click on the pinned symbol
/// opens it and brings it into view.
pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    let asked = state.symbol_requested.swap(false, std::sync::atomic::Ordering::Relaxed);
    if asked {
        state.symbol_open = true;
    }
    group_titled(host, "symbol", "Symbol", |sink| {
        // why the drawing under the panel is not the whole symbol, where it cannot say so itself
        let undrawn = symbol::undrawn(state);
        if let Some(reason) = undrawn.filter(|reason| state.symbol_open || *reason == "ui.weld.symbol.legs_unavailable") {
            render(sink, [Field::hint("symbol_undrawn", tr(reason))]);
        }
        let title = format!("Define weld · {} · {}", state.number, tr(state.weld_type.info().label));
        render(
            sink,
            [Field::accessory("symbol_open", crate::tool_form::Accessory::Disclosure { label: &title, expanded: &mut state.symbol_open })
                .target("weld:symbol")],
        );
        if !state.symbol_open {
            return;
        }
        standard(sink, state);
        render(
            sink,
            [Field::hint(
                "symbol_help",
                "The symbol is drawn under the panel as these rows are set. It is the same record as the bead.",
            )],
        );
        render(
            sink,
            [
                Field::toggle("symbol_field_weld", tr!("ui.weld.field"), &mut state.field_weld),
                Field::toggle("symbol_all_around", tr!("ui.weld.all_around"), &mut state.all_around),
                Field::hint("symbol_marks_hint", "Marks on the symbol only: they do not change the bead."),
            ],
        );
        on_the_line(sink, state, event, asked);
        tail(sink, state);
        render(
            sink,
            [
                Field::hint("symbol_views", "Preview: the symbol under the panel. Section: the sketch under Size."),
                Field::hint("symbol_footer", "Changes apply to the bead and the symbol at once."),
            ],
        );
    });
}
