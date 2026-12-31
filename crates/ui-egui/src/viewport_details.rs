//! Current effect data -> the one generic details grammar; edits use normal commands.
use crate::{
    SolveApp,
    ui_kit::{DetailEvent, DetailFinding, DetailKey, DetailSetting, DetailValue, Details},
};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::{
    Sel,
    geom::prelude::*,
    schema::surface_analysis::ZebraPattern,
    status_details::{
        ContinuityBetween, ContinuityDetail, ContinuityOpenDetail, ContinuitySearch, ContinuitySide, ContinuityUnmeasuredDetail, SeamLimit,
    },
    status_items::{StatusItem, StatusSetting},
};

fn tr(msg: solidcraft_ui_text::Msg) -> String {
    solidcraft_ui_text::tr(msg).to_owned()
}
fn field(id: &str, label: &str, value: DetailValue) -> DetailSetting {
    DetailSetting { id: id.into(), label: solidcraft_ui_text::tr_by_id(label).to_owned(), value, enabled: true, stacked: false }
}
fn length(app: &SolveApp, value: f64) -> DetailValue {
    DetailValue::Length { value, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals }
}
fn number(value: f64, min: f64, max: f64, suffix: &str) -> DetailValue {
    DetailValue::Number { value, min, max, suffix: suffix.into() }
}
fn axis(value: [f64; 3]) -> DetailValue {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let current = if axes.iter().any(|axis| *axis == value || axis.map(|v| -v) == value) {
        crate::viewport_status::direction(value)
    } else {
        // Rounded as the card's other numbers are: a tilted normal reads (0.707, 0.707, 0).
        let short = |v: f64| {
            let s = format!("{v:.3}");
            let s = s.trim_end_matches('0').trim_end_matches('.');
            if s == "-0" { "0".to_string() } else { s.to_string() }
        };
        let [x, y, z] = value.map(short);
        format!("({x}, {y}, {z})")
    };
    DetailValue::Axis { value, current }
}
const BUILD_AXES: [([f64; 3], &str); 6] = [
    ([1.0, 0.0, 0.0], "+X"),
    ([-1.0, 0.0, 0.0], "−X"),
    ([0.0, 1.0, 0.0], "+Y"),
    ([0.0, -1.0, 0.0], "−Y"),
    ([0.0, 0.0, 1.0], "+Z"),
    ([0.0, 0.0, -1.0], "−Z"),
];

fn build_direction(direction: [f64; 3]) -> DetailValue {
    let mut options: Vec<String> = BUILD_AXES.iter().map(|(_, name)| (*name).to_owned()).collect();
    let selected = BUILD_AXES.iter().position(|(axis, _)| *axis == direction).unwrap_or_else(|| {
        options.push(crate::viewport_status::direction(direction));
        BUILD_AXES.len()
    });
    DetailValue::Choice { selected, options }
}

fn record_id(row: &ContinuityDetail) -> String {
    edge_id(&row.body, row.edge, row.between.as_ref())
}
fn record_label(row: &ContinuityDetail) -> String {
    edge_label(&row.body, row.edge, row.between.as_ref())
}
/// Edge `edge` of `body`, or the seam from it to the edge of another body `between` names.
fn edge_id(body: &str, edge: usize, between: Option<&ContinuityBetween>) -> String {
    match between {
        // One edge can meet several of the other body's: the part it runs over tells them apart.
        Some(other) => json!([body, edge, other.body, other.edge, other.edge_fractions]).to_string(),
        None => json!([body, edge]).to_string(),
    }
}
fn edge_label(body: &str, edge: usize, between: Option<&ContinuityBetween>) -> String {
    let seam = msg!("ui.details_seam", body = body, edge = &edge.to_string()).tr();
    match between {
        Some(other) => {
            let other = msg!("ui.details_seam", body = &other.body, edge = &other.edge.to_string()).tr();
            msg!("ui.details_seam_between", first = &seam, second = &other).tr()
        }
        None => seam,
    }
}

/// A row of the Continuity list: a seam, a part of an edge with no partner, or an edge that could
/// not be measured.
enum Record {
    Seam(Box<ContinuityDetail>),
    Open(Box<ContinuityOpenDetail>),
    Unmeasured(Box<ContinuityUnmeasuredDetail>),
}

impl Record {
    /// Everything shown: the seams, the open pieces, then the edges not measured.
    fn all(app: &SolveApp) -> Vec<Record> {
        let seams = app.session.continuity_details().into_iter().map(|row| Record::Seam(Box::new(row)));
        let open = app.session.continuity_open_details().into_iter().map(|row| Record::Open(Box::new(row)));
        let unmeasured = app.session.continuity_unmeasured_details().into_iter().map(|row| Record::Unmeasured(Box::new(row)));
        seams.chain(open).chain(unmeasured).collect()
    }

    fn id(&self) -> String {
        match self {
            Record::Seam(row) => record_id(row),
            Record::Unmeasured(row) => edge_id(&row.body, row.edge, row.between.as_ref()),
            // One edge can leave the same part open beside each of several bodies.
            Record::Open(row) => {
                let beside: Vec<&String> = row.search.bodies.iter().map(|side| &side.body).filter(|body| **body != row.body).collect();
                json!([row.body, row.edge, "open", row.edge_fractions, beside]).to_string()
            }
        }
    }

    fn label(&self) -> String {
        match self {
            Record::Seam(row) => record_label(row),
            Record::Open(row) => msg!("ui.details_seam", body = &row.body, edge = &row.edge.to_string()).tr(),
            Record::Unmeasured(row) => edge_label(&row.body, row.edge, row.between.as_ref()),
        }
    }

    fn current(&self) -> bool {
        match self {
            Record::Seam(row) => row.current,
            Record::Open(row) => row.current,
            Record::Unmeasured(row) => row.current,
        }
    }

    /// The measurement between two bodies that found it.
    fn search(&self) -> Option<&ContinuitySearch> {
        match self {
            Record::Seam(row) => row.between.as_ref().map(|between| &between.search),
            Record::Open(row) => Some(&row.search),
            Record::Unmeasured(row) => row.between.as_ref().map(|between| &between.search),
        }
    }

