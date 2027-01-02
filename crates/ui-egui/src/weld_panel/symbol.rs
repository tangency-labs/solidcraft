//! Live symbol shared by the panel and saved graphic, using its chosen convention (default ISO A).
use super::*;
use egui::{FontId, vec2};
use solidcraft_feature_weld::symbol_drawing as weld;
use solidcraft_feature_weld::symbol_standard::Layout;
use solidcraft_feature_weld::weld_symbol_by_hand::SymbolByHand;

/// The weld's settings as the symbol needs them. With `sized` off the sizes are left out (a
/// placeholder where one is required), for the symbol's bare shape while a size box holds no
/// number.
fn settings(state: &WeldPanelState, sized: bool) -> weld::Result<solidcraft_engine::doc::weld::WeldSettings> {
    use solidcraft_engine::doc::weld::{ROOTS, WeldPath, WeldSettings, WeldSpans};
    let typ = state.weld_type.info().label.strip_prefix("ui.weld.type.").ok_or(weld::Invalid("unknown panel type"))?;
    // the settings' sizes are mm; the boxes are in the panel's unit (item 18)
    let number = |text: &str, what: &'static str| state.mm(text).ok_or(weld::Invalid(what));
    let mut size = std::collections::BTreeMap::new();
    if !sized {
        if state.weld_type == WeldType::Fillet {
            size.insert(if state.size_by_leg { "z" } else { "a" }.into(), 1.0);
        }
    } else {
        match state.weld_type {
            WeldType::Fillet => {
                let unequal = state.legs_unequal();
                for (key, value) in [("z1", &state.size.z1), ("z2", &state.size.z2)] {
                    if unequal && !value.trim().is_empty() {
                        size.insert(key.into(), number(value, "leg is not a number")?);
                    }
                }
                // two legs given need no equal size; a leg left empty takes it
                let (key, value) = if state.size_by_leg { ("z", &state.size.z) } else { ("a", &state.size.a) };
                if size.len() < 2 || !value.trim().is_empty() {
                    size.insert(key.into(), number(value, "size is not a number")?);
                }
                if !state.size.s.trim().is_empty() {
                    size.insert("s".into(), number(&state.size.s, "penetration is not a number")?);
                }
            }
            WeldType::Butt => {
                if state.partial_penetration {
                    size.insert("s".into(), number(state.depth_text(), "penetration is not a number")?);
                }
            }
            // a hole not filled full: its depth of filling, an empty box the basic one it is built with
            WeldType::Plug => {
                if state.partial_penetration {
                    size.insert("s".into(), state.mm(&state.size.s).unwrap_or(3.0));
                }
            }
            // the one size these carry on the symbol; an empty box leaves it off
            WeldType::Spot | WeldType::Stud | WeldType::Seam | WeldType::Edge | WeldType::Surfacing => {
                let (key, value) = match state.weld_type {
                    WeldType::Spot | WeldType::Stud => ("d", &state.size.d),
                    WeldType::Surfacing => ("t", &state.size.t),
                    WeldType::Edge => ("s", &state.size.s),
                    _ => ("w", &state.size.w),
                };
                // (a stud picked by its own part: that part's, told with its bead; the box is hidden)
                let of_part = state.weld_type == WeldType::Stud && state.stud_picked;
                if let Some(value) = state.mm(value).filter(|_| !of_part) {
                    size.insert(key.into(), value);
                }
            }
            WeldType::Interface => {}
            // a tack's lengths go in its tail (`WeldSettings::symbol`), as its mode saves them
            WeldType::Tack => {
                let second = match state.tack_mode {
                    1 => Some(("n", &state.size.n)),
                    2 => None,
                    _ => Some(("e", &state.size.e)),
                };
                for (key, value) in std::iter::once(("l", &state.size.l)).chain(second) {
                    // a count stays a count
                    if let Some(value) = if key == "n" { crate::ui_kit::parse_number(value) } else { state.mm(value) } {
                        size.insert(key.into(), value);
                    }
                }
            }
        }
    }
    let spans = if state.spans && sized {
        state.span_count_value().zip(state.mm(&state.span_length)).zip(state.span_pitch_value()).map(|((count, length_mm), pitch_mm)| WeldSpans {
            count,
            length_mm,
            pitch_mm,
        })
    } else {
        None
    };
    let kept = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_owned());
    // the other side's own weld, its symbol and sizes its own
    let both_sides = state.both_sides && state.takes_sides();
    let other_side = match state.other.as_deref().filter(|_| both_sides) {
        Some(other) => {
            let own = settings(other, sized)?;
            // (its lengths where they are not the arrow side's, as they are sent)
            let lengths = (other.extent_built() && own.spans != spans).then(|| own.spans.clone());
            Some(solidcraft_engine::doc::weld::WeldOtherSide { spans: lengths, ..solidcraft_engine::doc::weld::WeldOtherSide::of(&own) })
        }
        None => None,
    };
    // the spots where they are, for a row labelled once (`WeldSettings::spot_row`)
    let spot_picks: Vec<solidcraft_engine::doc::weld::WeldPick> = if state.weld_type == WeldType::Spot {
        state.spot_points.iter().filter_map(|p| serde_json::from_value(serde_json::json!({ "point": p })).ok()).collect()
    } else {
        Vec::new()
    };
    let picks = if spot_picks.is_empty() { Default::default() } else { std::iter::once(("point".to_owned(), spot_picks)).collect() };
    // on a sketch: a path of some kind is all the symbol reads of it, and a groove's thickness and
    // preparation are the panel's own (no plates show them)
    let floating = state.floating && state.weld_type.floats();
    let asked = if floating && state.weld_type == WeldType::Butt { state.groove_asked() } else { Default::default() };
    if floating
        && state.weld_type == WeldType::Butt
        && !state.partial_penetration
        && let Some(t) = state.float_depth()
    {
        size.insert("t".into(), t);
    }
    Ok(WeldSettings {
        other_side,
        picks,
        spots_grouped: state.spots_grouped,
        symbol_standard: state.symbol_standard.clone(),
        weld_type: typ.into(),
        size,
        size_by_leg: state.size_by_leg,
        groove: state.groove_name().into(),
        path: floating.then(|| WeldPath { sketch: 0, curves: vec!["path".into()], contours: Vec::new() }),
        root_gap: asked.gap,
        angle: asked.angle,
        root_face: asked.root_face,
        root_radius: asked.radius,
        tack_mode: ["pitch", "count", "points"].get(state.tack_mode).copied().unwrap_or("pitch").into(),
        root: ROOTS.get(state.root).copied().unwrap_or("as_welded").into(),
        back_run_after: state.back_run_after == 1,
        root_height: state.mm(&state.root_height).filter(|h| *h > 0.0),
        root_insert: state.root_insert().map(str::to_owned),
        root_insert_note: kept(&state.root_insert_note).filter(|_| state.root_insert().is_some()),
        penetration: if state.partial_penetration && sized { "partial" } else { "full" }.into(),
        face: face_name(state.face).into(),
        blend_toes: state.blend_toes && state.blends(),
        // halves of different shapes show no contour (W23)
        different_halves: state.different_halves,
        face2: Some(face_name(state.face2).into()),
        side: if on_other_side(state) { "other" } else { "arrow" }.into(),
        spans,
        // (that there are several depths goes in the tail)
        depths: state
            .depths
            .iter()
            .filter(|_| state.depths_shown())
            .filter_map(|[at, depth]| {
                // (an empty place is the weld's start, as it is sent)
                let at = if at.trim().is_empty() { Some(0.0) } else { state.mm(at) };
                Some(solidcraft_engine::doc::weld::DepthAt { at: at?, depth: state.mm(depth)? })
            })
            .collect(),
        // a From/To short of the whole path: it takes the all-around circle off
        extent: state
            .mm(&state.extent_length)
            .filter(|_| state.extent && state.extent_built() && state.path_length.is_none_or(|path| state.covered_length(path) < path - 1e-9))
            .map(|length| [state.extent_from(), length]),
        staggered: state.staggered_shown() && state.staggered,
        both_sides,
        all_around: state.all_around,
        field_weld: state.field_weld,
        three_sides: state.three_sides && along_a_joint(state),
        // the tail: everything the weld says about how it is made
        process: kept(&state.process),
        quality: kept(&state.quality),
        position: kept(&state.position),
        filler: kept(&state.filler),
        wps: kept(&state.wps),
        tail_text: kept(&state.tail_text),
        joint_standard: kept(&state.joint_standard),
        weld_code: kept(&state.weld_code),
        finishing: finishing(state).map(str::to_owned),
        projection: state.projection_form(),
        ..Default::default()
    })
}

