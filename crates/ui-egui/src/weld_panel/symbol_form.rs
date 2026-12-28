//! The weld symbol's editor (its own window, [`symbol_window`]): the symbol is the form. The marks
//! at the arrow's corner on the left, the two sides of the reference line in the middle with the
//! line drawn between them, the tail on the right, the symbol and the weld's section drawn large
//! below. Every row reads and writes the same record as the bead; the text is English for now
//! (it moves to the message catalogs before the weld tool ships).
use super::*;
use solidcraft_feature_weld::symbol_drawing as weld;
use solidcraft_feature_weld::weld_symbol_by_hand::{SideByHand, SymbolByHand};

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
    if state.both_sides && state.takes_sides() { (true, true) } else { (state.side != 1, state.side == 1) }
}

/// The sides of the line that have a sign: [`sides_on`], and beside a weld built on no side the sign set on the
/// symbol alone.
fn signs_on(state: &WeldPanelState) -> (bool, bool) {
    let (arrow, other) = sides_on(state);
    let own = |side: &SideByHand| !state.takes_sides() && matches!(side.sign, Some(Some(_)));
    (arrow || own(&state.by_hand.arrow_side), other || own(&state.by_hand.other_side))
}

/// The sign of a weld built on no side put on one side of the line, or taken off it. The weld is on one of the
/// two; a sign on both is set on the symbol alone, which is saved and told (it was drawn here and lost on Done), its
/// size the weld's until one is set. A sign on the middle of the line is there once, and goes to the side turned on.
fn set_sign(state: &mut WeldPanelState, other: bool, on: bool) {
    let weld_on_other = sides_on(state).1;
    let own = symbol::record(state).ok().and_then(|own| if weld_on_other { own.other_side } else { own.arrow_side });
    let mut set = SideByHand::default();
    let mut side = other;
    match own {
        Some(own) if on && !own.kind.is_centred() => {
            set.sign = Some(Some(own.kind));
            state.by_hand_open = true;
        }
        // (a sign set there is let go)
        _ if !on && other != weld_on_other => {}
        // the weld goes to the side turned on, or off this one (nor has a tack a sign to be on both)
        _ => {
            side = other == on;
            set_sides(state, !side, side);
        }
    }
    *by_hand(state, side) = set;
    let key = if side { "symbol_only_other" } else { "symbol_only_arrow" };
    state.by_hand_drafts.retain(|id, _| !id.starts_with(key));
}

/// Said under a sign that [`set_sign`] set on the symbol alone.
const SIGN_ALONE: &str = "On the symbol alone: this weld is built where it is picked. What this sign says is set below.";

/// Said of a sign on the middle of the line, which has no second one ([`set_sign`]).
const ONE_SIGN: &str = "A resistance weld has one sign, on the middle of the line, for both sides. Its numbers stand on the side ticked.";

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
        let empty = size::stand_ins(state, &letters);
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
pub(in crate::weld_panel) fn arrow_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_arrow", "Arrow side", |sink| {
        // offered whatever the parts are: what they cannot build is said in the corner
        let (arrow, other) = signs_on(state);
        let mut on = arrow;
        render(sink, [Field::toggle("symbol_on_arrow", "Weld on the arrow side", &mut on)]);
        if on != arrow && !state.takes_sides() {
            set_sign(state, false, on);
        } else if on != arrow {
            // a weld is on one side at least: taken off here it goes to the other side
            set_sides(state, on, other || !on);
        }
        if sides_on(state).0 {
            on_the_line(sink, state, false);
        } else if signs_on(state).0 {
            render(sink, [Field::hint("symbol_arrow_alone", SIGN_ALONE)]);
        }
    });
}

