//! Offset Surface's Distance Type (#40206): one distance, or one that changes along the faces, with
//! a direction, the distances at the start and the end of the faces and any in between, as a
//! variable fillet has its radii.
//!
//! The choice and what goes with it stand in the dialog's `extra`: [`CHANGING`], [`END`], `mid` (the
//! distances in between, each `[position, distance]`), `smooth` and [`ALONG`], the direction an
//! edited feature has, until another is picked. A change of type keeps them for changing back.

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::{FeatureKind, RibGrowth};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{ModeDrafts, length_default, mid_points};
use crate::selection::{AXES, Accept, EDGES, SKETCH_LINES, SelInput, items};
use crate::tool_form::{Field, Numeric};

/// Whether the distance changes along the faces.
const CHANGING: &str = "changing";
/// The distance where the faces end.
pub(crate) const END: &str = "end_distance";
/// The direction the distance changes in, as the feature has it saved.
pub(crate) const ALONG: &str = "along";
/// The pick input of the direction, shown while the distance changes: the second one.
pub(crate) const DIRECTION: &str = "Direction";
const DIRECTIONS: Accept = AXES | EDGES | SKETCH_LINES;
/// The most distances in between that the dialog adds, as Fillet's.
const MOST_BETWEEN: usize = 20;

/// Whether the dialog's distance changes along the faces.
pub(crate) fn changes(extra: &Map<String, Value>) -> bool {
    extra.get(CHANGING).and_then(Value::as_bool).unwrap_or(false)
}

/// The rows after the faces. True when Enter was pressed in a field.
pub(crate) fn rows(
    app: &SolveApp,
    host: &mut impl ToolBody,
    (distance, chain): (&mut String, &mut bool),
    extra: &mut Map<String, Value>,
    (inputs, active): (&mut Vec<SelInput>, &mut usize),
    drafts: &mut ModeDrafts,
) -> bool {
    let before = usize::from(changes(extra));
    let mut kind = before;
    let types = ["ui.constant", "ui.offset_changing"];
    let field = Field::segments("offset_distance_type", "ui.offset_distance_type", &mut kind, &types, &[]);
    render(host, [field.reveals(&[DIRECTION]).with_help(tr!("ui.offset_changing_tip"))]);
    if kind != before {
        extra.insert(CHANGING.into(), json!(kind == 1));
    }
    drafts.pick(inputs, active, DIRECTION, DIRECTIONS, kind == 1);
    let enter =
        if kind == 1 { distances(app, host, distance, extra, drafts) } else { render(host, [Field::expr("distance", "Distance", distance, "")]) };
    render(host, [Field::section("offset_options", "Options", true, vec![Field::toggle("chain", "Tangent chain", chain)])]);
    enter
}

/// The distances of one that changes: at the start, at the end, and those in between.
fn distances(app: &SolveApp, host: &mut impl ToolBody, start: &mut String, extra: &mut Map<String, Value>, drafts: &mut ModeDrafts) -> bool {
    let text = extra.get(END).and_then(Value::as_str).map(str::to_owned);
    let mut end = text.unwrap_or_else(|| length_default(&app.session, "4"));
    let mut between = mid_points(extra);
    let count = between.len();
    let ids = &mut drafts.offset_stations;
    ids.resize_with(count, Default::default);
    let keys: Vec<[String; 4]> = ids
        .iter()
        .map(|id| {
            let [heading, position, distance] = ["between_heading", "between_position", "between_distance"].map(|role| id.key(role));
            let target = format!("dialog:button:{heading}:Delete");
            [heading, position, distance, target]
        })
        .collect();
    let mut removed = vec![false; count];
    let mut fields =
        vec![Field::expr("distance", "ui.offset_start_distance", start, ""), Field::expr("end_distance", "ui.offset_end_distance", &mut end, "")];
    for (((position, value), [heading, position_id, distance_id, target]), clicked) in between.iter_mut().zip(&keys).zip(&mut removed) {
        fields.push(Field::removable_group(
            heading,
            "ui.offset_between_distance",
            vec![
                Field::numeric(position_id, Numeric::Number("Position", position, 0.01..=0.99, 0.01, "")).with_help(tr!("ui.offset_position_tip")),
                Field::expr(distance_id, "Distance", value, ""),
            ],
            solidcraft_ui_intent::form::CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove this point"), target, clicked },
        ));
    }
    let mut add = false;
    let mut smooth = extra.get("smooth").and_then(Value::as_bool).unwrap_or(false);
    fields.push(Field::action("add_between_distance", "ui.offset_add_distance", count < MOST_BETWEEN, &mut add));
    if count > 0 {
        fields.push(Field::toggle("smooth", "ui.offset_smooth", &mut smooth));
    }
    let enter = render(host, [Field::section("changing_distance", "ui.offset_changing_distance", true, fields)]);
    if let Some(i) = removed.iter().position(|removed| *removed) {
        between.remove(i);
        ids.remove(i);
    }
    if add {
        let last = between.iter().map(|(at, _)| *at).fold(0.0, f64::max);
        between.push((((last + 1.0) * 0.5).min(0.99), start.clone()));
        ids.push(Default::default());
    }
    extra.insert(END.into(), json!(end));
    extra.insert("mid".into(), json!(between));
    extra.insert("smooth".into(), json!(smooth));
    enter
}