    /// The faces it lies between, each with its body: a seam's two sides. An open piece has none.
    fn sides(&self) -> Vec<(&str, usize)> {
        let (body, between, faces) = match self {
            Record::Seam(row) => (&row.body, &row.between, &row.faces),
            Record::Open(_) => return Vec::new(),
            Record::Unmeasured(row) => (&row.body, &row.between, &row.faces),
        };
        let bodies = [body.as_str(), between.as_ref().map_or(body, |between| &between.body)];
        bodies.into_iter().zip(faces.iter().copied()).collect()
    }

    /// The stations its measurement was asked for, and its tolerances from G0 to G4.
    fn measured_with(&self) -> (usize, [f64; 5]) {
        match self {
            // Not only those measured: each change would ask for fewer.
            Record::Seam(row) => (row.samples + row.unmeasured_samples, row.tolerances()),
            Record::Open(row) => (row.samples, row.tolerances()),
            Record::Unmeasured(row) => (row.samples, row.tolerances()),
        }
    }
}

fn selected<'a>(app: &SolveApp, rows: &'a [Record]) -> Option<&'a Record> {
    app.viewport_status.selected_record.as_ref().and_then(|id| rows.iter().find(|row| row.id() == *id)).or_else(|| rows.first())
}

/// The record `id`, found by `search`, was measured again: the details stay on it, though it now
/// comes last in the list. Where it is gone (an open piece within a wider gap tolerance, another
/// search distance), they go to the first record of the same two bodies, so that the next change is
/// to the same measurement.
fn keep_selected(app: &mut SolveApp, id: &str, search: Option<&ContinuitySearch>) {
    let records = Record::all(app);
    let same_bodies = |record: &&Record| record.search().zip(search).is_some_and(|(now, before)| now.same_bodies(before));
    if let Some(record) = records.iter().find(|record| record.id() == id).or_else(|| records.iter().find(same_bodies)) {
        app.viewport_status.selected_record = Some(record.id());
    }
}

pub(crate) fn primary(effect: &StatusItem) -> &'static str {
    match effect.setting {
        StatusSetting::Draft { .. } | StatusSetting::Overhang { .. } => "angle",
        StatusSetting::Zebra { .. } => "stripes",
        StatusSetting::Accessibility { .. } => "direction",
        StatusSetting::Curvature { .. } => "radius",
        StatusSetting::Thickness { .. } => "min",
        StatusSetting::Section { .. } => "offset",
        StatusSetting::Continuity { .. } => "record",
        StatusSetting::Isolate { .. } => "show",
        StatusSetting::Environment | StatusSetting::ControlNet { .. } => "",
    }
}

