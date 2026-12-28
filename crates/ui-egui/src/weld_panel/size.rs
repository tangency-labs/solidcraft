//! The Size section: the sketch on top, then one labelled row per size the weld takes now.
use super::*;
use crate::tool_form::Field;

use solidcraft_ui_intent::form::weld::{SizeRow, SizeSection};

fn equal_leg(source: &str, by_leg: bool) -> Option<f64> {
    let source = crate::ui_kit::parse_number(source).filter(|v| *v > 0.0)?;
    let value = if by_leg { source / std::f64::consts::SQRT_2 } else { source * std::f64::consts::SQRT_2 };
    value.is_finite().then_some(value)
}

#[allow(dead_code)]
pub(in crate::weld_panel) fn leg_hint(state: &WeldPanelState) -> Option<String> {
    let (source, letter) = if state.size_by_leg { (&state.size.z, tr!("ui.weld.dim.a")) } else { (&state.size.a, tr!("ui.weld.dim.z")) };
    let value = equal_leg(source, state.size_by_leg)?;
    Some(tr!("ui.weld.size.equal_leg", letter = letter, value = &format!("{value:.3}")))
}

/// A number as size text: three decimals at most, no trailing zeros.
fn tidy(value: f64) -> String {
    let text = format!("{value:.3}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
}

/// The equal leg the fillet has from its a or z box: what an unequal leg left empty falls back to.
fn kept_leg(state: &WeldPanelState) -> Option<f64> {
    let typed = crate::ui_kit::parse_number(if state.size_by_leg { &state.size.z } else { &state.size.a }).filter(|v| *v > 0.0)?;
    Some(if state.size_by_leg { typed } else { typed * std::f64::consts::SQRT_2 })
}

/// The equal leg as the text an empty unequal-leg box shows; empty when the fillet has none.
pub(super) fn kept_leg_text(state: &WeldPanelState) -> String {
    kept_leg(state).map(tidy).unwrap_or_default()
}

/// The text of the a or z box, whichever sizes the fillet now.
pub(super) fn equal_size(state: &WeldPanelState) -> &str {
    if state.size_by_leg { &state.size.z } else { &state.size.a }
}

/// A and z describe the same equal-leg fillet: after an edit of the one shown, the other
/// follows. `before` is the shown one's text before the rows were drawn, so merely opening a
/// design or selecting a dimension preserves its authored text.
pub(super) fn follow_leg(state: &mut WeldPanelState, before: &str) {
    let by_leg = state.size_by_leg;
    let values = &mut state.size;
    let (source, other) = if by_leg { (&values.z, &mut values.a) } else { (&values.a, &mut values.z) };
    if source.as_str() != before
        && let Some(value) = equal_leg(source, by_leg)
    {
        *other = value.to_string();
    }
}

/// What a size is, in words; the row's label ends with its letter. English for now (the text
/// moves to the message catalogs before the weld tool ships).
fn words(weld_type: WeldType, face: Face, letter: &str) -> &'static str {
    match (weld_type, letter) {
        (_, "a") => tr!("ui.weld_label.throat"),
        (_, "z") => tr!("ui.weld_label.leg"),
        (_, "z1") => tr!("ui.weld_label.leg_first_part"),
        (_, "z2") => tr!("ui.weld_label.leg_second_part"),
        (_, "h") if face == Face::Concave => tr!("ui.weld_label.face_depth"),
        (_, "h") => tr!("ui.weld_label.face_height"),
        (WeldType::Fillet, "s") => tr!("ui.weld_label.throat_with_penetration"),
        (WeldType::Seam, "s") => tr!("ui.weld_label.depth_into_web"),
        (_, "s") => tr!("ui.depth"),
        (_, "d") => tr!("ui.diameter"),
        // a surfacing job's own words: each bead's width, how far it laps the one before, and
        // the height of a layer of beads
        (WeldType::Surfacing, "w") => tr!("ui.weld_label.bead_width"),
        (WeldType::Surfacing, "n") => tr!("ui.weld_label.layers_multiple_passes"),
        // a touching mitre's toes, w apart across the mitre (B18)
        (WeldType::Butt, "w") => tr!("ui.weld_label.toe_width"),
        (_, "w") => tr!("ui.width"),
        (WeldType::Surfacing, "o") => tr!("ui.weld_label.bead_overlap"),
        (_, "o") => tr!("ui.weld_label.toe_overlap"),
        (WeldType::Surfacing, "t") => tr!("ui.weld_label.layer_height"),
        // (a flare groove's rounds are as far across)
        (WeldType::Butt, "t") => tr!("ui.weld_label.plate_thickness"),
        (_, "t") => tr!("ui.weld_label.layer_thickness"),
        (_, "l") => tr!("ui.weld_label.tack_length"),
        (_, "e") => tr!("ui.spacing"),
        (_, "n") => tr!("ui.weld_label.number"),
        _ => "",
    }
}

