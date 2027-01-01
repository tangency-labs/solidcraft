//! The Size section: the sketch on top, then one labelled row per size the weld takes now.
use super::*;
use crate::tool_form::Field;

use solidcraft_ui_intent::form::weld::{SizeRow, SizeSection};

/// The leg for a throat, or with `by_leg` the throat for a leg, in a corner whose equal legs are
/// `per_throat` times the throat.
fn equal_leg(source: &str, by_leg: bool, per_throat: f64) -> Option<f64> {
    let source = crate::ui_kit::parse_number(source).filter(|v| *v > 0.0)?;
    let value = if by_leg { source / per_throat } else { source * per_throat };
    value.is_finite().then_some(value)
}

#[allow(dead_code)]
pub(in crate::weld_panel) fn leg_hint(state: &WeldPanelState) -> Option<String> {
    let (source, letter) = if state.size_by_leg { (&state.size.z, tr!("ui.weld.dim.a")) } else { (&state.size.a, tr!("ui.weld.dim.z")) };
    let value = equal_leg(source, state.size_by_leg, state.leg_per_throat)?;
    Some(tr!("ui.weld.size.equal_leg", letter = letter, value = &format!("{value:.3}")))
}

/// A number as size text: three decimals at most, no trailing zeros.
fn tidy(value: f64) -> String {
    let text = format!("{value:.3}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

impl WeldPanelState {
    /// The size in mm (a count as it is) the weld is built with while `letter`'s box is empty: what the
    /// box shows then ([`stand_ins`]) and what the panel sends, so that the two are one. None where the
    /// parts give the size, or the weld has none.
    pub(crate) fn basic_size(&self, letter: &str) -> Option<f64> {
        // (an edge weld on a mitre is the butt's bead there; its flush mark is as wide as the thinner wall)
        let mitre = self.weld_type == WeldType::Edge && self.mitre_joint;
        let flush = !(curved(self.face) || self.blend_toes);
        Some(match (if mitre { WeldType::Butt } else { self.weld_type }, letter) {
            (WeldType::Butt, "w") if mitre && flush => return None,
            // (an edge weld's s has no basic one: with none typed its symbol has no number)
            (WeldType::Butt, "s") if mitre => return None,
            (WeldType::Butt, "s") => self.depth_opens,
            (WeldType::Fillet | WeldType::Butt, "a") | (WeldType::Plug, "s") | (WeldType::Surfacing, "t") => 3.0,
            (WeldType::Fillet | WeldType::Butt | WeldType::Plug, "h") => 1.0,
            (WeldType::Fillet | WeldType::Butt, "o") => 2.0,
            (WeldType::Butt, "t") => solidcraft_engine::doc::weld_float::basic_depth(self.groove_name()),
            (WeldType::Butt, "w") | (WeldType::Tack, "n") => 4.0,
            // (on a sketch a dip is a quarter of the width where that is less)
            (WeldType::Edge, "h") if self.face == Face::Concave => match self.mm(&self.size.w) {
                Some(width) if self.floating => solidcraft_engine::doc::weld_edge::proposed_height(width).min(1.0),
                _ => 1.0,
            },
            (WeldType::Seam, "w") => 6.0,
            (WeldType::Spot | WeldType::Stud, "d") | (WeldType::Tack, "l") => 5.0,
            (WeldType::Tack, "e") => 40.0,
            (WeldType::Surfacing, "w") => 10.0,
            (WeldType::Surfacing, "n") => 1.0,
            _ => return None,
        })
    }
}

impl WeldPanelState {
    /// The sizes the view draws an arrow for (W63): the ones the weld is set by that have a box now, each with
    /// what its box shows.
    pub(crate) fn arrow_sizes(&self) -> Vec<(&'static str, String)> {
        let drawn: &[&str] = match self.weld_type {
            WeldType::Fillet => &["a", "z", "z1", "z2", "h"],
            WeldType::Butt | WeldType::Plug => &["s", "h"],
            WeldType::Edge => &["h"],
            WeldType::Stud => &["d"],
            WeldType::Spot | WeldType::Seam | WeldType::Surfacing | WeldType::Tack | WeldType::Interface => &[],
        };
        let letters: Vec<&'static str> = self.size_letters().into_iter().filter(|letter| drawn.contains(letter)).collect();
        let empty = stand_ins(self, &letters);
        let shown = |(letter, empty): (&'static str, String)| {
            let text = match letter {
                "a" => &self.size.a,
                "z" => &self.size.z,
                "z1" => &self.size.z1,
                "z2" => &self.size.z2,
                "h" => &self.size.h,
                "s" => &self.size.s,
                _ => &self.size.d,
            };
            (letter, if text.trim().is_empty() { empty } else { text.clone() })
        };
        letters.into_iter().zip(empty).map(shown).collect()
    }

    /// The size `letter` dragged in the view to `mm`: its box, and the other of throat and leg, as if typed.
    pub(crate) fn size_dragged(&mut self, letter: &str, mm: f64) {
        let (before, text) = (equal_size(self).to_owned(), self.shown(mm));
        match letter {
            "a" => self.size.a = text,
            "z" => self.size.z = text,
            "z1" => self.size.z1 = text,
            "z2" => self.size.z2 = text,
            "h" => self.size.h = text,
            "s" => self.size.s = text,
            _ => self.size.d = text,
        }
        follow_leg(self, &before);
    }
}

/// The equal leg the fillet has from its a or z box, `per_throat` times a throat; the basic throat's
/// while that box is empty.
fn kept_leg(state: &WeldPanelState, per_throat: f64) -> Option<f64> {
    if equal_size(state).trim().is_empty() {
        return state.basic_size("a").map(|a| a / state.unit.1 * per_throat);
    }
    let typed = crate::ui_kit::parse_number(if state.size_by_leg { &state.size.z } else { &state.size.a }).filter(|v| *v > 0.0)?;
    Some(if state.size_by_leg { typed } else { typed * per_throat })
}

/// Before the fillet is sized by the other of throat and leg: that one's box takes the same weld's size,
/// unless it says it already as written ("4.2" beside a throat of 3).
pub(in crate::weld_panel) fn carry_size(state: &mut WeldPanelState) {
    let by_leg = state.size_by_leg;
    let Some(value) = equal_leg(equal_size(state), by_leg, state.leg_per_throat) else { return };
    let other = if by_leg { &mut state.size.a } else { &mut state.size.z };
    // (to the places it is written with, one at least)
    let places = other.trim().split_once('.').map_or(0, |(_, f)| f.len()).max(1);
    let says = crate::ui_kit::parse_number(other).is_some_and(|o| format!("{o:.places$}") == format!("{value:.places$}"));
    if !says {
        *other = tidy(value);
    }
}

/// The equal leg as the text an empty leg box shows: `z`, or both of two legs left empty, is the leg of
/// the throat in this corner; one of two legs is as the builder takes it (a·√2 at any angle). Empty when
/// the fillet has none.
fn kept_leg_text(state: &WeldPanelState, letter: &str) -> String {
    let equal = letter == "z" || (state.size.z1.trim().is_empty() && state.size.z2.trim().is_empty());
    kept_leg(state, if equal { state.leg_per_throat } else { std::f64::consts::SQRT_2 }).map(tidy).unwrap_or_default()
}

/// The text of the a or z box, whichever sizes the fillet now.
pub(super) fn equal_size(state: &WeldPanelState) -> &str {
    if state.size_by_leg { &state.size.z } else { &state.size.a }
}

/// A and z describe the same equal-leg fillet: after an edit of the one shown, the other
/// follows. `before` is the shown one's text before the rows were drawn, so merely opening a
/// design or selecting a dimension preserves its authored text.
pub(super) fn follow_leg(state: &mut WeldPanelState, before: &str) {
    let (by_leg, per_throat) = (state.size_by_leg, state.leg_per_throat);
    let values = &mut state.size;
    let (source, other) = if by_leg { (&values.z, &mut values.a) } else { (&values.a, &mut values.z) };
    if source.as_str() != before
        && let Some(value) = equal_leg(source, by_leg, per_throat)
    {
        *other = value.to_string();
    }
}

/// What a size is, in words; the row's label ends with its letter. English for now (the text
/// moves to the message catalogs before the weld tool ships).
fn words(weld_type: WeldType, face: Face, letter: &str) -> &'static str {
    match (weld_type, letter) {
        // (of the fillet on top of its groove)
        (WeldType::Butt, "a") => tr!("ui.weld.fillet_on_top.throat"),
        (WeldType::Butt, "z") => tr!("ui.weld.fillet_on_top.leg"),
        (_, "a") => "Throat",
        (_, "z") => "Leg",
        (_, "z1") => "Leg on the first part",
        (_, "z2") => "Leg on the second part",
        (_, "h") if face == Face::Concave => "Face depth",
        (_, "h") => "Face height",
        (WeldType::Fillet, "s") => "Throat with penetration",
        (WeldType::Seam, "s") => "Depth into the web",
        (WeldType::Edge, "s") => "Weld metal thickness",
        (_, "s") => "Depth",
        (_, "d") => "Diameter",
        // a surfacing job's own words: each bead's width, how far it laps the one before, and
        // the height of a layer of beads
        (WeldType::Surfacing, "w") => "Bead width",
        (WeldType::Surfacing, "n") => "Layers (multiple passes)",
        // a touching mitre's toes, w apart across the mitre (B18)
        (WeldType::Butt, "w") => "Toe width",
        (_, "w") => "Width",
        (WeldType::Surfacing, "o") => "Bead overlap",
        (_, "o") => "Toe overlap",
        (WeldType::Surfacing, "t") => "Layer height",
        // (a flare groove's rounds are as far across)
        (WeldType::Butt, "t") => "Plate thickness",
        (_, "t") => "Layer thickness",
        (_, "l") => "Tack length",
        (_, "e") => "Spacing",
        (_, "n") => "Number",
        _ => "",
    }
}

/// What an empty box whose size comes from the parts or from another size shows.
fn from_the_parts(state: &WeldPanelState, letter: &str) -> &'static str {
    match (state.weld_type, letter) {
        (WeldType::Edge, "w") if state.mitre_joint => "the wall",
        // (no plates on a sketch: the width has to be typed there)
        (WeldType::Edge, "w") if !state.floating => "both edges",
        (WeldType::Edge, "h") => "a quarter of the width",
        (WeldType::Seam, "s") => "the sheet",
        (WeldType::Edge, "s") => "not on the symbol",
        (WeldType::Surfacing, "o") => "half a row",
        _ => "",
    }
}