pub(crate) fn description(app: &SolveApp, effect: &StatusItem) -> Details {
    let mut details = Details::default();
    match effect.setting {
        StatusSetting::Draft { pull, angle_deg } => {
            details.caption = Some(tr(msg!("ui.details_draft_caption")));
            details.settings = vec![field("pull", "ui.details_pull", axis(pull)), field("angle", "ui.details_angle", DetailValue::Angle(angle_deg))];
        }
        StatusSetting::Overhang { direction, angle_deg, .. } => {
            details.caption = Some(tr(msg!("ui.details_overhang_caption")));
            details.settings = vec![
                field("direction", "ui.details_build_direction", build_direction(direction)),
                field("angle", "ui.details_overhang_limit", number(angle_deg, 0.0, 90.0, "°")),
            ];
        }
        StatusSetting::Zebra { stripes, pattern, light } => {
            details.caption = Some(match pattern {
                ZebraPattern::Reflection => tr(msg!("ui.details_zebra_caption")),
                ZebraPattern::Isophote => tr(msg!("ui.details_zebra_isophotes_caption")),
            });
            let options = vec![tr(msg!("ui.details_zebra_reflection")), tr(msg!("ui.details_zebra_isophotes"))];
            let selected = usize::from(pattern == ZebraPattern::Isophote);
            details.settings.push(field("pattern", "ui.details_zebra_pattern", DetailValue::Choice { selected, options }));
            // A reflection has no light to place.
            if let Some(light) = light {
                details.settings.push(field("light", "ui.details_zebra_light", axis(light.direction)));
            }
            details.settings.push(field("stripes", "ui.details_stripes", DetailValue::Slider { value: stripes, min: 1.0, max: 200.0 }));
        }
        StatusSetting::Accessibility { direction } => {
            details.caption = Some(tr(msg!("ui.details_access_caption")));
            details.settings.push(field("direction", "ui.details_direction", axis(direction)));
        }
        StatusSetting::Curvature { radius_mm } => {
            details.caption = Some(tr(msg!("ui.details_curvature_caption")));
            details.settings.push(field("radius", "ui.details_radius", length(app, radius_mm)));
        }
        StatusSetting::Thickness { min_mm, max_mm, method, focus, edge_margin_mm } => {
            details.caption = Some(match method {
                solidcraft_engine::ThicknessMethod::Ray => tr(msg!("ui.details_thickness_caption")),
                solidcraft_engine::ThicknessMethod::Ball => tr(msg!("ui.details_thickness_sharp_edge_note")),
            });
            let method_idx = usize::from(method == solidcraft_engine::ThicknessMethod::Ball);
            let method_options = vec![tr(msg!("ui.details_thickness_method_ray")), tr(msg!("ui.details_thickness_method_ball"))];
            // Without a thickest wall, the field shows where the colours end (twice the thinnest);
            // typing one sets it, and the check takes it away again.
            details.settings = vec![
                field("min", "ui.details_thinnest", length(app, min_mm)),
                field("limit", "ui.details_thickest_limit", DetailValue::Check(max_mm.is_some())),
                field("max", "ui.details_thickest", length(app, solidcraft_engine::thickness_far(min_mm, max_mm))),
                field("method", "ui.details_thickness_method", DetailValue::Choice { selected: method_idx, options: method_options }),
                field("focus", "ui.details_thickness_focus", DetailValue::Check(focus)),
                field("edge_margin", "ui.details_thickness_edge_margin", length(app, edge_margin_mm)),
            ];
            let t = solidcraft_theme::Tokens::get();
            let a = &t.analysis;
            let col = solidcraft_theme::srgb;
            let mm = |v: f64| crate::prefs::show_mm(app, v, 1);
            let far = solidcraft_engine::thickness_far(min_mm, max_mm);
            let (below_count, above_count) = thickness_clipped_counts(app, min_mm, max_mm);
            details.key.push(DetailKey {
                colour: col(a.thickness_clip[0]),
                numeric: true,
                label: format!("< {}", mm(min_mm)),
                pattern: true,
                value: below_count.map_or_else(String::new, |n| n.to_string()),
                pattern_colour: Some(col(a.thickness_clip[1])),
            });
            for (colour, label) in [
                (col(a.curvature[2]), mm(min_mm)),
                (col(a.curvature[1]), mm(0.5 * (min_mm + far))),
                (col(a.curvature[0]), if max_mm.is_some() { mm(far) } else { format!("≥ {}", mm(far)) }),
            ] {
                details.key.push(DetailKey { colour, numeric: true, label, pattern: false, value: String::new(), pattern_colour: None });
            }
            if let Some(max) = max_mm {
                details.key.push(DetailKey {
                    colour: col(a.thickness_clip[1]),
                    numeric: true,
                    label: format!("> {}", mm(max)),
                    pattern: true,
                    value: above_count.map_or_else(String::new, |n| n.to_string()),
                    pattern_colour: Some(col(a.thickness_clip[0])),
                });
            }
        }
        // The plane on show, as the Section Analysis dialog sets it: its origin plane, distance,
        // X and Y Angle, side and hatch lines.
        StatusSetting::Section { origin_mm, normal, hatch } => {
            if let Some((_, offset, n)) = crate::viewport_status::section_coordinates(origin_mm, normal)
                && let Some((i, [a, b])) = crate::viewport_status::section_turn(n)
            {
                let flip = normal.iter().zip(n).map(|(a, b)| a * b).sum::<f64>() < 0.0;
                let angle = |id: &str, label: &str, value: f64| DetailSetting {
                    id: id.into(),
                    label: solidcraft_ui_text::tr_label(label).to_owned(),
                    value: DetailValue::Angle(value),
                    enabled: true,
                    stacked: false,
                };
                if let Some(plane) = app.session.section.first() {
                    details.caption = Some(match crate::dialogs::saved_section_of(app, plane) {
                        Some(name) => name,
                        None => msg!("section.plane_row", n = &plane.id.to_string()).tr().to_string(),
                    });
                }
                details.settings = vec![
                    field("plane", "ui.details_plane", axis(std::array::from_fn(|k| if k == i { 1.0 } else { 0.0 }))),
                    field("offset", "ui.distance", length(app, offset)),
                    angle("angle_x", "X Angle", a),
                    angle("angle_y", "Y Angle", b),
                    field("flip", "ui.details_flip", DetailValue::Check(flip)),
                    field("hatch", "section.hatch_lines", DetailValue::Check(hatch)),
                ];
                // A slice: its thickness (0: just the cut).
                if let Some(&t) = app.session.section.first().and_then(|plane| app.session.section_slices.get(&plane.id)) {
                    details.settings.push(DetailSetting {
                        id: "thickness".into(),
                        label: solidcraft_ui_text::tr_label("Thickness").to_owned(),
                        value: length(app, t),
                        enabled: true,
                        stacked: false,
                    });
                }
                details.actions.push(("section_edit".into(), tr(msg!("ui.edit_section_analysis"))));
            }
        }
        StatusSetting::Continuity { .. } => continuity_description(app, &mut details),
        StatusSetting::Isolate { .. } => {
            let shows = crate::viewport::ISOLATE_SHOWS;
            let selected = shows.iter().position(|(show, _, _)| *show == app.preferences.isolate_others).unwrap_or(0);
            let options = shows.iter().map(|(_, _, label)| solidcraft_ui_text::tr_by_id(label).to_owned()).collect();
            // "Other parts display as" is longer than the label column: above its choice.
            details.settings.push(DetailSetting { stacked: true, ..field("show", "ui.isolate_show", DetailValue::Choice { selected, options }) });
            // Whether clicks select the parts drawn, only while they are drawn.
            if app.preferences.isolate_others != solidcraft_engine::schema::view_navigation::IsolateShow::Hidden {
                let selected = usize::from(!app.preferences.isolate_others_pick);
                let options = vec![tr!("ui.isolate_pick_select").to_owned(), tr!("ui.isolate_pick_through").to_owned()];
                details.settings.push(DetailSetting { stacked: true, ..field("pick", "ui.isolate_pick", DetailValue::Choice { selected, options }) });
            }
        }
        StatusSetting::Environment | StatusSetting::ControlNet { .. } => {}
    }
    // The direction taken from the model, or turned round (#38920).
    if direction_params(effect, Vec3::Z).is_some() {
        details.actions.push(("direction_selection".into(), tr!("ui.details_use_selection").to_owned()));
        details.actions.push(("direction_reverse".into(), tr!("Reverse").to_owned()));
    }
    if effect.command != "inspect.continuity"
        && effect.command != "inspect.thickness"
        && effect.has_key
        && let Some((_, _, rows)) = crate::viewport::analysis_legend_data(app)
    {
        details.key = rows
            .into_iter()
            .enumerate()
            .map(|(index, (colour, label, pattern))| DetailKey {
                colour,
                numeric: label.chars().any(|c| c.is_ascii_digit()),
                label,
                pattern: pattern || (matches!(effect.setting, StatusSetting::Draft { .. }) && index == 2),
                value: String::new(),
                pattern_colour: None,
            })
            .collect();
    }
    details
}