/// What an empty box stands for: the value the weld is built with when nothing is typed.
fn placeholder<'a>(weld_type: WeldType, letter: &str, leg: &'a str) -> &'a str {
    match (weld_type, letter) {
        (WeldType::Fillet, "z1" | "z2") | (WeldType::Butt, "t") => leg,
        (WeldType::Fillet | WeldType::Butt, "h") => "1",
        (WeldType::Butt, "s") => "3",
        (WeldType::Butt, "o") => "2",
        (WeldType::Butt, "w") => "4",
        (WeldType::Surfacing, "w") => "6",
        (WeldType::Surfacing, "n") => "1",
        (WeldType::Edge, "w") => "both edges",
        (WeldType::Surfacing, "o") => "half a row",
        _ => "",
    }
}

/// One labelled row for each of `letters`, in that order, over the panel's own size boxes, and
/// the panel's request for the keyboard. `leg` is what an empty unequal-leg box shows.
pub(super) fn size_rows<'a>(
    state: &'a mut WeldPanelState,
    letters: &[&'static str],
    leg: &'a str,
) -> (Vec<SizeRow<'a>>, &'a mut Option<&'static str>) {
    let (weld_type, face) = (state.weld_type, state.face);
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
    let mut rows = Vec::new();
    for letter in letters.iter().copied() {
        if let Some(value) = boxes.iter_mut().find(|slot| slot.0 == letter).and_then(|slot| slot.1.take()) {
            rows.push(SizeRow {
                name: letter,
                label: words(weld_type, face, letter),
                letter: Some(letter),
                value,
                placeholder: match placeholder(weld_type, letter, leg) {
                    "both edges" => tr!("ui.weld_label.both_edges"),
                    "half a row" => tr!("ui.weld_label.half_a_row"),
                    other => other,
                },
                unit: if letter == "n" { tr!("ui.weld.unit.count") } else { unit },
                hint: (weld_type == WeldType::Spot && letter == "d").then_some("ui.weld.size.proposed"),
            });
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
            tr!("ui.weld_label.sized_by"),
            &mut selected,
            &[tr!("ui.weld_label.throat_a"), tr!("ui.weld_label.leg_z"), tr!("ui.weld_label.unequal_legs")],
            &["weld:size_mode:throat", "weld:size_mode:leg", "weld:size_mode:legs"],
        )],
    );
    if selected == current {
        return;
    }
    if selected == 2 {
        state.unequal_legs = true;
        // start from the equal fillet the panel had
        if let Some(leg) = kept_leg(state) {
            let text = tidy(leg);
            for value in [&mut state.size.z1, &mut state.size.z2] {
                if value.trim().is_empty() {
                    *value = text.clone();
                }
            }
        }
    } else {
        state.unequal_legs = false;
        state.size_by_leg = selected == 1;
        state.size.z1.clear();
        state.size.z2.clear();
    }
}

/// A groove weld goes through the plates, or to a depth.
fn penetration(sink: &mut FieldsSink<'_>, state: &mut WeldPanelState) {
    let mut selected = usize::from(state.partial_penetration);
    let options = [tr!("ui.weld.penetration.full"), tr!("ui.weld.penetration.partial")];
    render(sink, [Field::segments("penetration", tr!("ui.weld_label.penetration"), &mut selected, &options, &[])]);
    state.partial_penetration = selected == 1;
}

/// A surfacing layer is one smooth layer, or rows laid side by side.
/// Chosen under Builds as.
fn surfacing_rows(state: &mut WeldPanelState) {
    if !state.surfacing_rows {
        // one smooth layer: no row width and no overlap are kept or sent
        state.size.w.clear();
        state.overlap.clear();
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
    let (width_label, gap_label, face_label, radius_label) = (
        solidcraft_ui_text::format("ui.weld_label.groove_width", &[("unit", &unit)]),
        solidcraft_ui_text::format("ui.weld_label.groove_gap", &[("unit", &unit)]),
        solidcraft_ui_text::format("ui.weld_label.groove_face", &[("unit", &unit)]),
        solidcraft_ui_text::format("ui.weld_label.groove_radius", &[("unit", &unit)]),
    );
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
        let label =
            if matches!(state.groove_name(), "v" | "y" | "x") { tr!("ui.weld_label.opening_angle") } else { tr!("ui.weld_label.bevel_angle") };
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
        "flare_v" | "flare_bevel" => tr!("ui.weld_label.rounds_groove_hint"),
        _ => tr!("ui.weld_label.empty_box_iso_hint"),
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
        WeldType::Surfacing => SizeFigure::Overlay,
        WeldType::Tack => SizeFigure::Tack,
    }
}