pub(crate) fn record(state: &WeldPanelState) -> weld::Result<weld::Weld> {
    let mut record = settings(state, true)?.symbol()?;
    record.keep_groove_depths(state.groove_depths);
    // a seam read as a stake weld from the parts: its own symbol, sized at the faying surface
    Ok(if state.stake { record.as_stake(state.stake_size, state.unit.1) } else { record })
}

/// [`record`] as it is drawn: with the size and the lengths the preview was built with, where they
/// are not the ones asked, which the boxes keep (AlexanderMech, 22 Dec); a hole filled shut has no plug's sign (W135). The symbol saved stays
/// the plug's, so the sign is back once a part lies under the hole.
/// What is set on the symbol alone is on it.
pub(crate) fn drawn(state: &WeldPanelState) -> weld::Result<weld::Weld> {
    let convention = convention(state)?;
    let by_hand = state.by_hand.in_corners(convention, || corners(state), state.unit.1);
    as_built(state).map(|built| {
        let mut shown = by_hand.on_in(&built, convention).0;
        shown.keep_groove_depths(state.groove_depths);
        shown
    })
}

/// Whether the spots that are there lie evenly in a row, which one symbol can say (`WeldSettings::spot_row`).
pub(super) fn spots_in_a_row(state: &WeldPanelState) -> bool {
    settings(state, false).is_ok_and(|weld| weld.as_built(&state.built, state.unit.1).spot_row().is_some())
}