/// The distances of a changing one at their places in the view (#40206), while its dialog previews
/// it: from the face to where the distance moves it, with its value there.
pub(crate) fn show_marks(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &crate::dialogs::Dialog) {
    if !matches!(d.kind, crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Offset { .. })) || !changes(&d.extra) {
        return;
    }
    let ink = solidcraft_theme::Tokens::get().manipulator;
    let units = &app.session.doc.units;
    for (i, mark) in app.preview.offset_marks.iter().enumerate() {
        let (Some(at), Some(moved)) = (proj.to_screen(mark.at), proj.to_screen(mark.moved)) else { continue };
        painter.line_segment([at, moved], egui::Stroke::new(crate::dim_view::MODEL_LINE_PX, ink));
        painter.circle_filled(moved, 3.0, ink);
        let words = format!("{} {units}", crate::prefs::length_number(mark.distance, units, app.preferences.length_decimals));
        let galley = painter.layout_no_wrap(words, crate::dim_view::model_value_font(app), ink);
        let text = egui::Align2::LEFT_CENTER.anchor_size(moved + egui::vec2(8.0, 0.0), crate::dim_view::model_value_size(&galley));
        crate::dim_view::paint_model_value(painter, text, galley, ink, 1.0);
        crate::scenario::publish_handle(&format!("offset_distance_{i}"), moved);
    }
}

/// The command's `distance`, `start` being the dialog's one distance; `Err` while it lacks a
/// direction.
pub(crate) fn distance(app: &SolveApp, start: &str, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Value, String> {
    if !changes(extra) {
        return Ok(json!(start));
    }
    let along = match (extra.get(ALONG), items(inputs, 1).first()) {
        // As it is saved: an edge by its name too, which its point alone could lose.
        (Some(saved), _) => saved.clone(),
        (None, Some(pick)) => crate::dialogs::construct_ref(app, pick)?,
        (None, None) => return Err(tr!("ui.offset_direction_pick").to_string()),
    };
    let mut between = mid_points(extra);
    between.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    let end = extra.get(END).cloned().unwrap_or_else(|| json!(length_default(&app.session, "4")));
    let at: Vec<Value> = std::iter::once(json!([0, start])).chain(between.iter().map(|at| json!(at))).chain([json!([1, end])]).collect();
    let smooth = !between.is_empty() && extra.get("smooth").and_then(Value::as_bool).unwrap_or(false);
    Ok(json!({"along": along, "at": at, "smooth": smooth}))
}

/// The dialog's `extra` for an edited feature, whose geometry is where the model is shown, and its
/// direction as a pick where one can show it; nothing for one with one distance.
pub(crate) fn restore(app: &solidcraft_engine::Session, kind: &FeatureKind, extra: &mut Map<String, Value>, inputs: &mut Vec<SelInput>) {
    let FeatureKind::SurfaceOffset { changing: Some(changing), .. } = kind else { return };
    let Some(((_, end), between)) = changing.then.split_last() else { return };
    extra.insert(CHANGING.into(), json!(true));
    extra.insert(END.into(), json!(end));
    extra.insert("mid".into(), json!(between));
    extra.insert("smooth".into(), json!(changing.smooth));
    let mut active = 0;
    crate::dialogs::set_object_accepting(inputs, &mut active, DIRECTION, DIRECTIONS, true);
    match &changing.along {
        RibGrowth::Vector { dir } => {
            extra.insert(ALONG.into(), json!([dir.0.x, dir.0.y, dir.0.z]));
        }
        RibGrowth::Reference { line } => {
            extra.insert(ALONG.into(), json!(line));
            if let (Some(pick), Some(input)) = (crate::dialogs::saved_axis_pick(app, &line.0), inputs.get_mut(1)) {
                input.items = vec![pick];
            }
        }
    }
}