fn continuity_description(app: &SolveApp, details: &mut Details) {
    use solidcraft_engine::status_details::ContinuityVerdict as V;
    let records = Record::all(app);
    let Some(record) = selected(app, &records) else { return };
    details.caption = Some(tr(msg!("ui.details_continuity_caption")));
    let index = records.iter().position(|other| other.id() == record.id()).unwrap_or(0);
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let (samples, [gap, angle, curvature, change, rate]) = record.measured_with();
    // Per millimetre squared and cubed, as the design's unit reads them.
    let (squared, cubed) = (scale * scale, scale * scale * scale);
    details.settings = vec![
        field("record", "ui.details_edit_seam", DetailValue::Choice { selected: index, options: records.iter().map(Record::label).collect() }),
        field(
            "gap",
            "ui.details_gap",
            DetailValue::SmallLength { value: gap, max: 1e9, units: app.session.doc.units.clone(), decimals: app.preferences.length_decimals },
        ),
        field("angle", "ui.details_angle", DetailValue::Angle(angle)),
        field("curvature", "ui.details_curvature", number(curvature / scale, 0.0, 1e9 / scale, &format!(" /{unit}"))),
        field(
            "curvature_change",
            "ui.details_curvature_change",
            DetailValue::Quantity { value: change / squared, max: 1e9 / squared, suffix: format!(" /{unit}²") },
        ),
        field(
            "curvature_change_rate",
            "ui.details_curvature_change_rate",
            DetailValue::Quantity { value: rate / cubed, max: 1e9 / cubed, suffix: format!(" /{unit}³") },
        ),
        field("samples", "ui.details_samples", number(samples as f64, 3.0, 257.0, "")),
    ];
    if let Some(search) = record.search() {
        details.caption = Some(tr(msg!("ui.details_continuity_between_caption")));
        details.settings.push(field("search", "ui.continuity_search", length(app, search.search_mm)));
    }
    for setting in details.settings.iter_mut().skip(1) {
        setting.enabled = record.current();
    }
    if !record.current() {
        details.caption = Some(tr(msg!("ui.details_continuity_stale")));
    }
    let seams = || records.iter().filter_map(|record| if let Record::Seam(row) = record { Some(row) } else { None });
    let t = solidcraft_theme::Tokens::get();
    for (label, colour, count) in [
        ("ui.details_smooth", t.continuity[0], seams().filter(|s| s.verdict == V::Smooth).count()),
        ("ui.details_jump", t.continuity[1], seams().filter(|s| s.verdict == V::CurvatureJump).count()),
        ("ui.details_sharp_gap", t.continuity[2], seams().filter(|s| matches!(s.verdict, V::Sharp | V::Gap)).count()),
    ] {
        details.key.push(DetailKey {
            colour,
            pattern: label == "ui.details_sharp_gap",
            label: solidcraft_ui_text::tr_by_id(label).to_owned(),
            value: count.to_string(),
            numeric: false,
            pattern_colour: (label == "ui.details_sharp_gap").then_some(t.continuity[3]),
        });
    }
    let open = records.iter().filter(|record| matches!(record, Record::Open(_))).count();
    if open > 0 {
        details.key.push(DetailKey {
            colour: t.continuity[3],
            pattern: false,
            label: solidcraft_ui_text::tr_by_id("ui.continuity_open").to_owned(),
            value: open.to_string(),
            numeric: false,
            pattern_colour: None,
        });
    }
    details.findings_title = tr(msg!("ui.details_worst_seams"));
    details.findings_count = Some(records.len().to_string());
    // What has no partner first: it never passes. The longest leads.
    let mut pieces: Vec<_> = records.iter().filter_map(|r| if let Record::Open(row) = r { Some((r.id(), r.label(), row)) } else { None }).collect();
    pieces.sort_by(|(.., a), (.., b)| b.length_mm.total_cmp(&a.length_mm));
    let mut findings: Vec<_> = seams().collect();
    findings.sort_by(|a, b| {
        a.order.cmp(&b.order).then_with(|| b.gap_mm.total_cmp(&a.gap_mm)).then_with(|| b.normal_angle_deg.total_cmp(&a.normal_angle_deg))
    });
    let pieces = pieces.into_iter().map(|(id, label, row)| DetailFinding {
        id,
        label,
        value: crate::sketch_tools::open_label(app, row.length_mm),
        tip: None,
        warning: true,
        target: row.current,
        selected: false,
    });
    // Neither passed nor failed, and nothing says how the edge reads: before the seams.
    let unmeasured = records.iter().filter_map(|record| if let Record::Unmeasured(row) = record { Some((record, row)) } else { None });
    let unmeasured = unmeasured.map(|(record, row)| DetailFinding {
        id: record.id(),
        label: record.label(),
        value: tr(msg!("ui.details_seam_unmeasured")),
        tip: Some(tr(msg!("ui.details_seam_unmeasured_tip"))),
        warning: false,
        target: row.current,
        selected: false,
    });
    details.findings = pieces
        .chain(unmeasured)
        .chain(findings.into_iter().map(|row| DetailFinding {
            id: record_id(row),
            label: record_label(row),
            value: seam_value(app, row),
            tip: Some(seam_tip(app, row)),
            warning: row.verdict != V::Smooth,
            target: row.current,
            selected: false,
        }))
        .collect();
    for finding in &mut details.findings {
        finding.selected = app.viewport_status.located_record.as_ref() == Some(&finding.id);
    }
    details.actions.push(("copy".into(), tr(msg!("ui.details_copy_list"))));
}

/// A number of three significant digits, without the zeros it ends in.
fn short(value: f64) -> String {
    let exponent = format!("{value:.2e}").rsplit('e').next().and_then(|e| e.parse::<i32>().ok()).unwrap_or(0);
    match usize::try_from((2 - exponent).max(0)).unwrap_or(0) {
        places @ 0..=6 => {
            let text = format!("{value:.places$}");
            if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text }
        }
        _ => format!("{value:.2e}"),
    }
}

/// `value` of the measure `limit` names, in the design's unit.
fn measure(app: &SolveApp, limit: &SeamLimit, value: f64) -> String {
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    match limit.order.as_str() {
        "g0" => format!("{} {unit}", short(value * scale)),
        "g1" => format!("{}°", short(value)),
        "g2" => format!("{} /{unit}", short(value / scale)),
        "g3" => format!("{} /{unit}²", short(value / (scale * scale))),
        _ => format!("{} /{unit}³", short(value / (scale * scale * scale))),
    }
}

/// How far along its edge a station is.
fn place(limit: &SeamLimit) -> String {
    format!("{}%", (limit.edge_fraction * 100.0).round())
}

/// The highest order a seam meets, as its rows and its marker name it.
fn reached(row: &ContinuityDetail) -> String {
    row.order.as_ref().map_or_else(|| solidcraft_ui_text::tr_by_id("ui.continuity_gap").to_owned(), |order| order.to_uppercase())
}

/// A seam in the list: the highest order it meets, the measure that keeps it from the next one and
/// where on its edge that is, and how many of its stations were measured when not all were.
fn seam_value(app: &SolveApp, row: &ContinuityDetail) -> String {
    let mut parts = vec![reached(row)];
    if let Some(limit) = &row.limit {
        parts.extend([measure(app, limit, limit.value), place(limit)]);
    }
    if row.unmeasured_samples > 0 {
        parts.push(format!("{}/{}", row.samples, row.samples + row.unmeasured_samples));
    }
    parts.join(" · ")
}