/// Whether the studs or round plugs of the weld built lie evenly in a row, which one symbol can say.
pub(super) fn laid_in_a_row(state: &WeldPanelState) -> bool {
    use solidcraft_engine::doc::weld_build::WeldNotice as Told;
    matches!(state.weld_type, WeldType::Stud | WeldType::Plug) && state.built.iter().any(|n| matches!(n, Told::EvenRow { .. }))
}

/// How many times its throat a fillet's legs are, on the arrow side and on the other.
fn corners(state: &WeldPanelState) -> [Option<f64>; 2] {
    let other = if state.both_sides { state.other_leg_per_throat } else { state.leg_per_throat };
    [Some(state.leg_per_throat), Some(other)]
}

/// Where the symbol says something else than the weld previewed, by what is set on it alone
/// (`WeldSettings::symbol_told`), for the user; or that it has none, its standard not being known here.
pub(crate) fn told(state: &WeldPanelState) -> Option<String> {
    if let Some(name) = solidcraft_feature_weld::weld_standard_unknown::shown(&state.symbol_standard) {
        return Some(tr!("ui.weld.notice.standard_unknown", name = &name));
    }
    if state.by_hand.is_empty() {
        return None;
    }
    let mut settings = settings(state, true).ok()?;
    settings.symbol_by_hand = Some(state.by_hand.clone());
    let settings = settings.by_hand_in_corners(|| corners(state), state.unit.1);
    settings.symbol_told(&as_built(state).ok()?, state.unit.1).map(|what| tr!("ui.weld.notice.symbol_only", what = &what))
}

/// How the standard chosen puts a weld on paper: signs, for one that is not known.
pub(crate) fn layout(state: &WeldPanelState) -> Layout {
    convention(state).map_or(Layout::Signs, |convention| convention.standard().layout)
}

/// `shown`, this weld's symbol as its standard shows it, with what the standard writes of its own
/// (`WeldSettings::written`).
pub(crate) fn written(state: &WeldPanelState, shown: weld::Weld) -> weld::Result<weld::Weld> {
    if !layout(state).writes_text() {
        return Ok(shown);
    }
    let settings = solidcraft_engine::doc::weld::WeldSettings { symbol_by_hand: Some(state.by_hand.clone()), ..settings(state, true)? };
    settings.written(shown, &state.built, state.unit.1)
}

/// What is set on the symbol alone, as it is sent: nothing for a side that has no sign any more.
pub(crate) fn by_hand_sent(state: &WeldPanelState) -> SymbolByHand {
    let mut set = state.by_hand.clone();
    if let Ok(own) = record(state) {
        for (side, own) in [(&mut set.arrow_side, &own.arrow_side), (&mut set.other_side, &own.other_side)] {
            if own.is_none() && !matches!(side.sign, Some(Some(_))) {
                *side = Default::default();
            }
        }
    }
    set
}