/// What each of `letters`' boxes shows while it is empty: the size the weld is built with then
/// ([`WeldPanelState::basic_size`]), in the panel's unit.
pub(in crate::weld_panel) fn stand_ins(state: &WeldPanelState, letters: &[&'static str]) -> Vec<String> {
    let shown = |letter: &str| match letter {
        "z" | "z1" | "z2" => kept_leg_text(state, letter),
        "n" => state.basic_size(letter).map(|n| n.to_string()).unwrap_or_default(),
        _ => state.basic_size(letter).map_or_else(|| from_the_parts(state, letter).to_owned(), |mm| state.shown(mm)),
    };
    letters.iter().copied().map(shown).collect()
}

/// One labelled row for each of `letters`, in that order, over the panel's own size boxes, and
/// the panel's request for the keyboard. `empty` is what each box shows empty ([`stand_ins`]).
pub(super) fn size_rows<'a>(
    state: &'a mut WeldPanelState,
    letters: &[&'static str],
    empty: &'a [String],
) -> (Vec<SizeRow<'a>>, &'a mut Option<&'static str>) {
    let (weld_type, face, projected) = (state.weld_type, state.face, state.projection_label());
    // (a size held by an edge is told with its reason, and is not the one proposed)
    let pressed = state.presses_sheets() && state.held_spot().is_none();
    let melted = state.melts_sheets();
    // the design's unit, as the boxes read their bare numbers (item 18)
    let unit: &'a str = if state.unit.0 == "mm" { tr!("ui.weld.mm") } else { state.unit.0.as_str() };
    // (h1 and h2, a face set on each half, have their boxes under Advanced; o, a row of spots'
    // inset, has its own under the sketch)
    let SizeValues { a, z, z1, z2, h, h1: _, h2: _, s, d, n, l, e, t, w, o: _ } = &mut state.size;
    let mut boxes = [
        ("a", Some(a)),
        ("z", Some(z)),
        ("z1", Some(z1)),
        ("z2", Some(z2)),
        ("h", Some(h)),
        ("s", Some(s)),
        ("d", Some(d)),
        ("n", Some(n)),
        ("l", Some(l)),
        ("e", Some(e)),
        ("t", Some(t)),
        ("w", Some(w)),
        ("o", Some(&mut state.overlap)),
    ];
    let mut rows: Vec<SizeRow<'_>> = Vec::new();
    for (letter, empty) in letters.iter().copied().zip(empty) {
        if let Some(value) = boxes.iter_mut().find(|slot| slot.0 == letter).and_then(|slot| slot.1.take()) {
            rows.push(SizeRow {
                name: letter,
                label: projected.filter(|_| letter == "d").unwrap_or_else(|| words(weld_type, face, letter)),
                letter: Some(letter),
                value,
                placeholder: empty,
                unit: if letter == "n" { tr!("ui.weld.unit.count") } else { unit },
                hint: (weld_type == WeldType::Spot && pressed && letter == "d").then_some("ui.weld.size.proposed"),
            });
        }
    }
    if melted {
        // typed as wide as on the face; the symbol gives the size where the sheets meet
        for row in &mut rows {
            match row.name {
                "d" => row.label = tr!("ui.weld.size.face_diameter"),
                "w" => row.label = tr!("ui.weld.size.face_width"),
                _ => {}
            }
        }
    }
    (rows, &mut state.focus_dimension)
}

/// A fillet is sized by its throat, by its equal leg, or by two legs of its own.
fn fillet_mode(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    // a weld saved with a leg of its own opens sized by its legs
    if state.legs_unequal() {
        state.unequal_legs = true;
    }
    let current = if state.unequal_legs { 2 } else { usize::from(state.size_by_leg) };
    let mut selected = current;
    render(
        sink,
        [Field::segments(
            "size_mode",
            "Sized by",
            &mut selected,
            &["Throat a", "Leg z", "Unequal legs"],
            &["weld:size_mode:throat", "weld:size_mode:leg", "weld:size_mode:legs"],
        )],
    );
    if selected == current {
        return;
    }
    if selected == 2 {
        state.unequal_legs = true;
        // start from the equal fillet the panel had
        if let Some(leg) = kept_leg(state, state.leg_per_throat) {
            let text = tidy(leg);
            for value in [&mut state.size.z1, &mut state.size.z2] {
                if value.trim().is_empty() {
                    *value = text.clone();
                }
            }
        }
    } else {
        state.unequal_legs = false;
        if state.size_by_leg != (selected == 1) {
            carry_size(state);
        }
        state.size_by_leg = selected == 1;
        state.size.z1.clear();
        state.size.z2.clear();
    }
}

/// A groove weld goes through the plates, or to a depth; a plug fills its hole, or to a depth.
fn penetration(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let mut selected = usize::from(state.partial_penetration);
    let options = [tr!("ui.weld.penetration.full"), tr!("ui.weld.penetration.partial")];
    render(
        sink,
        [Field::segments("penetration", if state.weld_type == WeldType::Plug { "Depth" } else { "Penetration" }, &mut selected, &options, &[])],
    );
    state.partial_penetration = selected == 1;
}

/// A fillet on top of a groove that ends in a corner, and which of its two sizes is given.
fn fillet_on_top(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    // (one box for both sides: the other side's own weld has its own size alone)
    if state.takes_fillet != Some(true) || state.is_other || state.floating || state.fills_relief() {
        return;
    }
    let read = !state.joint_unread;
    render(
        sink,
        [
            Field::toggle("fillet_on_top", tr!("ui.weld.fillet_on_top"), &mut state.add_fillet).enabled(read),
            Field::hint("fillet_on_top_hint", tr!("ui.weld.fillet_on_top.hint")),
        ],
    );
    if !state.add_fillet {
        return;
    }
    let current = usize::from(state.size_by_leg);
    let mut selected = current;
    let targets = ["weld:fillet_on_top:throat", "weld:fillet_on_top:leg"];
    render(sink, [Field::segments("fillet_on_top_size", "Sized by", &mut selected, &["Throat a", "Leg z"], &targets)]);
    if selected != current {
        carry_size(state);
        state.size_by_leg = selected == 1;
    }
}

/// The straight edge the bead rows on a flat face run along: a pick box of its own.
fn rows_along(sink: &mut FieldsSink<'_>, state: &WeldPanelState, event: &mut crate::weld_panel::WeldPanelEvent) {
    use solidcraft_ui_intent::form::{GeometryPick, PickList, PickOutcome};
    if state.floating || !state.rows_on_flat {
        return;
    }
    let (active, filled) = (state.size_target_active, state.rows_along.is_some());
    let name = |_: usize| state.rows_along.clone().unwrap_or_default();
    let pick = GeometryPick {
        label: tr!("ui.weld.rows_along"),
        prompt: if active { tr!("ui.weld.rows_along.pick") } else { tr!("ui.weld.rows_along.prompt") },
        help: tr!("ui.weld.rows_along.help"),
        active,
        filled,
        available: true,
        clearable: filled,
        expanded: None,
        chain: None,
        listed: filled.then_some(PickList {
            count: 1,
            label: &name,
            detail: None,
            tone: None,
            missing: 0,
            locates: false,
            lit: None,
            turn: None,
            flip: false,
            rows: None,
        }),
        colour: Some(crate::weld_panel::pick_ink(2)),
    };
    let mut outcome = PickOutcome::default();
    let field = Field::accessory("rows_along", crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome));
    render(sink, [field.target("dialog:action:rows_along")]);
    if outcome.clear || outcome.removed.is_some() {
        *event = crate::weld_panel::WeldPanelEvent::RowsAlongOff;
    } else if outcome.activate {
        *event = crate::weld_panel::WeldPanelEvent::SizeUpTo;
    }
}