/// The other side of the reference line. A weld on both sides is the same weld on each, or one
/// of its own on this side (its type, groove, contour and size: ISO 2553:2019 4.4.3, 5.4.2).
pub(in crate::weld_panel) fn other_side(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_other", "Other side", |sink| {
        let (arrow, other) = signs_on(state);
        let mut on = other;
        render(sink, [Field::toggle("symbol_on_other", "Weld on the other side", &mut on)]);
        if on != other && !state.takes_sides() {
            set_sign(state, true, on);
        } else if on != other {
            set_sides(state, arrow || !on, on);
        }
        let centred = |own: weld::Weld| [own.arrow_side, own.other_side].into_iter().flatten().any(|side| side.kind.is_centred());
        if symbol::record(state).is_ok_and(centred) {
            render(sink, [Field::hint("symbol_one_sign", ONE_SIGN)]);
        }
        let (arrow, other) = sides_on(state);
        if !other {
            if signs_on(state).1 {
                render(sink, [Field::hint("symbol_other_alone", SIGN_ALONE)]);
            }
            return;
        }
        if !arrow {
            on_the_line(sink, state, false);
            return;
        }
        let mut own = state.other.is_some();
        // (nothing to tick where the panel has no such switch: a T cut from one face always has a fillet behind
        // its groove, and a relief filled is one weld through the sheet)
        if !(state.weld_type == WeldType::Butt && state.t_one_face || state.fills_relief()) {
            render(sink, [Field::toggle("symbol_other_own", "A weld of its own on this side", &mut own)]);
        }
        if own != state.other.is_some() {
            // it starts as the arrow side's weld
            state.other = own.then(|| Box::new(WeldPanelState { other: None, ..state.clone() }));
        }
        let types = state.other_types.clone();
        match state.other.as_deref_mut() {
            Some(other) => {
                side_shape(sink, other, types.as_deref());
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

/// The types laid along a joint: what the other side's own weld can be, before the parts are read. The
/// others lie at a place of their own, which the arrow side's picks do not name.
const ALONG_A_JOINT: [&str; 4] = ["fillet", "butt", "edge", "tack"];

/// The other side's own weld type, of `types` where they are read from the parts, and a groove weld's
/// groove shape (the arrow side's is read from the plates; this one is the symbol's).
pub(super) fn side_shape(sink: &mut FieldsSink<'_>, other: &mut WeldPanelState, types: Option<&[&'static str]>) {
    let types = types.unwrap_or(&ALONG_A_JOINT);
    let fits = |info: &TypeInfo| info.label.strip_prefix("ui.weld.type.").is_some_and(|name| types.contains(&name));
    // (the type it has stays in the list: one set by a command, or on another joint)
    let offered: Vec<&TypeInfo> = TYPES.iter().filter(|info| info.weld_type == other.weld_type || fits(info)).collect();
    let names: Vec<&str> = offered.iter().map(|info| tr(info.label)).collect();
    let current = offered.iter().position(|info| info.weld_type == other.weld_type).unwrap_or(0);
    let mut selected = current;
    render(sink, [Field::choice("symbol_other_type", "Type", &mut selected, &names)]);
    if selected != current
        && let Some(info) = offered.get(selected)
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
    if other && !state.takes_sides() {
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
        // (a flare weld in both its channels; round a tab in its slot)
        WeldType::Butt => state.hollow_joint || flares(state) || state.closed_run,
        _ => false,
    };
    if state.all_around && !goes_round && laid_in_lengths(state) {
        said.push("All around is not built on this weld, and one laid in lengths has no circle in its symbol (ISO 2553:2019 4.5.2).".to_owned());
    } else if state.all_around && !goes_round {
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

/// What is kept with the weld beside its tail: the treatment and the testing note. Folded, its row says what is set.
fn data(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let (preheat, pwht) = (tr!("ui.weld.data.preheat"), tr!("ui.weld.data.pwht"));
    let (low_hydrogen, note) = (tr!("ui.weld.data.low_hydrogen"), tr!("ui.weld.data.test_note"));
    let texts = [(preheat, &state.preheat), (pwht, &state.pwht), (note, &state.ndt_note)];
    let mut set: Vec<String> =
        texts.iter().filter(|(_, text)| !text.trim().is_empty()).map(|(name, text)| format!("{name}: {}", text.trim())).collect();
    if state.low_hydrogen {
        set.push(low_hydrogen.to_owned());
    }
    let label = if set.is_empty() { tr!("ui.weld.data.none").to_owned() } else { set.join(" · ") };
    let folded = crate::tool_form::Accessory::Disclosure { label: &label, expanded: &mut state.data_open };
    render(sink, [Field::accessory("weld_data_open", folded).target("weld:data")]);
    if !state.data_open {
        return;
    }
    // (asked for already, it stays there to be taken off)
    let asks = state.low_hydrogen || WeldPanelState::has_consumable(&state.process);
    let mut rows = vec![Field::text("weld_preheat", preheat, &mut state.preheat, "min 100 °C"), Field::text("weld_pwht", pwht, &mut state.pwht, "")];
    if asks {
        rows.push(Field::toggle("weld_low_hydrogen", low_hydrogen, &mut state.low_hydrogen));
    }
    rows.push(Field::text("weld_test_note", note, &mut state.ndt_note, ""));
    rows.push(Field::hint("weld_data_hint", tr!("ui.weld.data.hint")));
    render(sink, rows);
    one_line(&mut state.preheat, 64);
    one_line(&mut state.pwht, 128);
    one_line(&mut state.ndt_note, 256);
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
            // (a group of ISO 9606-1 Table 3 behind it is compared with the welder's certificate, [`covers_filler`] in feature-weld)
            Field::text("symbol_filler", "Filler", &mut state.filler, "e.g. ISO 14341-A G 3Si1, or ER70S-6 FM1 with its filler group"),
            Field::text("symbol_wps", "WPS", &mut state.wps, ""),
            Field::text("symbol_note", "Note", &mut state.tail_text, ""),
        ],
    );
    data(sink, state);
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
    state.papers_group(host);
    state.testing_group(host);
}

/// The switch that shows the values set on the symbol alone, and the way back to the symbol as built.
pub(super) fn symbol_only(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    group_titled(host, "symbol_only", tr!("ui.weld.symbol_only"), |sink| {
        render(sink, [Field::toggle("symbol_only_open", tr!("ui.weld.symbol_only.show"), &mut state.by_hand_open)]);
        if state.by_hand_open {
            render(sink, [Field::hint("symbol_only_hint", tr!("ui.weld.symbol_only.hint"))]);
        }
        let mut back = false;
        let set = !state.by_hand.is_empty() || !state.by_hand_drafts.is_empty();
        render(sink, [Field::action("symbol_only_back", tr!("ui.weld.symbol_only.back"), set, &mut back)]);
        if back {
            state.clear_by_hand();
        }
    });
}

/// The values set by hand on one side of the symbol.
fn by_hand(state: &mut WeldPanelState, other: bool) -> &mut SideByHand {
    if other { &mut state.by_hand.other_side } else { &mut state.by_hand.arrow_side }
}

/// A box for a number set on the symbol alone, `set` as it is saved (a `length` in mm), its greyed
/// text what the symbol says as `built`. Gives what was typed once it changes: nothing, as built; a
/// dash, left off the symbol. What cannot be read changes nothing and Done refuses it
/// ([`symbol::by_hand_read`]).
fn own_value(
    sink: &mut FieldsSink<'_>,
    state: &mut WeldPanelState,
    id: &str,
    label: &str,
    set: Option<Option<f64>>,
    built: Option<f64>,
    length: bool,
) -> Option<Option<Option<f64>>> {
    let number = |v: f64| format!("{}", (v * 1000.0).round() / 1000.0);
    let mut text = match (state.by_hand_drafts.get(id), set) {
        (Some((text, _)), _) => text.clone(),
        (None, None) => String::new(),
        (None, Some(None)) => "-".to_owned(),
        (None, Some(Some(v))) if length => state.shown(v),
        (None, Some(Some(v))) => number(v),
    };
    let before = text.clone();
    let hint = built.map_or_else(|| "-".to_owned(), number);
    render(sink, [Field::text(id, label, &mut text, &hint)]);
    if text == before {
        return None;
    }
    let read = match text.trim() {
        "" => Some(None),
        "-" => Some(Some(None)),
        typed if length => state.mm(typed).map(|v| Some(Some(v))),
        typed => crate::ui_kit::parse_number(typed).map(|v| Some(Some(v))),
    };
    state.by_hand_drafts.insert(id.to_owned(), (text, read.is_some()));
    read
}

/// What the symbol says on one side whatever the weld is: its sign, then each value that sign takes.
pub(in crate::weld_panel) fn symbol_only_side(host: &mut impl ToolBody, state: &mut WeldPanelState, other: bool) {
    let built = symbol::as_built(state).ok();
    let (key, title) =
        if other { ("symbol_only_other", tr!("ui.weld.symbol_only.other")) } else { ("symbol_only_arrow", tr!("ui.weld.symbol_only.arrow")) };
    let Ok(convention) = symbol::convention(state) else { return };
    let standard = convention.standard();
    let name = |what: &str| format!("{key}_{what}");
    group_titled(host, key, title, |sink| {
        let signs = weld::Kind::SIGNS;
        let mut names: Vec<&str> = vec![tr!("ui.weld.symbol_only.as_built"), tr!("ui.weld.symbol_only.none")];
        names.extend(signs.iter().map(|sign| sign.name()));
        let before = match by_hand(state, other).sign {
            None => 0,
            Some(None) => 1,
            Some(Some(sign)) => 2 + signs.iter().position(|s| *s == sign).unwrap_or(0),
        };
        let mut chosen = before;
        render(sink, [Field::choice(&name("sign"), tr!("ui.weld.symbol_only.sign"), &mut chosen, &names)]);
        if chosen != before {
            let sign = match chosen {
                0 => None,
                1 => Some(None),
                n => signs.get(n - 2).map(|sign| Some(*sign)),
            };
            // (what was set went with the sign that was there)
            *by_hand(state, other) = SideByHand { sign, ..SideByHand::default() };
            state.by_hand_drafts.retain(|id, _| !id.starts_with(key));
        }
        let set = by_hand(state, other).clone();
        // the greyed text: the symbol as built under the sign set, which keeps what it can carry of the weld's
        let mut signed = SymbolByHand::default();
        *(if other { &mut signed.other_side } else { &mut signed.arrow_side }) = SideByHand { sign: set.sign, ..SideByHand::default() };
        let built = built.as_ref().map(|built| signed.on(built).0.shown(convention, state.unit.1));
        let built = built.and_then(|built| if other { built.other_side } else { built.arrow_side });
        let Some(kind) = set.sign.unwrap_or(built.as_ref().map(|side| side.kind)) else { return };
        let own = built.as_ref().filter(|side| side.kind == kind);
        let unit = state.unit.1;

        let size = own.and_then(|side| side.size);
        let shape = set.size.flatten().or(size.map(|size| size.map(|v| v * unit))).or_else(|| weld::Size::blank(kind, standard.by_leg));
        // (no box for a size the standard has no rule for)
        let shape = shape.filter(|_| !standard.rules.no_size.contains(&kind));
        for (n, (letter, _)) in shape.iter().flat_map(|shape| shape.parts()).enumerate() {
            // (nor for a plug's depth of filling)
            if standard.rules.no_filling && kind == weld::Kind::Plug && letter == "s" {
                continue;
            }
            let label = format!("{} {letter}", tr!("ui.weld.symbol_only.size"));
            // (0: a plug filled full has no depth)
            let part = |size: weld::Size| size.parts().get(n).map(|(_, v)| *v).filter(|v| *v > 0.0);
            let was = set.size.map(|size| size.and_then(part));
            if let Some(typed) = own_value(sink, state, &name(&format!("size_{n}")), label.trim(), was, size.and_then(part), true) {
                by_hand(state, other).size = typed.map(|v| shape.zip(v).map(|(shape, v)| shape.with_part(n, v)));
                // (cleared or left off, both numbers of a size are)
                if !matches!(typed, Some(Some(_))) {
                    let sizes = name("size_");
                    state.by_hand_drafts.retain(|id, _| !id.starts_with(&sizes));
                }
            }
        }
        let length = own.and_then(|side| side.length_mm);
        if let Some(typed) = own_value(sink, state, &name("length"), tr!("ui.weld.symbol_only.length"), set.length_mm, length, true) {
            by_hand(state, other).length_mm = typed;
        }
        let row = own.and_then(|side| side.intermittent);
        // (AWS A2.4 writes no count but the one outside a sign: `Weld::shown`)
        if standard.lengths.count || kind.counted_outside(convention) {
            let (id, count) = (name("count"), row.and_then(|row| row.count));
            let was = set.count.map(|count| count.map(f64::from));
            if let Some(typed) = own_value(sink, state, &id, tr!("ui.weld.symbol_only.count"), was, count.map(f64::from), false) {
                let whole = |v: f64| (v.fract() == 0.0 && (2.0..=10_000.0).contains(&v)).then_some(v as u16);
                match typed {
                    Some(Some(v)) if whole(v).is_none() => {
                        if let Some(draft) = state.by_hand_drafts.get_mut(&id) {
                            draft.1 = false;
                        }
                    }
                    typed => by_hand(state, other).count = typed.map(|v| v.and_then(whole)),
                }
            }
        }
        let pitch = row.map(|row| row.pitch_mm);
        if let Some(typed) = own_value(sink, state, &name("pitch"), tr!("ui.weld.symbol_only.pitch"), set.pitch_mm, pitch, true) {
            by_hand(state, other).pitch_mm = typed;
        }
        if kind.is_butt() && !standard.layout.writes_text() {
            let gap = own.and_then(|side| side.gap_mm);
            if let Some(typed) = own_value(sink, state, &name("gap"), tr!("ui.weld.symbol_only.gap"), set.gap_mm, gap, true) {
                by_hand(state, other).gap_mm = typed;
            }
            let angle = own.and_then(|side| side.angle_deg);
            if let Some(typed) = own_value(sink, state, &name("angle"), tr!("ui.weld.symbol_only.angle"), set.angle_deg, angle, false) {
                by_hand(state, other).angle_deg = typed;
            }
        }
        const CONTOURS: [Option<weld::Contour>; 5] =
            [None, Some(weld::Contour::Flush), Some(weld::Contour::Convex), Some(weld::Contour::Concave), Some(weld::Contour::ToesBlended)];
        let names = [
            tr!("ui.weld.symbol_only.as_built"),
            tr!("ui.weld.symbol_only.none"),
            tr!("ui.weld.face.flat_flush"),
            tr!("ui.weld.convex"),
            tr!("ui.weld.concave"),
            tr!("ui.weld.symbol_only.toes_blended"),
        ];
        let before = set.contour.map_or(0, |contour| 1 + CONTOURS.iter().position(|c| *c == contour).unwrap_or(0));
        let mut chosen = before;
        render(sink, [Field::choice(&name("contour"), tr!("ui.weld.symbol_only.contour"), &mut chosen, &names)]);
        if chosen != before {
            by_hand(state, other).contour = chosen.checked_sub(1).and_then(|n| CONTOURS.get(n)).copied();
        }
    });
}

/// The circle, the flag and the tail the symbol has whatever the weld is.
pub(super) fn symbol_only_marks(host: &mut impl ToolBody, state: &mut WeldPanelState) {
    let built = symbol::as_built(state).ok();
    let staggers = state.by_hand.staggered.is_some() || built.as_ref().is_some_and(|built| state.by_hand.on(built).0.rows_on_both_sides());
    let built = built.and_then(|built| built.tail).unwrap_or_else(|| "-".to_owned());
    group_titled(host, "symbol_only_marks", tr!("ui.weld.symbol_only.marks"), |sink| {
        let names = [tr!("ui.weld.symbol_only.as_built"), tr!("ui.weld.symbol_only.shown"), tr!("ui.weld.symbol_only.not_shown")];
        // (lengths stand staggered only where both sides have them)
        if staggers {
            let before = state.by_hand.staggered.map_or(0, |on| if on { 1 } else { 2 });
            let mut chosen = before;
            render(sink, [Field::choice("symbol_only_staggered", tr!("ui.weld.staggered"), &mut chosen, &names)]);
            if chosen != before {
                state.by_hand.staggered = [None, Some(true), Some(false)].get(chosen).copied().flatten();
            }
        }
        for (id, label, mark) in [
            ("symbol_only_field", tr!("ui.weld.field"), &mut state.by_hand.field),
            ("symbol_only_all_around", tr!("ui.weld.all_around"), &mut state.by_hand.all_round),
        ] {
            let before = mark.map_or(0, |on| if on { 1 } else { 2 });
            let mut chosen = before;
            render(sink, [Field::choice(id, label, &mut chosen, &names)]);
            if chosen != before {
                *mark = [None, Some(true), Some(false)].get(chosen).copied().flatten();
            }
        }
        if symbol::layout(state).writes_text() {
            // (it has no tail)
            return;
        }
        const TAIL: &str = "symbol_only_tail";
        let mut text = match (state.by_hand_drafts.get(TAIL), &state.by_hand.tail) {
            (Some((text, _)), _) => text.clone(),
            (None, None) => String::new(),
            (None, Some(tail)) => tail.clone().unwrap_or_else(|| "-".to_owned()),
        };
        let before = text.clone();
        render(sink, [Field::text(TAIL, tr!("ui.weld.symbol_only.tail"), &mut text, &built)]);
        one_line(&mut text, weld::MAX_TAIL_BYTES);
        if text != before {
            state.by_hand.tail = match text.trim() {
                "" => None,
                "-" => Some(None),
                tail => Some(Some(tail.to_owned())),
            };
            state.by_hand_drafts.insert(TAIL.to_owned(), (text, true));
        }
    });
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
        render(sink, [Field::hint("symbol_footer", "Changes apply to the bead and the symbol at once, but for what is set on the symbol alone.")]);
    });
}