/// The same in words, with the limit it is above.
fn seam_tip(app: &SolveApp, row: &ContinuityDetail) -> String {
    let mut tip = match &row.limit {
        Some(limit) => {
            let name = solidcraft_ui_text::tr_by_id(match limit.order.as_str() {
                "g0" => "ui.details_gap",
                "g1" => "ui.details_angle",
                "g2" => "ui.details_jump",
                "g3" => "ui.details_curvature_change",
                _ => "ui.details_curvature_change_rate",
            });
            let (value, tolerance) = (measure(app, limit, limit.value), measure(app, limit, limit.tolerance));
            msg!("ui.details_seam_limit", order = &reached(row), measure = name, value = &value, limit = &tolerance, place = &place(limit)).tr()
        }
        None => tr(msg!("ui.details_seam_met")),
    };
    if row.unmeasured_samples > 0 {
        let (count, total) = (row.unmeasured_samples.to_string(), (row.samples + row.unmeasured_samples).to_string());
        tip.push('\n');
        tip.push_str(&msg!("ui.details_seam_unread", count = &count, total = &total).tr());
    }
    tip
}

/// Where the seam picked in the list is limited, with what its row says: the marker in the view.
/// None once its geometry has changed, and for a seam nothing limits.
pub(crate) fn located(app: &SolveApp) -> Option<(cad_values::Vec3, String)> {
    let id = app.viewport_status.located_record.as_ref()?;
    let row = app.session.continuity_details().into_iter().find(|row| row.current && record_id(row) == *id)?;
    let [x, y, z] = row.limit.as_ref()?.at;
    Some((cad_values::Vec3::new(x, y, z), seam_value(app, &row)))
}

/// The direction an analysis looks along: Draft's pull, Accessibility's tool, Overhang's build.
fn direction_of(effect: &StatusItem) -> Option<Vec3> {
    match effect.setting {
        StatusSetting::Draft { pull: [x, y, z], .. }
        | StatusSetting::Accessibility { direction: [x, y, z] }
        | StatusSetting::Overhang { direction: [x, y, z], .. } => Some(Vec3::new(x, y, z)),
        _ => None,
    }
}

/// The analysis on show along `direction`, its other settings as they are. `None` for one
/// without a direction.
fn direction_params(effect: &StatusItem, direction: Vec3) -> Option<Value> {
    let direction = [direction.x, direction.y, direction.z];
    match effect.setting {
        StatusSetting::Draft { angle_deg, .. } => Some(json!({"pull":direction,"angle":angle_deg})),
        StatusSetting::Accessibility { .. } => Some(json!({"direction":direction})),
        StatusSetting::Overhang { angle_deg, angle_tolerance_deg, .. } => {
            Some(json!({"direction":direction,"angle":angle_deg,"angle_tolerance_deg":angle_tolerance_deg}))
        }
        _ => None,
    }
}

/// The direction the one selected item gives: a planar face's normal (out of the material), a
/// plane's normal, or the axis of a straight or round edge, a round face, a sketch line or an axis.
/// All of them are unit vectors.
fn selected_direction(app: &SolveApp) -> Option<Vec3> {
    let [sel] = app.session.selection.as_slice() else { return None };
    Some(match sel {
        // A part's origin plane picked by its Browser row counts while the part's Origin folder is
        // off, as its origin axes do.
        Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(&app.session, name, *feature)
            .or_else(|| {
                let origin = feature.is_none() && app.session.doc.find_feature(name).is_none();
                origin.then(|| app.session.origin_plane(name)).flatten()
            })?
            .normal(),
        Sel::Face { body, index, .. } => match crate::dialogs::planar_face(&app.session, body, *index) {
            Some((_, normal)) => normal,
            None => crate::dialogs::axis_of(app, sel)?.1,
        },
        _ => crate::dialogs::picked_axis(app, sel)?.1,
    })
}