pub(super) fn show(host: &mut impl ToolBody, state: &mut WeldPanelState, event: &mut crate::weld_panel::WeldPanelEvent) {
    group(host, "size", |sink| {
        match state.weld_type {
            WeldType::Fillet => fillet_mode(sink, state),
            WeldType::Butt => penetration(sink, state),
            WeldType::Surfacing => surfacing_rows(state),
            WeldType::Edge | WeldType::Plug | WeldType::Spot | WeldType::Seam | WeldType::Stud | WeldType::Tack => {}
        }
        let figure = figure(state.weld_type);
        // one row for each size the weld takes now, in the order the sketch names them
        let letters = state.size_letters();
        let figure_state = crate::weld_figures::from_panel(state);
        // what an empty leg box, or a floating groove's empty thickness box, stands for
        let leg = match state.weld_type {
            WeldType::Butt => tidy(solidcraft_engine::doc::weld_float::basic_depth(state.groove_name())),
            _ => kept_leg_text(state),
        };
        let before = (state.weld_type == WeldType::Fillet).then(|| equal_size(state).to_owned());
        {
            let (rows, focus) = size_rows(state, &letters, &leg);
            render(
                sink,
                [Field::accessory(
                    "size_figure",
                    crate::tool_form::Accessory::WeldSize(SizeSection { sketch: Some((figure, figure_state)), rows, focus, reveal: false }),
                )],
            );
        }
        if let Some(before) = before {
            follow_leg(state, &before);
        }
        // a floating weld (T79): its angle and which side of the sketch it stands on
        if state.floating && state.weld_type.floats() {
            let hint = match state.weld_type {
                WeldType::Fillet => {
                    render(sink, [Field::text("float_angle", tr!("ui.weld_label.angle_between_legs"), &mut state.float_angle, "90")]);
                    return;
                }
                WeldType::Butt => {
                    groove_sizes(sink, state);
                    return;
                }
                WeldType::Edge => tr!("ui.weld_label.edge_cap_sketch_hint"),
                WeldType::Tack => tr!("ui.weld_label.tack_domes_hint"),
                _ => tr!("ui.weld_label.surfacing_contour_hint"),
            };
            render(sink, [Field::hint("float_hint", hint)]);
            return;
        }
        // what the sketch and the labels cannot say (English for now)
        match state.weld_type {
            WeldType::Fillet => {
                if state.legs_unequal() {
                    render(sink, [Field::hint("legs_hint", tr!("ui.weld_label.unequal_leg_hint"))]);
                }
                // the size measured once (T355) up to an edge, a face or a corner: a pick box in
                // its own colour; the pick made while it is active is measured and taken out again
                let active = state.size_target_active;
                let help = tr!("ui.weld_label.size_up_to_hint");
                let pick = solidcraft_ui_intent::form::GeometryPick {
                    label: tr!("ui.weld_label.size_up_to"),
                    prompt: if active { tr!("ui.weld_label.pick_edge_face_corner") } else { tr!("ui.weld_label.pick_what_weld_reaches") },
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
                render(sink, [Field::hint("groove_from_parts", tr!("ui.weld_label.groove_from_parts"))]);
            }
            WeldType::Plug => {
                render(sink, [Field::hint("size_hole", tr!("ui.weld.size.hole"))]);
            }
            WeldType::Stud if state.stud_picked => {
                render(sink, [Field::hint("size_stud", tr!("ui.weld_label.stud_size_from_part"))]);
            }
            WeldType::Stud => {
                render(sink, [Field::hint("size_stud", tr!("ui.weld_label.stud_no_part"))]);
            }
            WeldType::Surfacing if state.surfacing_rows => {
                // what one bead lays with this process and position, from the standard
                let position = (!state.position.trim().is_empty()).then_some(state.position.trim());
                let limits = solidcraft_engine::doc::weld_passes::pass_limits(Some(&state.process), position, false);
                let hint = match limits {
                    Some(l) => solidcraft_ui_text::format(
                        "ui.weld_label.rows_with_height",
                        &[
                            ("fill", &format!("{:.0}", l.fill)),
                            (
                                "width",
                                &l.width
                                    .map(|w| solidcraft_ui_text::format("ui.weld_label.rows_width_suffix", &[("w", &format!("{:.0}", w))]))
                                    .unwrap_or_default(),
                            ),
                            ("table", l.table),
                        ],
                    ),
                    None => tr!("ui.weld_label.beads_same_width").to_owned(),
                };
                render(sink, [Field::hint("rows_hint", &hint)]);
            }
            WeldType::Surfacing => {
                render(sink, [Field::hint("rows_hint", tr!("ui.weld_label.smooth_layer_hint"))]);
            }
            WeldType::Tack => match state.tack_mode {
                0 => {
                    render(sink, [Field::hint("tack_hint", tr!("ui.weld_label.tack_pitch_hint"))]);
                }
                1 => {
                    render(sink, [Field::hint("tack_hint", tr!("ui.weld_label.tack_spread_hint"))]);
                }
                _ => {}
            },
            WeldType::Edge => {
                render(sink, [Field::hint("size_edge", tr!("ui.weld_label.edge_bead_width_hint"))]);
            }
            WeldType::Spot => spot_row(sink, state),
            WeldType::Seam => {}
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