/// Refuses a box of the values set on the symbol alone that cannot be read.
pub(crate) fn by_hand_read(state: &WeldPanelState) -> Result<(), String> {
    match state.by_hand_drafts.values().find(|(_, read)| !read) {
        Some((text, _)) => Err(tr!("ui.weld.symbol_only.unread", text = text)),
        None => Ok(()),
    }
}

/// The symbol as the weld previewed is built, before what is set on the symbol alone.
pub(crate) fn as_built(state: &WeldPanelState) -> weld::Result<weld::Weld> {
    let settings = settings(state, true)?;
    // (refused in the symbol's own words)
    settings.symbol()?;
    let mut built = settings.symbol_as_built(None, &state.built, state.unit.1).ok_or(weld::Invalid("no symbol for this weld"))?;
    built.keep_groove_depths(state.groove_depths);
    let built = settings.symbol_in_corners(built, || corners(state), state.unit.1);
    let built = if state.stake { built.as_stake(state.stake_size, state.unit.1) } else { built };
    let built = built.with_hole(state.plug_hole, state.unit.1);
    Ok(if state.hole_shut { built.as_hole_shut() } else { built })
}

/// A face's saved name.
pub(crate) fn face_name(face: Face) -> &'static str {
    match face {
        Face::Standard => "standard",
        Face::Flat => "flat",
        Face::Convex => "convex",
        Face::Concave => "concave",
    }
}
/// Manufacturing side. A weld on both sides is kept as the arrow side with `both_sides`.
fn on_other_side(state: &WeldPanelState) -> bool {
    state.side == 1 && !state.both_sides
}

/// The symbol's shape alone (no size, contour or length), drawn while a size box holds no number.
fn basic(state: &WeldPanelState) -> Option<weld::Weld> {
    if layout(state).writes_text() {
        // (a text with its sizes left out says something else)
        return None;
    }
    let mut record = settings(state, false).ok()?.symbol().ok()?;
    if state.stake {
        record = record.as_stake(None, state.unit.1);
    }
    for side in [&mut record.arrow_side, &mut record.other_side].into_iter().flatten() {
        side.size = None;
        side.length_mm = None;
        side.intermittent = None;
        side.contour = None;
    }
    Some(record)
}

fn format_number(value: f64) -> weld::Result<(String, f64)> {
    use solidcraft_engine::doc::display_units::{NumberFormat, format_number};
    let shown = format_number(value, 6, &NumberFormat { trailing_zeros: false, ..Default::default() })
        .map_err(|_| weld::Invalid("invalid preview dimension"))?;
    Ok((shown.text, shown.value))
}

/// What the panel's symbol is drawn in.
pub(crate) fn convention(state: &WeldPanelState) -> weld::Result<weld::Convention> {
    use solidcraft_engine::doc::weld::ROOTS;
    let (root, three_sides) = (ROOTS.get(state.root).copied().unwrap_or_default(), state.three_sides && !state.all_around && along_a_joint(state));
    weld::Convention::named(&state.symbol_standard).map(|convention| convention.of_weld(root, three_sides))
}

/// A weld type that can run round sides of a part.
pub(crate) fn along_a_joint(state: &WeldPanelState) -> bool {
    matches!(state.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge)
}

/// Whether "On three sides" is offered: where the standard has a sign for it, on a weld that can and that does not go
/// all round; and where it is on, to take it off (the notices say what it does not do).
pub(super) fn three_sides_offered(state: &WeldPanelState) -> bool {
    let has_sign = convention(state).is_ok_and(|convention| convention.standard().rules.drawn.three_sides.is_some());
    along_a_joint(state) && ((has_sign && !state.all_around) || state.three_sides)
}