/// The plane or the direction a floating weld's angle is read from: a pick box of its own. The angle it gives goes in the
/// angle's box; the pick is not kept (Q183).
fn angle_from(sink: &mut FieldsSink<'_>, state: &WeldPanelState, event: &mut crate::weld_panel::WeldPanelEvent) {
    use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};
    if !state.angle_from_offered() {
        return;
    }
    let active = state.size_target_active;
    let pick = GeometryPick {
        label: tr!("ui.weld.angle_from"),
        prompt: if active { tr!("ui.weld.angle_from.pick") } else { tr!("ui.weld.angle_from.prompt") },
        help: tr!("ui.weld.angle_from.help"),
        active,
        filled: false,
        available: true,
        clearable: false,
        expanded: None,
        chain: None,
        listed: None,
        colour: Some(crate::weld_panel::pick_ink(2)),
    };
    let mut outcome = PickOutcome::default();
    let field = Field::accessory("angle_from", crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome));
    render(sink, [field.target("dialog:action:angle_from")]);
    if outcome.activate {
        *event = crate::weld_panel::WeldPanelEvent::SizeUpTo;
    }
}

/// A partial penetration whose depth changes along the joint (W25): its depth at each of two places or more.
/// Shown where the preview's builder can lay it, and for a weld that has depths.
fn depths(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    if !state.depths_shown() || (!state.depth_may_change && state.depths.is_empty()) {
        return;
    }
    let mut changes = !state.depths.is_empty();
    render(sink, [Field::toggle("depths", tr!("ui.weld.depths"), &mut changes)]);
    if changes == state.depths.is_empty() {
        // from one depth to the same at the far end: nothing moves until a box does
        let typed = Some(state.size.s.clone()).filter(|s| !s.trim().is_empty());
        let depth = typed.or_else(|| state.basic_size("s").map(|mm| state.shown(mm))).unwrap_or_default();
        let end = state.shown(state.path_length.unwrap_or(100.0));
        state.depths = if changes { vec![["0".to_owned(), depth.clone()], [end, depth]] } else { Vec::new() };
    }
    if state.depths.is_empty() {
        return;
    }
    let unit = state.unit.0.clone();
    let depth_label = tr!("ui.weld.depths.depth", unit = &unit);
    for (i, [at, depth]) in state.depths.iter_mut().enumerate() {
        let (at_id, depth_id, number) = (format!("depths_at_{i}"), format!("depths_depth_{i}"), (i + 1).to_string());
        let at_label = tr!("ui.weld.depths.at", number = &number, unit = &unit);
        render(sink, [Field::text(&at_id, &at_label, at, "0"), Field::text(&depth_id, &depth_label, depth, "")]);
    }
    let (mut more, mut fewer, last) = (false, false, state.depths.len() - 1);
    render(
        sink,
        [
            Field::action("depths_more", tr!("ui.weld.depths.more"), true, &mut more),
            Field::action("depths_fewer", tr!("ui.weld.depths.fewer"), last > 1, &mut fewer),
            Field::hint("depths_hint", tr!("ui.weld.depths.hint")),
        ],
    );
    if more && let [.., [from, depth], [to, _]] = state.depths.as_slice() {
        let half = state.mm(from).zip(state.mm(to)).map(|(from, to)| state.shown((from + to) / 2.0));
        let place = [half.unwrap_or_else(|| from.clone()), depth.clone()];
        state.depths.insert(last, place);
    } else if fewer && last > 1 {
        state.depths.remove(last - 1);
    }
}

