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

/// Whose limits the design's welds are accepted by, beside the symbols' standard: with the
/// document and level this weld is judged by.
fn limits(sink: &mut FieldsSink<'_>, state: &WeldPanelState, event: &mut WeldPanelEvent) {
    use solidcraft_engine::doc::{weld::WeldSettings, weld_acceptance::Acceptance};
    let current = Acceptance::ALL.iter().position(|a| *a == state.limits).unwrap_or(0);
    let mut selected = current;
    let settings = WeldSettings {
        weld_type: state.weld_type.info().label.strip_prefix("ui.weld.type.").unwrap_or_default().into(),
        symbol_standard: state.symbol_standard.clone(),
        quality: Some(state.quality.clone()),
        acceptance: state.limits,
        ..WeldSettings::default()
    };
    let hint = match settings.judged_by() {
        Some(by) => tr!("ui.weld.limits.judged_by", limits = by),
        None if settings.is_judged() => tr!("ui.weld.notice.no_limits").to_owned(),
        None => tr!("ui.weld.limits.help").to_owned(),
    };
    render(
        sink,
        [
            Field::segments(
                "weld_limits",
                tr!("ui.weld.limits"),
                &mut selected,
                &[tr!("ui.weld.limits.from_symbols"), tr!("ui.weld.limits.iso5817"), tr!("ui.weld.limits.aws_d1_1")],
                &["weld:symbol:limits:from_symbols", "weld:symbol:limits:iso5817", "weld:symbol:limits:aws_d1_1"],
            ),
            Field::hint("weld_limits_hint", &hint),
        ],
    );
    if selected != current
        && let Some(chosen) = Acceptance::ALL.get(selected)
    {
        *event = WeldPanelEvent::Limits(*chosen);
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
        let leg = size::kept_leg_text(state);
        let before = (state.weld_type == WeldType::Fillet).then(|| size::equal_size(state).to_owned());
        {
            let (rows, focus) = size::size_rows(state, &letters, &leg);
            render(sink, [Field::accessory(sizes, crate::tool_form::Accessory::WeldSize(SizeSection { sketch: None, rows, focus, reveal }))]);
        }
        if let Some(before) = before {
            size::follow_leg(state, &before);
        }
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
            state.other = own.then(|| Box::new(WeldPanelState { other: None, different_halves: false, ..state.clone() }));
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
    // (an edge weld whose picked edges close a loop is built all around)
    let edge_loop = state.weld_type == WeldType::Edge && state.closed_run;
    if state.all_around && state.weld_type != WeldType::Fillet && !edge_loop {
        said.push("All around is built on fillets only: here it is a mark on the symbol.".to_owned());
    }
    for side in std::iter::once(state).chain(state.other.as_deref().filter(|_| state.both_sides)) {
        if !finished(side.weld_type) && side.face != Face::Standard {
            said.push(format!("{} welds take no contour: the one chosen is neither built nor drawn.", name(side)));
        }
    }
    said
}

/// `said`, each line a warning above the editor; nothing when empty.
pub(super) fn notice(host: &mut impl ToolBody, said: &[String]) {
    let ids: Vec<String> = (0..said.len()).map(|i| format!("symbol_notice_{i}")).collect();
    crate::dialogs::tool_body::render(host, ids.iter().zip(said).map(|(id, line)| Field::warning(id, line)));
}

/// The reference line between the two sides: the dashed line of ISO 2553 system A on the side the
/// convention puts it.
pub(super) fn reference_line(host: &mut impl ToolBody, state: &WeldPanelState) {
    let dashed_below = match symbol::convention(state) {
        weld::Convention::Iso2553_2019A { identification } => Some(matches!(identification, weld::IdentificationLine::Below)),
        _ => None,
    };
    crate::dialogs::tool_body::render(
        host,
        [Field::accessory("symbol_reference_line", crate::tool_form::Accessory::WeldReferenceLine { dashed_below })],
    );
}

/// The marks at the arrow's corner (field weld, all around), and what the weld is.
pub(super) fn marks(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    group_titled(host, "symbol_marks", "Marks", |sink| {
        render(sink, [Field::toggle("symbol_field_weld", tr!("ui.weld.field"), &mut state.field_weld)]);
        // all around, offered on every weld: a fillet's bead is built round the whole joint, on
        // the others it is a mark (said in the corner)
        render(sink, [Field::toggle("symbol_all_around", tr!("ui.weld.all_around"), &mut state.all_around)]);
        let hint = "Field weld is a mark on the symbol only. All around also builds a fillet's bead on each side of the standing part.";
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
    render(sink, [Field::hint("symbol_tail_hint", "The tail shows process, quality, position, filler, WPS and note, in that order.")]);
}

/// The tail: its own block, on the right of the reference line.
pub(super) fn tail_block(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_tail", "Tail", |sink| tail(sink, state));
}

/// The top of the editor: the convention the symbol is drawn in, and whose limits the design's
/// welds are accepted by.
pub(super) fn top(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut WeldPanelEvent) {
    let title = format!("{} · {}", state.number, tr(state.weld_type.info().label));
    group_titled(host, "symbol", &title, |sink| {
        standard(sink, state);
        limits(sink, state, event);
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