/// The standards as the lists offer them, in the order of `SYMBOL_STANDARDS`: their names, and their
/// targets in the panel.
pub(crate) fn standards() -> (Vec<&'static str>, Vec<&'static str>) {
    let offered = |convention: weld::Convention| match convention {
        weld::Convention::Iso2553_2019A { .. } => (tr!("ui.weld.standard.iso_a"), "weld:symbol:standard:iso_a"),
        weld::Convention::Gost2_312_72 { .. } => (tr!("ui.weld.standard.gost_2_312"), "weld:symbol:standard:gost"),
        weld::Convention::Iso2553_2019B => (tr!("ui.weld.standard.iso_b"), "weld:symbol:standard:iso_b"),
        weld::Convention::AwsA2_4_2020 => (tr!("ui.weld.standard.aws"), "weld:symbol:standard:aws"),
        weld::Convention::JisZ3021_2016 => (tr!("ui.weld.standard.jis_z_3021"), "weld:symbol:standard:jis"),
        weld::Convention::GbT324_2008 { .. } => (tr!("ui.weld.standard.gb_t_324"), "weld:symbol:standard:gb"),
    };
    solidcraft_feature_weld::symbol_standard::STANDARDS.iter().map(|standard| offered(standard.convention)).unzip()
}

/// The sign of what lies in the root (`WeldSettings::root_sign`).
pub(crate) fn root_sign(state: &WeldPanelState) -> Option<weld::RootSign> {
    state.root_insert().map(|insert| if insert == "spacer" { weld::RootSign::Spacer } else { weld::RootSign::Insert })
}

/// How the weld's face is finished after welding, by its saved name; none on a type that takes no contour.
pub(crate) fn finishing(state: &WeldPanelState) -> Option<&str> {
    let faced = matches!(state.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Plug);
    Some(state.finishing.as_str()).filter(|method| faced && !method.is_empty())
}

/// The methods of finishing the symbol shows, each with its letter, which is empty where the standard shows only that
/// there is one: none while they show on no side ([`solidcraft_feature_weld::symbol_standard::Standard::shows_finishing`]).
pub(crate) fn finishings(state: &WeldPanelState) -> &'static [(&'static str, &'static str)] {
    let Ok(convention) = convention(state) else { return &[] };
    let standard = convention.standard();
    let shows = |symbol: weld::Weld| [symbol.arrow_side, symbol.other_side].into_iter().flatten().any(|side| standard.shows_finishing(&side));
    if settings(state, false).and_then(|s| s.symbol()).is_ok_and(shows) { standard.rules.finishing } else { &[] }
}

/// What the symbol's standard has no sign for of the weld previewed, or asks beside it
/// (`WeldSettings::standard_told`), for the user.
pub(crate) fn standard_told(state: &WeldPanelState) -> Vec<String> {
    let Some(settings) = settings(state, true).ok().filter(|s| s.standard_tells()) else { return Vec::new() };
    let Ok(symbol) = drawn(state) else { return Vec::new() };
    settings.standard_told(&symbol, state.unit.1).iter().map(|what| tr!("ui.weld.notice.standard", what = what)).collect()
}

/// Whether the tail's items stand below one another (W550): as set on this weld, else as the design has it.
pub(crate) fn tail_lines(state: &WeldPanelState) -> bool {
    state.symbol_look.tail_lines.unwrap_or(state.design_tail_lines)
}

/// Sets [`tail_lines`]; as the design has it, nothing is saved on the weld.
pub(super) fn set_tail_lines(state: &mut WeldPanelState, on: bool) {
    state.symbol_look.tail_lines = (on != state.design_tail_lines).then_some(on);
}

/// Whether the arrow line on the model has a bend (W79): as set on this weld, else as the design has it.
pub(crate) fn jogged(state: &WeldPanelState) -> bool {
    state.symbol_look.jogged.or(state.design_look.jogged) == Some(true)
}

/// Sets [`jogged`]; as the design has it, nothing is saved on the weld.
pub(super) fn set_jogged(state: &mut WeldPanelState, on: bool) {
    let design = state.design_look.jogged == Some(true);
    state.symbol_look.jogged = (on != design).then_some(on);
}

/// Whether this weld's arrow line may have a bend: on a groove it points at the plate cut alone in a butt joint
/// (ISO 2553:2019 4.6.3), so not where either or both are cut, nor on a T.
pub(super) fn may_jog(state: &WeldPanelState) -> bool {
    state.weld_type != WeldType::Butt || !state.t_one_face && matches!(state.groove_name(), "bevel" | "hy" | "j" | "k" | "jj")
}

/// The items of the tail of `record`, this weld's symbol (`WeldSettings::tail_items`).
pub(crate) fn tail_items(state: &WeldPanelState, record: &weld::Weld) -> Vec<String> {
    let tail = record.tail.as_deref().zip(settings(state, false).ok());
    tail.map(|(tail, settings)| settings.tail_items(tail)).unwrap_or_default()
}