/// A surfacing layer is one smooth layer, or rows laid side by side.
/// Chosen under Builds as.
fn surfacing_rows(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    if state.surfacing_rows {
        return;
    }
    // one smooth layer: no row width and no overlap are kept or sent
    state.size.w.clear();
    state.overlap.clear();
    let built = state.smooth_edges_built();
    let mut selected = built;
    let options = [tr!("ui.weld.smooth_edges.square"), tr!("ui.weld.smooth_edges.run_out"), tr!("ui.weld.smooth_edges.rounded")];
    render(sink, [Field::segments("smooth_edges", tr!("ui.weld.smooth_edges"), &mut selected, &options, &[])]);
    if selected != built {
        state.smooth_edges = Some(selected);
    }
}

/// A floating groove's own sizes beside its thickness: its width, gap, angle, root face and
/// radius, each box showing what ISO 9692-1:2004 gives the groove while it is empty. The width and
/// the angle set each other.
fn groove_sizes(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    use solidcraft_engine::doc::weld_float::angle_for_width;
    let dims = state.groove_dims();
    // the dimensions are mm; the boxes show the design's unit (item 18)
    let (scale, unit) = (state.unit.1, state.unit.0.clone());
    let shown = |v: Option<f64>| v.map(|v| tidy(v / scale)).unwrap_or_default();
    let (width_label, gap_label, face_label, radius_label) =
        (format!("Width at the top W, {unit}"), format!("Root gap b, {unit}"), format!("Root face c, {unit}"), format!("Root radius R, {unit}"));
    // the width follows the other sizes; what is typed in its own box stands until they change
    let from = format!("{} {:?} {:?}", state.groove, state.float_depth(), state.groove_asked());
    if state.width_from != from {
        state.groove_width = shown(dims.map(|d| d.width));
        state.width_from = from;
    }
    // (a square groove is as wide as its gap, a flare groove as its rounds and its gap leave it)
    let angled = dims.is_none_or(|d| d.angle.is_some());
    let mut typed = false;
    if angled {
        render(sink, [Field::tracked_text("groove_width", &width_label, &mut state.groove_width, "", &mut typed)]);
    }
    if typed
        && let (Some(width), Some(depth)) = (state.mm(&state.groove_width), state.float_depth())
        && let Ok(angle) = angle_for_width(state.groove_name(), depth, &state.groove_asked(), width)
    {
        state.float_angle = tidy(angle);
        state.width_from = format!("{} {:?} {:?}", state.groove, state.float_depth(), state.groove_asked());
    }
    let own = |read: fn(&solidcraft_engine::doc::weld_float::GrooveDims) -> Option<f64>| shown(dims.as_ref().and_then(read));
    let gap = own(|d| Some(d.gap));
    render(sink, [Field::text("root_gap", &gap_label, &mut state.root_gap, &gap)]);
    if angled {
        // a V's, Y's or X's opens both plates; the rest is each plate's own
        let label = if matches!(state.groove_name(), "v" | "y" | "x") { "Opening angle α, °" } else { "Bevel angle β, °" };
        let (angle, face) = (own(|d| d.angle), own(|d| d.root_face));
        render(
            sink,
            [Field::text("float_angle", label, &mut state.float_angle, &angle), Field::text("root_face", &face_label, &mut state.root_face, &face)],
        );
    }
    if matches!(state.groove_name(), "u" | "j" | "uu" | "jj") {
        let radius = own(|d| d.radius);
        render(sink, [Field::text("root_radius", &radius_label, &mut state.root_radius, &radius)]);
    }
    let hint = match state.groove_name() {
        "flare_v" | "flare_bevel" => "The weld lies between rounds t across, flush with their tops. They touch unless a gap is typed.",
        _ => "An empty box takes its value from ISO 9692-1:2004. The symbol carries the gap and the whole opening angle.",
    };
    render(sink, [Field::hint("float_groove", hint)]);
}