/// Rebuild a complete command from current Session values for every single-field edit.
/// The value passed by the widget changes exactly one companion of that current command.
pub(crate) fn edit_params(app: &SolveApp, effect: &StatusItem, id: &str, value: &DetailValue) -> Option<Value> {
    match effect.setting {
        StatusSetting::Draft { pull, angle_deg } => {
            Some(json!({"pull":if id=="pull" { axis_value(value)? } else {pull},"angle":if id=="angle"{scalar(value)?}else{angle_deg}}))
        }
        StatusSetting::Overhang { direction, angle_deg, angle_tolerance_deg } => {
            let (direction, angle) = match (id, value) {
                ("direction", DetailValue::Choice { selected, .. }) => (BUILD_AXES.get(*selected).map_or(direction, |(axis, _)| *axis), angle_deg),
                ("angle", value) => (direction, scalar(value)?),
                _ => return None,
            };
            Some(json!({"direction":direction,"angle":angle,"angle_tolerance_deg":angle_tolerance_deg}))
        }
        StatusSetting::Zebra { stripes, pattern, light } => {
            let mut params = json!({"stripes":if id=="stripes"{scalar(value)?}else{stripes}});
            let pattern = match (id, value) {
                ("pattern", DetailValue::Choice { selected: 1, .. }) => ZebraPattern::Isophote,
                ("pattern", _) => ZebraPattern::Reflection,
                _ => pattern,
            };
            if pattern == ZebraPattern::Isophote {
                params["pattern"] = json!(pattern);
                if let Some(light) = light {
                    params["light"] = json!({"direction":if id=="light"{axis_value(value)?}else{light.direction}});
                }
            }
            Some(params)
        }
        StatusSetting::Accessibility { direction } => Some(json!({"direction":if id=="direction"{axis_value(value)?}else{direction}})),
        StatusSetting::Curvature { radius_mm } => Some(json!({"radius":if id=="radius"{scalar(value)?}else{radius_mm}})),
        // Lengths in mm, said so: a bare number would be read in the design's unit.
        StatusSetting::Thickness { min_mm, max_mm, method, focus, edge_margin_mm } => {
            let min = if id == "min" { scalar(value)? } else { min_mm };
            let max = match id {
                "max" => Some(scalar(value)?),
                // On: the end the colours have now becomes the thickest wall; off: none.
                "limit" => check(value)?.then(|| solidcraft_engine::thickness_far(min_mm, max_mm)),
                _ => max_mm,
            };
            let method = match (id, value) {
                ("method", DetailValue::Choice { selected, .. }) => {
                    if *selected == 1 {
                        solidcraft_engine::ThicknessMethod::Ball
                    } else {
                        solidcraft_engine::ThicknessMethod::Ray
                    }
                }
                _ => method,
            };
            let focus = if id == "focus" { check(value)? } else { focus };
            let edge_margin = if id == "edge_margin" { scalar(value)?.max(0.0) } else { edge_margin_mm };
            let mut params = json!({ "min": format!("{min} mm") });
            if let Some(max) = max {
                params["max"] = json!(format!("{max} mm"));
            }
            if method == solidcraft_engine::ThicknessMethod::Ball {
                params["method"] = json!("ball");
            }
            if focus {
                params["focus"] = json!(true);
            }
            if edge_margin > 0.0 {
                params["edge_margin"] = json!(format!("{edge_margin} mm"));
            }
            Some(params)
        }
        // An angle turns the plane about its origin plane's axes, at the same distance.
        StatusSetting::Section { origin_mm, normal, hatch } if id == "angle_x" || id == "angle_y" => {
            let (_, offset, n) = crate::viewport_status::section_coordinates(origin_mm, normal)?;
            let (i, mut turn) = crate::viewport_status::section_turn(n)?;
            turn[usize::from(id == "angle_y")] = scalar(value)?;
            let after = crate::viewport_status::turned_normal(i, turn)?;
            // Turned the way the canonical normal points, so the distance keeps its sign.
            let s = if after.iter().zip(n).map(|(a, b)| a * b).sum::<f64>() < 0.0 { -1.0 } else { 1.0 };
            let after = after.map(|v| v * s);
            let flip = normal.iter().zip(n).map(|(a, b)| a * b).sum::<f64>() < 0.0;
            let mut params = json!({"plane":{"origin":after.map(|v| v * offset),"normal":after},"flip":flip,"hatch":hatch});
            if let Some(plane) = app.session.section.first() {
                params["replace"] = json!(plane.id);
                // A saved section keeps the plane where the edit leaves it; a slice stays one.
                if let Some(name) = crate::dialogs::saved_section_of(app, plane) {
                    params["save"] = json!(name);
                }
                if let Some(t) = app.session.section_slices.get(&plane.id) {
                    params["slice"] = json!(t);
                }
            }
            Some(params)
        }
        StatusSetting::Section { origin_mm, normal, hatch } => {
            let (_, old_offset, n) = crate::viewport_status::section_coordinates(origin_mm, normal)?;
            let mut base = origin_mm.into_iter().zip(n).map(|(o, n)| o - n * old_offset).collect::<Vec<_>>();
            let new_n = if id == "plane" { axis_value(value)? } else { n };
            if id == "plane" {
                // Project the base onto the new plane, preserving the signed offset companion.
                let projection = base.iter().zip(new_n).map(|(o, n)| o * n).sum::<f64>();
                base = base.into_iter().zip(new_n).map(|(o, n)| o - n * projection).collect();
            }
            let flip = normal.iter().zip(n).map(|(a, b)| a * b).sum::<f64>() < 0.0;
            // The plane at its offset along the normal shown, and the plane it moves of several:
            // the one shown, the first on show.
            let offset = if id == "offset" { scalar(value)? } else { old_offset };
            let origin: Vec<f64> = base.iter().zip(new_n).map(|(o, n)| o + n * offset).collect();
            let mut params = json!({"plane":{"origin":origin,"normal":new_n},
                "flip":if id=="flip"{check(value)?}else{flip},"hatch":if id=="hatch"{check(value)?}else{hatch}});
            if let Some(plane) = app.session.section.first() {
                params["replace"] = json!(plane.id);
                // A saved section keeps the plane where the edit leaves it; a slice stays one,
                // its thickness as edited.
                if let Some(name) = crate::dialogs::saved_section_of(app, plane) {
                    params["save"] = json!(name);
                }
                if let Some(t) = app.session.section_slices.get(&plane.id) {
                    params["slice"] = json!(if id == "thickness" { scalar(value)?.max(0.0) } else { *t });
                }
            }
            Some(params)
        }
        StatusSetting::Continuity { .. } => {
            let records = Record::all(app);
            let record = selected(app, &records).filter(|record| record.current())?;
            let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
            let (samples, [gap, angle, curvature, change, rate]) = record.measured_with();
            let samples = if id == "samples" { scalar(value)? } else { samples as f64 };
            let mut params = json!({"add":true,"samples":samples,
                "gap_tolerance_mm":if id=="gap"{scalar(value)?}else{gap},
                "angle_tolerance_deg":if id=="angle"{scalar(value)?}else{angle},
                "curvature_tolerance_per_mm":if id=="curvature"{scalar(value)?*scale}else{curvature},
                "curvature_change_tolerance_per_mm2":if id=="curvature_change"{scalar(value)?*(scale*scale)}else{change},
                "curvature_change_rate_tolerance_per_mm3":if id=="curvature_change_rate"{scalar(value)?*(scale*scale*scale)}else{rate}});
            match (record.search(), record) {
                // Measured with the seam's partner: the whole measurement between the two again.
                (Some(search), _) => {
                    let side = |side: &ContinuitySide| {
                        if side.edges.is_empty() {
                            return json!(side.body);
                        }
                        let edges: Vec<Value> = side.edges.iter().map(|index| json!({ "index": index })).collect();
                        json!({"body":side.body,"edges":edges})
                    };
                    params["between"] = search.bodies.iter().map(side).collect();
                    params["search_mm"] = json!(if id == "search" { scalar(value)? } else { search.search_mm });
                }
                (None, Record::Seam(row)) => {
                    params["body"] = json!(row.body);
                    params["edges"] = json!([{"index":row.edge}]);
                }
                (None, Record::Unmeasured(row)) => {
                    params["body"] = json!(row.body);
                    params["edges"] = json!([{"index":row.edge}]);
                }
                (None, Record::Open(_)) => return None,
            }
            Some(params)
        }
        StatusSetting::Environment | StatusSetting::Isolate { .. } | StatusSetting::ControlNet { .. } => None,
    }
}
fn scalar(value: &DetailValue) -> Option<f64> {
    match value {
        DetailValue::Number { value, .. }
        | DetailValue::Quantity { value, .. }
        | DetailValue::Length { value, .. }
        | DetailValue::SmallLength { value, .. }
        | DetailValue::Slider { value, .. }
        | DetailValue::Angle(value) => Some(*value),
        _ => None,
    }
}
fn check(value: &DetailValue) -> Option<bool> {
    if let DetailValue::Check(value) = value { Some(*value) } else { None }
}
fn axis_value(value: &DetailValue) -> Option<[f64; 3]> {
    if let DetailValue::Axis { value, .. } = value { Some(*value) } else { None }
}