/// Whether the symbol's tail has two items or more, for a choice of how they stand: the bare symbol's while a size
/// box holds no number, so the choice does not come and go as a size is typed.
pub(super) fn tail_has_items(state: &WeldPanelState) -> bool {
    drawn(state).ok().or_else(|| basic(state)).is_some_and(|record| tail_items(state, &record).len() > 1)
}

/// The symbol with its lettering as high as the panel's text (the tests' check of its labels).
#[cfg(test)]
pub(super) fn drawing(ui: &Ui, record: &weld::Weld, state: &WeldPanelState, t: &Tokens) -> weld::Result<weld::Drawing> {
    drawing_at(ui, record, state, t, f64::from(t.font_body))
}

/// The symbol with its lettering `h` high, in the units it is then painted in. Painted at one
/// unit a pixel the text and the lines are laid out at their real size and stay sharp.
fn drawing_at(ui: &Ui, record: &weld::Weld, state: &WeldPanelState, t: &Tokens, h: f64) -> weld::Result<weld::Drawing> {
    let width = (h / 9.0).max(1.25).min(h / 4.0);
    let convention = convention(state)?;
    let tail = if tail_lines(state) { tail_items(state, record) } else { Vec::new() };
    let (shown, style) = (written(state, record.shown(convention, state.unit.1))?, weld::Style { height_mm: h, width_mm: width });
    let lines = shown.operations(convention, state.back_run_after == 1);
    // (the arrow below comes up to the elbow from the left)
    let away = cad_values::Vec2::new(1.0, 1.0);
    let measure =
        |text: &str, height: f64| f64::from(ui.painter().layout_no_wrap(text.into(), FontId::proportional(height as f32), t.form_ink).size().x);
    let mut drawing = match &lines[..] {
        [line] => line.draw_with_root(root_sign(state), convention, style, &tail, format_number, measure)?,
        lines => weld::draw_operations(lines, convention, style, &tail, away, format_number, measure)?,
    };
    drawing.finish(finishing(state), |text, height| {
        f64::from(ui.painter().layout_no_wrap(text.into(), FontId::proportional(height as f32), t.form_ink).size().x)
    })?;
    add_arrow(&mut drawing, h, width * convention.standard().rules.drawn.line_width);
    Ok(drawing)
}

/// The arrow leader at the left end of the reference line, pointing down-left at the joint.
fn add_arrow(drawing: &mut weld::Drawing, h: f64, width: f64) {
    use cad_values::{Loop2, Region2, Seg2, Vec2};
    use solidcraft_engine::geom::paper::Item;
    let tip = Vec2::new(-3.2 * h, -2.0 * h);
    let length = (tip.x * tip.x + tip.y * tip.y).sqrt();
    let along = Vec2::new(tip.x / length, tip.y / length);
    let side = Vec2::new(-along.y, along.x);
    let base = Vec2::new(tip.x - along.x * 1.1 * h, tip.y - along.y * 1.1 * h);
    let left = Vec2::new(base.x + side.x * 0.3 * h, base.y + side.y * 0.3 * h);
    let mut right = Vec2::new(base.x - side.x * 0.3 * h, base.y - side.y * 0.3 * h);
    if drawing.convention.standard().layout.half_arrow() {
        right = base;
    }
    drawing.items.push(Item::Stroke {
        path: vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: base }],
        closed: false,
        width_mm: width,
        pattern: None,
        layer: None,
    });
    drawing.items.push(Item::Fill {
        region: Region2 {
            outer: Loop2 { segs: vec![Seg2::Line { a: tip, b: left }, Seg2::Line { a: left, b: right }, Seg2::Line { a: right, b: tip }] },
            holes: Vec::new(),
        },
    });
}

/// The lettering height the symbol is drawn at in a box `height` high: six of them fill the box.
/// Kept within what the drawing takes, so the symbol is painted at one unit a pixel wherever the
/// box allows.
fn lettering(height: f32) -> f64 {
    f64::from(height / 6.0).clamp(6.0, 20.0)
}