/// The section sketch of a weld type.
pub(super) fn figure(weld_type: WeldType) -> SizeFigure {
    match weld_type {
        WeldType::Fillet => SizeFigure::Fillet,
        WeldType::Butt => SizeFigure::Groove,
        WeldType::Edge => SizeFigure::Edge,
        WeldType::Plug => SizeFigure::Plug,
        WeldType::Spot => SizeFigure::Spot,
        WeldType::Seam => SizeFigure::Seam,
        WeldType::Stud => SizeFigure::Stud,
        // (a contact surface weld shows no Size section: never drawn)
        WeldType::Surfacing | WeldType::Interface => SizeFigure::Overlay,
        WeldType::Tack => SizeFigure::Tack,
    }
}

pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut crate::weld_panel::WeldPanelEvent) {
    // its parts give the area: nothing to size
    if state.weld_type == WeldType::Interface {
        return;
    }
    group(host, "size", |sink| {
        match state.weld_type {
            // (a relief filled has no leg or throat of its own, a butt weld's a depth: w611)
            _ if state.fills_relief() && state.weld_type != WeldType::Butt => {}
            WeldType::Fillet => fillet_mode(sink, state),
            WeldType::Butt => {
                penetration(sink, state);
                fillet_on_top(sink, state);
            }
            WeldType::Plug => penetration(sink, state),
            WeldType::Surfacing => surfacing_rows(sink, state),
            WeldType::Edge | WeldType::Spot | WeldType::Seam | WeldType::Stud | WeldType::Tack | WeldType::Interface => {}
        }
        let figure = figure(state.weld_type);
        // one row for each size the weld takes now, in the order the sketch names them
        let letters = state.size_letters();
        let figure_state = crate::weld_figures::from_panel(state);
        let before = (state.weld_type == WeldType::Fillet || state.fillet_on_top()).then(|| equal_size(state).to_owned());
        // (the section sketch names a leg or a width, which a relief filled has not)
        let sketch = (!state.fills_relief()).then_some((figure, figure_state));
        if sketch.is_some() || !letters.is_empty() {
            let empty = stand_ins(state, &letters);
            let (rows, focus) = size_rows(state, &letters, &empty);
            render(
                sink,
                [Field::accessory("size_figure", crate::tool_form::Accessory::WeldSize(SizeSection { sketch, rows, focus, reveal: false }))],
            );
        }
        if let Some(before) = before {
            follow_leg(state, &before);
        }
        // a floating weld (T79): its angle and which side of the sketch it stands on
        if state.floating && state.weld_type.floats() {
            let hint = match state.weld_type {
                WeldType::Fillet => {
                    render(sink, [Field::text("float_angle", "Angle between the legs, °", &mut state.float_angle, "90")]);
                    angle_from(sink, state, event);
                    return;
                }
                WeldType::Butt => {
                    groove_sizes(sink, state);
                    angle_from(sink, state, event);
                    return;
                }
                WeldType::Edge => "A cap over plate edges whose tops are the sketch: type its width w.",
                WeldType::Tack if state.tack_mode == 2 => "Domes standing on the sketch at the points clicked.",
                WeldType::Tack => "Domes laid along the sketch, by pitch or count.",
                _ => "A layer over each contour picked, its holes left out.",
            };
            render(sink, [Field::hint("float_hint", hint)]);
            return;
        }
        if state.fills_relief() {
            let hint = "The weld fills the corner's relief as if it were not cut: its size comes from the bends and the sheet.";
            render(sink, [Field::hint("size_fill", hint)]);
            return;
        }
        // what the sketch and the labels cannot say (English for now)
        match state.weld_type {
            WeldType::Fillet => {
                if state.legs_unequal() {
                    render(sink, [Field::hint("legs_hint", "A leg left empty takes the equal size shown in its box.")]);
                }
                // the size measured once (T355) up to an edge, a face or a corner: a pick box in
                // its own colour; the pick made while it is active is measured and taken out again
                let active = state.size_target_active;
                let help = "Pick the joint, click this box, then pick the edge, face or corner the weld should reach. The size is measured once and does not follow that pick.";
                let pick = solidcraft_ui_intent::form::GeometryPick {
                    label: solidcraft_ui_text::tr_label("Size up to"),
                    prompt: if active { "Pick an edge, face or corner" } else { "Click, then pick what the weld reaches" },
                    help,
                    active,
                    filled: false,
                    available: true,
                    clearable: false,
                    expanded: None,
                    chain: None,
                    listed: None,
                    colour: Some(crate::weld_panel::pick_ink(2)),
                };
                let mut outcome = solidcraft_ui_intent::form::PickOutcome::default();
                render(
                    sink,
                    [Field::accessory("size_up_to", crate::tool_form::Accessory::GeometryPick(&pick, &mut outcome))
                        .target("dialog:action:size_up_to")],
                );
                if outcome.activate {
                    *event = crate::weld_panel::WeldPanelEvent::SizeUpTo;
                }
            }
            WeldType::Butt => {
                depths(sink, state);
                render(
                    sink,
                    [Field::hint("groove_from_parts", "The bead fills the groove as the plates are modelled: bevel the plates to change its shape.")],
                );
            }
            WeldType::Plug => {
                render(sink, [Field::hint("size_hole", tr!("ui.weld.size.hole"))]);
            }
            WeldType::Stud if state.stud_picked && state.stud_places => {
                render(sink, [Field::hint("size_stud", tr!("ui.weld.size.stud_and_places"))]);
            }
            WeldType::Spot if state.projects() => super::projection::rows(sink, state),
            WeldType::Stud if state.stud_picked => {
                render(sink, [Field::hint("size_stud", "The stud's size comes from the stud part picked.")]);
            }
            WeldType::Stud if !state.editing => {
                render(sink, [Field::hint("size_stud", tr!("ui.weld.size.stud_tool"))]);
            }
            WeldType::Stud => {
                render(
                    sink,
                    [Field::hint("size_stud", "Each click on a plate gets the collar of a stud of this diameter; the stud itself is not made.")],
                );
            }
            WeldType::Surfacing if state.surfacing_rows => {
                // what one bead lays with this process and position, from the standard
                let position = (!state.position.trim().is_empty()).then_some(state.position.trim());
                let limits = solidcraft_engine::doc::weld_passes::pass_limits(Some(&state.process), position, false);
                let hint = match limits {
                    Some(l) => format!(
                        "Beads of this width lie side by side, each lapping over the one before. One bead lays up to {:.0} mm high{} ({}).",
                        l.fill,
                        l.width.map(|w| format!(" and {w:.0} mm wide")).unwrap_or_default(),
                        l.table
                    ),
                    None => "Beads of this width lie side by side, each lapping over the one before.".to_owned(),
                };
                render(sink, [Field::hint("rows_hint", &hint)]);
                rows_along(sink, state, event);
            }
            WeldType::Surfacing => {
                render(sink, [Field::hint("rows_hint", "One smooth layer over the faces picked.")]);
            }
            WeldType::Tack => match state.tack_mode {
                0 => {
                    render(sink, [Field::hint("tack_hint", "Spacing: from one tack's start to the next one's.")]);
                }
                1 => {
                    render(sink, [Field::hint("tack_hint", "The tacks are spread evenly along the joint.")]);
                }
                _ => {}
            },
            WeldType::Edge => {
                // (EDGE_MELT)
                let melts = format!("With no width given, the bead takes up to {} {} of each plate's edge.", state.shown(2.0), state.unit.0);
                let hint = if state.mitre_joint {
                    "The bead lies along the mitre's seam. With no width given it is 4 mm wide, a flat one as wide as the thinner wall."
                } else {
                    melts.as_str()
                };
                render(sink, [Field::hint("size_edge", hint)]);
            }
            WeldType::Spot => spot_row(sink, state),
            WeldType::Seam | WeldType::Interface => {}
        }
    });
}

/// A saved row of spots along an edge (#24180 W48): how far in from the edge it lies, and its pitch
/// or its count, whichever it was saved with.
fn spot_row(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let Some(row) = state.spot_row else { return };
    let unit = &state.unit.0;
    let inset = format!("{}, {unit}", tr!("ui.weld.edge_distance"));
    let pitch = format!("{}, {unit}", tr!("ui.weld.pitch"));
    let second = match row {
        SpotRow::Pitch => Field::text("row_pitch", &pitch, &mut state.size.e, ""),
        SpotRow::Count => Field::text("row_count", tr!("ui.weld.count"), &mut state.size.n, ""),
    };
    render(sink, [Field::text("row_inset", &inset, &mut state.size.o, ""), second]);
}