/// The points of the record `id` names, while its geometry still is as measured.
fn target_points<'s>(session: &'s solidcraft_engine::Session, id: &str) -> Option<&'s [cad_values::Vec3]> {
    let unmeasured = session.continuity_unmeasured.iter().zip(session.continuity_unmeasured_details());
    let unmeasured = unmeasured.into_iter().find(|(_, row)| row.current && edge_id(&row.body, row.edge, row.between.as_ref()) == id);
    if let Some((edge, _)) = unmeasured {
        return Some(&edge.points);
    }
    if let Ok((body, edge)) = serde_json::from_str::<(String, usize)>(id) {
        return session.continuity_target_points(&body, edge);
    }
    let seam = session.continuity.iter().zip(session.continuity_details()).find(|(_, row)| row.current && record_id(row) == id);
    if let Some((seam, _)) = seam {
        return Some(&seam.points);
    }
    let open = session.continuity_open.iter().zip(session.continuity_open_details());
    open.into_iter().find(|(_, row)| row.current && Record::Open(Box::new(row.clone())).id() == id).map(|(piece, _)| piece.points.as_slice())
}

pub(crate) fn dispatch(app: &mut SolveApp, ctx: &egui::Context, owner: &str, event: DetailEvent) {
    let Some(effect) = app.session.status_items().into_iter().find(|effect| crate::viewport_status::identity(effect) == owner) else { return };
    match event {
        DetailEvent::Change(id, DetailValue::Choice { selected, .. }) if id == "record" && effect.command == "inspect.continuity" => {
            app.viewport_status.selected_record = Record::all(app).get(selected).map(Record::id);
            app.viewport_status.located_record = None;
        }
        // Whether clicks select the parts drawn: a display setting too.
        DetailEvent::Change(id, DetailValue::Choice { selected, .. })
            if id == "pick" && effect.id == solidcraft_engine::status_items::StatusId::Isolate =>
        {
            if let Err(error) = app.run("view.isolate_others", json!({ "pick": selected == 0 })) {
                app.set_status(error, true);
            }
        }
        // How the view shows what the Isolate hid: a display setting, not the Isolate's own command.
        DetailEvent::Change(id, DetailValue::Choice { selected, .. })
            if id == "show" && effect.id == solidcraft_engine::status_items::StatusId::Isolate =>
        {
            if let Some((_, show, _)) = crate::viewport::ISOLATE_SHOWS.get(selected)
                && let Err(error) = app.run("view.isolate_others", json!({ "show": show }))
            {
                app.set_status(error, true);
            }
        }
        DetailEvent::Change(id, value) => {
            let edited = selected(app, &Record::all(app)).map(|record| (record.id(), record.search().cloned()));
            let Some(params) = edit_params(app, &effect, &id, &value) else { return };
            match app.run(&effect.command, params.clone()) {
                Err(error) => app.set_status(error, true),
                Ok(reply) => {
                    if effect.command == "inspect.continuity" {
                        crate::sketch_tools::between_edited(app, &params, &reply);
                        if let Some((record, search)) = edited {
                            keep_selected(app, &record, search.as_ref());
                        }
                    }
                }
            }
        }
        DetailEvent::Target(id) if effect.command == "inspect.continuity" => {
            let Some(points) = target_points(&app.session, &id) else { return };
            let mut bounds = solidcraft_engine::geom::Aabb3::EMPTY;
            for point in points {
                bounds.add(*point);
            }
            if bounds.is_empty() {
                return;
            }
            let mut camera = app.cam;
            // Beside the card that lists it, which covers the middle of the view.
            let card = solidcraft_ui_registry::rect_of("viewport_status:card");
            let usable = app.universal_panel_frame().and_then(|_| crate::shell::host_usable(app).ok());
            let beside = card.zip(app.viewport.layout.as_ref()).and_then(|(card, layout)| {
                crate::viewport_layout::fit_bounds_beside(camera, &bounds, layout, usable.as_ref(), card, app.view_fov(), 0.7)
            });
            match beside {
                Some(beside) => camera = beside,
                None => camera.fit(&solidcraft_engine::render::view_bounds(&bounds)),
            }
            let params = json!({"camera":{"target":camera.target,"yaw":camera.yaw,"pitch":camera.pitch,"distance":camera.distance,"fov":camera.fov,"roll":camera.roll}});
            if let Err(error) = app.run("view.apply", params) {
                app.set_status(error, true);
            }
            // The seam its settings are edited for, marked where it is limited, its two sides selected.
            let sides = Record::all(app).iter().find(|record| record.id() == id).map(|record| app.session.continuity_faces(&record.sides()));
            app.viewport_status.selected_record = Some(id.clone());
            app.viewport_status.located_record = Some(id);
            if let Some(sides) = sides.filter(|sides| !sides.is_empty())
                && let Err(error) = app.run("select.set", json!({ "items": sides }))
            {
                app.set_status(error, true);
            }
        }
        DetailEvent::Action(id) if id == "copy" && effect.command == "inspect.continuity" => {
            let rows = app.session.continuity_details();
            let open = app.session.continuity_open_details();
            let unmeasured = app.session.continuity_unmeasured_details();
            // The seams alone, as ever; with anything else beside them, each by name.
            let text = if open.is_empty() && unmeasured.is_empty() {
                serde_json::to_string_pretty(&rows)
            } else {
                let mut lists = json!({ "continuity": rows });
                if !open.is_empty() {
                    lists["continuity_open"] = json!(open);
                }
                if !unmeasured.is_empty() {
                    lists["continuity_unmeasured"] = json!(unmeasured);
                }
                serde_json::to_string_pretty(&lists)
            };
            if let Ok(text) = text {
                ctx.copy_text(text.clone());
                app.clipboard_text = Some(text);
            }
        }
        DetailEvent::Action(id) if id == "section_edit" && effect.command == "inspect.section" => {
            let plane = app.session.section.first().map(|plane| plane.id);
            crate::dialogs::edit_section_plane(app, plane);
        }
        DetailEvent::Action(id) if id == "direction_selection" || id == "direction_reverse" => {
            // Taken off zero, so that a zero stays 0 and does not become -0.
            let direction = if id == "direction_reverse" { direction_of(&effect).map(|d| Vec3::ZERO - d) } else { selected_direction(app) };
            let Some(direction) = direction else {
                app.set_status(tr!("ui.details_use_selection_none"), true);
                return;
            };
            if let Some(params) = direction_params(&effect, direction)
                && let Err(error) = app.run(&effect.command, params)
            {
                app.set_status(error, true);
            }
        }
        DetailEvent::Action(_) | DetailEvent::Target(_) => {}
    }
}