fn prepared(ui: &Ui, state: &WeldPanelState, t: &Tokens, h: f64) -> (Option<weld::Drawing>, bool) {
    let complete = drawn(state).and_then(|record| drawing_at(ui, &record, state, t, h));
    let defined = complete.is_ok();
    (complete.ok().or_else(|| basic(state).and_then(|record| drawing_at(ui, &record, state, t, h).ok())), defined)
}

/// The symbol keeps one scale whatever the state: six lettering heights fill `height`.
pub(super) fn scale(height: f32, _t: &Tokens) -> f32 {
    height / (6.0 * lettering(height) as f32)
}

/// Returns whether a complete symbol is defined; the caller uses that for the strip hint.
pub(super) fn paint(ui: &Ui, rect: Rect, state: &WeldPanelState, t: &Tokens) -> bool {
    let inner = rect.shrink2(vec2(t.space_4, t.space_2));
    let (drawing, defined) = prepared(ui, state, t, lettering(inner.height()));
    let Some(drawing) = drawing else {
        let icon = Rect::from_center_size(
            egui::pos2(rect.left() + t.space_24, rect.center().y),
            vec2(t.control_height + t.space_4, t.control_height + t.space_4),
        );
        crate::ui_kit::icons::paint_icon(ui.painter(), icon, state.weld_type.info().icon, 0.4);
        let hint = if !standard_told(state).is_empty() {
            "ui.weld.symbol.not_in_standard"
        } else if state.weld_type == WeldType::Butt {
            "ui.weld.symbol.shape_unavailable"
        } else {
            "ui.weld.symbol.type_unavailable"
        };
        let text = ui.painter().layout(tr(hint).into(), FontId::proportional(t.font_body), t.form_dim, (rect.width() - t.space_24 * 3.).max(0.));
        ui.painter().galley(egui::pos2(icon.right() + t.space_8, rect.center().y - text.size().y / 2.), text, t.form_dim);
        return false;
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let ink = if defined { t.form_ink } else { t.form_dim };
    // at its own scale where it fits; a symbol wider than the box (a long tail), or higher with the
    // tail's items below one another or with two lines (W51), is made to fit
    let fit = crate::weld_symbol_paint::centre_in_rect(&drawing, inner, scale(inner.height(), t), &painter)
        .filter(|fit| fit.size.x <= inner.width() && fit.size.y <= inner.height())
        .or_else(|| crate::weld_symbol_paint::fit_into_rect(&drawing, inner, &painter));
    if let Some(fit) = fit {
        crate::weld_symbol_paint::paint(&drawing, |point| fit.map(point), fit.pixels_per_mm, ink, 1.0, &painter);
    }
    defined
}

/// The 3D symbol look the panel stands for (W79): its font, size and line width, and the colour
/// typed, #RRGGBB (empty: the design's).
pub(crate) fn look(state: &WeldPanelState) -> Result<solidcraft_engine::doc::weld_symbol_place::Look, String> {
    Ok(solidcraft_engine::doc::weld_symbol_place::Look { colour: colour("symbol", &state.symbol_colour)?, ..state.symbol_look.clone() })
}

/// The look the design would take from this weld's: its own parts over the design's. A weld with none
/// of its own gives back the view's look. None: the design has that look already.
pub(crate) fn look_for_all(state: &WeldPanelState) -> Option<solidcraft_engine::doc::weld_symbol_place::Look> {
    let own = look(state).ok()?;
    let all = if own.is_default() { own } else { own.or(state.design_look.clone()) };
    (all != state.design_look).then_some(all)
}

/// The beads' own colour as the panel has it (W68), #RRGGBB (empty: weld blue).
pub(crate) fn bead_colour(state: &WeldPanelState) -> Result<Option<[u8; 3]>, String> {
    colour("bead", &state.bead_colour)
}

fn colour(what: &str, text: &str) -> Result<Option<[u8; 3]>, String> {
    let hex = text.trim().trim_start_matches('#');
    if hex.is_empty() {
        return Ok(None);
    }
    let byte = |at: usize| hex.get(at..at + 2).and_then(|b| u8::from_str_radix(b, 16).ok());
    match (hex.len(), hex.bytes().all(|b| b.is_ascii_hexdigit()), byte(0), byte(2), byte(4)) {
        (6, true, Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
        _ => Err(format!("The {what} colour must be #RRGGBB, for example #1F6FD1.")),
    }
}

/// A colour as the panel's colour box shows it.
pub(crate) fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}