pub(crate) fn legacy_description(app: &SolveApp) -> Details {
    let mut details = Details::default();
    if let Some((title, along, rows)) = crate::viewport::analysis_legend_data(app) {
        details.caption = Some(along.map_or_else(|| title.to_owned(), |along| format!("{title}\n{along}")));
        let t = solidcraft_theme::Tokens::get();
        let col = solidcraft_theme::srgb;
        let clip_black = col(t.analysis.thickness_clip[0]);
        let clip_white = col(t.analysis.thickness_clip[1]);
        details.key = rows
            .into_iter()
            .map(|(colour, label, pattern)| {
                let pattern_colour = if pattern && colour == clip_black {
                    Some(clip_white)
                } else if pattern && colour == clip_white {
                    Some(clip_black)
                } else {
                    None
                };
                DetailKey { colour, numeric: label.chars().any(|c| c.is_ascii_digit()), label, pattern, value: String::new(), pattern_colour }
            })
            .collect();
    }
    details
}

/// Counts of measured points below `min_mm` and (when given) above `max_mm` across all shown
/// bodies that have finished measuring.
fn thickness_clipped_counts(app: &SolveApp, min_mm: f64, max_mm: Option<f64>) -> (Option<usize>, Option<usize>) {
    let Ok(st) = app.session.world_state() else { return (None, None) };
    let mut any = false;
    let mut below = 0usize;
    let mut above = 0usize;
    for b in &st.bodies {
        if !app.body_drawn(&b.name) {
            continue;
        }
        let Some(m) = app.session.thickness_kept(b) else { continue };
        if m.skipped.is_some() {
            continue;
        }
        for &t in &m.thickness {
            if t.is_finite() {
                any = true;
                if t < min_mm {
                    below += 1;
                }
                if let Some(max) = max_mm
                    && t > max
                {
                    above += 1;
                }
            }
        }
    }
    if !any {
        return (None, None);
    }
    (Some(below), max_mm.map(|_| above))
}

/// Compatibility placement uses the same description and renderer, never a second painter.
/// Returns the rects the legends take, so the scale bar keeps clear of them (#375).
pub(crate) fn legacy_legends(app: &SolveApp, ui: &mut egui::Ui, viewport: egui::Rect) -> Vec<egui::Rect> {
    let mut descriptions = Vec::new();
    // The Surface Types view's colours, whatever else the view shows (`inspect.surface_types`).
    if let Some(legend) = crate::surface_types_view::legend(app) {
        descriptions.push(("surface_types:legend", legend));
    }
    if !app.preferences.viewport_analysis_status {
        descriptions.push(("analysis:legend", legacy_description(app)));
    }
    if (!app.preferences.viewport_analysis_status || !app.preferences.viewport_status_details) && app.session.continuity_shown() {
        let t = solidcraft_theme::Tokens::get();
        // Best to worst: the curvature-continuous orders share a colour, then a gap between faces.
        let mut classes: Vec<Option<solidcraft_engine::kernel::Continuity>> =
            solidcraft_engine::kernel::Continuity::ALL.into_iter().rev().map(Some).collect();
        classes.push(None);
        let key = classes
            .into_iter()
            .map(|order| DetailKey {
                colour: crate::viewport::continuity_color(&t, order),
                label: solidcraft_ui_text::tr_by_id(crate::sketch_tools::order_class(order)).to_owned(),
                pattern: order.is_none(),
                value: String::new(),
                numeric: false,
                pattern_colour: None,
            })
            .collect();
        descriptions.push(("continuity_legend", Details { key, ..Default::default() }));
    }
    let mut free = crate::shell::workspace_content(app, viewport);
    if let Some(frame) = app.universal_panel_frame() {
        let gap = solidcraft_theme::Tokens::get().space_8;
        for section in &frame.layout.sections {
            let bounds = crate::panel_runtime::egui_rect(section.outer);
            if section.zone == solidcraft_engine::panels::Zone::Left && bounds.intersects(free) {
                free.min.x = (bounds.right() + gap).clamp(free.left(), free.right());
            }
        }
    }
    let mut placed = Vec::new();
    for (id, description) in descriptions {
        if let Some(rect) = legacy_legend(app, ui, free, id, &description) {
            placed.push(rect);
            free.max.y = (rect.top() - solidcraft_theme::Tokens::get().space_8).max(free.top());
        }
    }
    placed
}

fn legacy_legend(_app: &SolveApp, ui: &mut egui::Ui, free: egui::Rect, id: &str, description: &Details) -> Option<egui::Rect> {
    if description.key.is_empty() {
        return None;
    }
    let t = solidcraft_theme::Tokens::get();
    let container = crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::ViewportStatus);
    let result = container
        .area(egui::Id::unique(id))
        .order(egui::Order::Background)
        .movable(false)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(free.left_bottom() + egui::vec2(t.space_12, -t.space_12))
        .show(ui.ctx(), |ui| {
            let frame = container.frame(ui.ctx(), t.overlay, crate::frame::Side::Left).inner_margin(t.space_8);
            container.show_frame(ui, frame, free, |ui| {
                crate::ui_kit::details(ui, id, description, free.height() * 0.6, None);
            });
        });
    crate::scenario::publish_target(id, result.response.rect);
    Some(result.response.rect)
}
