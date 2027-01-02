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
    schema::{section::SectionReference, surface_analysis::ZebraPattern},
    status_details::ContinuityDetail,
    status_items::{StatusItem, StatusSetting},
};

pub(crate) mod pick;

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
    json!([row.body, row.edge]).to_string()
}
fn record_label(row: &ContinuityDetail) -> String {
    msg!("ui.details_seam", body = &row.body, edge = &row.edge.to_string()).tr()
}
fn selected<'a>(app: &SolveApp, rows: &'a [ContinuityDetail]) -> Option<&'a ContinuityDetail> {
    app.viewport_status.selected_record.as_ref().and_then(|id| rows.iter().find(|row| record_id(row) == *id)).or_else(|| rows.first())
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
    if let Some(details) = pick::details(app, effect) {
        return details;
    }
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
        if pick::available(app, effect) && app.viewport.inspect_pick.is_none() {
            details.setting_actions.push(("direction_pick".into(), tr!("inspect_pick.start").into()));
            if matches!(effect.setting, StatusSetting::Overhang { .. }) {
                details.setting_actions.push(("overhang_report".into(), tr!("inspect_pick.report").into()));
            }
        }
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
    let rows = app.session.continuity_details();
    let Some(row) = selected(app, &rows) else { return };
    details.caption = Some(tr(msg!("ui.details_continuity_caption")));
    let index = rows.iter().position(|other| record_id(other) == record_id(row)).unwrap_or(0);
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    details.settings = vec![
        field("record", "ui.details_edit_seam", DetailValue::Choice { selected: index, options: rows.iter().map(record_label).collect() }),
        field("gap", "ui.details_gap", length(app, row.gap_tolerance_mm)),
        field("angle", "ui.details_angle", DetailValue::Angle(row.angle_tolerance_deg)),
        field("curvature", "ui.details_curvature", number(row.curvature_tolerance_per_mm / scale, 0.0, 1e9 / scale, &format!(" /{unit}"))),
        field("samples", "ui.details_samples", number(row.samples as f64, 3.0, 257.0, "")),
    ];
    for setting in details.settings.iter_mut().skip(1) {
        setting.enabled = row.current;
    }
    if !row.current {
        details.caption = Some(tr(msg!("ui.details_continuity_stale")));
    }
    let t = solidcraft_theme::Tokens::get();
    for (label, colour, count) in [
        ("ui.details_smooth", t.continuity[0], rows.iter().filter(|s| s.verdict == V::Smooth).count()),
        ("ui.details_jump", t.continuity[1], rows.iter().filter(|s| s.verdict == V::CurvatureJump).count()),
        ("ui.details_sharp_gap", t.continuity[2], rows.iter().filter(|s| matches!(s.verdict, V::Sharp | V::Gap)).count()),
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
    details.findings_title = tr(msg!("ui.details_worst_seams"));
    details.findings_count = Some(rows.len().to_string());
    let mut findings: Vec<_> = rows.iter().collect();
    findings.sort_by(|a, b| {
        b.verdict.cmp(&a.verdict).then_with(|| b.gap_mm.total_cmp(&a.gap_mm)).then_with(|| b.normal_angle_deg.total_cmp(&a.normal_angle_deg))
    });
    details.findings = findings
        .into_iter()
        .map(|row| {
            let value = match row.verdict {
                V::Gap => format!("G0 {}", crate::prefs::show_mm(app, row.gap_mm, 1)),
                V::Sharp => format!("G1 {}°", row.normal_angle_deg),
                V::CurvatureJump => format!("G2 {} /{unit}", row.curvature_jump_per_mm / scale),
                V::Smooth => format!("G2 {} /{unit}", row.curvature_jump_per_mm / scale),
            };
            DetailFinding { id: record_id(row), label: record_label(row), value, warning: row.verdict != V::Smooth, target: row.current }
        })
        .collect();
    details.actions.push(("copy".into(), tr(msg!("ui.details_copy_list"))));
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
    reference_direction(app, sel).map(|(_, direction)| direction)
}

fn reference_direction(app: &SolveApp, sel: &Sel) -> Option<(Vec3, Vec3)> {
    // A short arc can look straight to the chord check in picked_axis. Use its
    // exact axis first, oriented the same way as other round picks.
    if let Sel::Edge { body, index, point } = sel
        && let Some(part) = crate::open_meshing::session_world(&app.session).body(body)
        && !part.body.is_mesh()
        && let solidcraft_kernel::EdgeCurveKind::Circle { axis, .. } = part.body.edge_curve_kind(*index)
    {
        return Some((*point, solidcraft_engine::doc::construct::canonical_dir(*axis)));
    }
    match sel {
        // A part's origin plane picked by its Browser row counts while the part's Origin folder is
        // off, as its origin axes do.
        Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(&app.session, name, *feature)
            .or_else(|| {
                let origin = feature.is_none() && app.session.doc.find_feature(name).is_none();
                origin.then(|| app.session.origin_plane(name)).flatten()
            })
            .map(|plane| (plane.origin, plane.normal())),
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).or_else(|| crate::dialogs::axis_of(app, sel)),
        _ => crate::dialogs::picked_axis(app, sel),
    }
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
            // A limit not edited here goes back as it was given, so one from a parameter still follows it.
            let kept = app.session.thickness_limit_expressions();
            let limit = |i: usize, key: &str, value: f64| {
                kept.get(i).copied().flatten().filter(|_| id != key).map_or_else(|| format!("{value} mm"), str::to_string)
            };
            let mut params = json!({ "min": limit(0, "min", min) });
            if let Some(max) = max {
                params["max"] = json!(limit(1, "max", max));
            }
            if method == solidcraft_engine::ThicknessMethod::Ball {
                params["method"] = json!("ball");
            }
            if focus {
                params["focus"] = json!(true);
            }
            if edge_margin > 0.0 || (id != "edge_margin" && kept[2].is_some()) {
                params["edge_margin"] = json!(limit(2, "edge_margin", edge_margin));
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
                    if let Some(over) = crate::dialogs::saved_plane_of(app, &name, plane.id) {
                        params["save_plane"] = json!(over);
                    }
                    params["save"] = json!(name);
                }
                if let Some(t) = app.session.section_slices.get(&plane.id) {
                    params["slice"] = json!(t);
                }
                keep_following(app, plane.id, None, &mut params);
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
                    if let Some(over) = crate::dialogs::saved_plane_of(app, &name, plane.id) {
                        params["save_plane"] = json!(over);
                    }
                    params["save"] = json!(name);
                }
                if let Some(t) = app.session.section_slices.get(&plane.id) {
                    params["slice"] = json!(if id == "thickness" { scalar(value)?.max(0.0) } else { *t });
                }
                // Distance and Plane move the cut; the other fields leave it where it is.
                let flipped = (id == "flip").then(|| check(value)).flatten().is_some_and(|on| on != flip);
                keep_following(app, plane.id, (!matches!(id, "offset" | "plane")).then_some(flipped), &mut params);
            }
            Some(params)
        }
        StatusSetting::Continuity { .. } => {
            let rows = app.session.continuity_details();
            let row = selected(app, &rows).filter(|row| row.current)?;
            let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
            let samples = if id == "samples" { scalar(value)? } else { row.samples as f64 };
            Some(json!({"body":row.body,"edges":[{"index":row.edge}],"add":true,"samples":samples,
                "gap_tolerance_mm":if id=="gap"{scalar(value)?}else{row.gap_tolerance_mm},
                "angle_tolerance_deg":if id=="angle"{scalar(value)?}else{row.angle_tolerance_deg},
                "curvature_tolerance_per_mm":if id=="curvature"{scalar(value)?*scale}else{row.curvature_tolerance_per_mm}}))
        }
        StatusSetting::Environment | StatusSetting::Isolate { .. } | StatusSetting::ControlNet { .. } => None,
    }
}
/// A saved section's plane that follows a face or a construction plane goes on following it:
/// saving without `follow` would fix the cut in world space. `stays` says the edit leaves the
/// plane where it is, so the offset stays as typed (and follows its parameters), and whether it
/// turns over. A plane the card moved is taken where `params` puts it.
fn keep_following(app: &SolveApp, id: u64, stays: Option<bool>, params: &mut Value) {
    let Some(&(saved, plane)) = app.session.section_sources.get(&id) else { return };
    let Some(attached) = app.session.saved_section_plane(saved, plane).and_then(|p| p.attachment.as_ref()) else { return };
    let pick = SectionReference::Saved { saved, plane };
    params["follow"] = json!(pick);
    // With the support gone the command refuses, as the Section Analysis dialog does.
    let Some(flipped) = stays else { return };
    let Some((_, frame)) = app.session.section_support(&pick) else { return };
    let Some((base, pivot)) = attached.placed(&frame) else { return };
    params["plane"] = json!({"origin": base.origin, "normal": base.normal()});
    params["x_direction"] = json!(base.x);
    params["offset"] = json!(attached.offset);
    params["flip"] = json!(attached.flip != flipped);
    if let Some(pivot) = pivot {
        params["pivot"] = json!(pivot);
    }
}

fn scalar(value: &DetailValue) -> Option<f64> {
    match value {
        DetailValue::Number { value, .. } | DetailValue::Length { value, .. } | DetailValue::Slider { value, .. } | DetailValue::Angle(value) => {
            Some(*value)
        }
        _ => None,
    }
}
fn check(value: &DetailValue) -> Option<bool> {
    if let DetailValue::Check(value) = value { Some(*value) } else { None }
}
fn axis_value(value: &DetailValue) -> Option<[f64; 3]> {
    if let DetailValue::Axis { value, .. } = value { Some(*value) } else { None }
}

pub(crate) fn dispatch(app: &mut SolveApp, ctx: &egui::Context, owner: &str, event: DetailEvent) {
    let Some(effect) = app.session.status_items().into_iter().find(|effect| crate::viewport_status::identity(effect) == owner) else { return };
    if pick::dispatch(app, &effect, &event) {
        ctx.request_repaint();
        return;
    }
    match event {
        DetailEvent::Change(id, DetailValue::Choice { selected, .. }) if id == "record" && effect.command == "inspect.continuity" => {
            app.viewport_status.selected_record = app.session.continuity_details().get(selected).map(record_id);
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
            if let Some(params) = edit_params(app, &effect, &id, &value)
                && let Err(error) = app.run(&effect.command, params)
            {
                app.set_status(error, true);
            }
        }
        DetailEvent::Target(id) if effect.command == "inspect.continuity" => {
            let Some((body, edge)) = serde_json::from_str::<(String, usize)>(&id).ok() else { return };
            let Some(points) = app.session.continuity_target_points(&body, edge) else { return };
            let mut bounds = solidcraft_engine::geom::Aabb3::EMPTY;
            for point in points {
                bounds.add(*point);
            }
            if bounds.is_empty() {
                return;
            }
            let mut camera = app.cam;
            camera.fit(&solidcraft_engine::render::view_bounds(&bounds));
            let params = json!({"camera":{"target":camera.target,"yaw":camera.yaw,"pitch":camera.pitch,"distance":camera.distance,"fov":camera.fov,"roll":camera.roll}});
            if let Err(error) = app.run("view.apply", params) {
                app.set_status(error, true);
            }
        }
        DetailEvent::Action(id) if id == "overhang_report" && effect.command == "inspect.overhang" => {
            // The standalone report has its own defaults. Supply the entire live setting,
            // including the tolerance and the unrounded vector, as for an angle edit.
            let Some(params) = direction_of(&effect).and_then(|v| direction_params(&effect, v)) else { return };
            match app.run("inspect.overhang.report", params) {
                Ok(report) => {
                    let text = report.to_string();
                    ctx.copy_text(text.clone());
                    app.clipboard_text = Some(text);
                }
                Err(error) => app.set_status(error, true),
            }
        }
        DetailEvent::Action(id) if id == "copy" && effect.command == "inspect.continuity" => {
            let rows = app.session.continuity_details();
            if let Ok(text) = serde_json::to_string_pretty(&rows) {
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
    if let Some(legend) = crate::weld_check_view::legend(app) {
        descriptions.push((crate::weld_check_view::LEGEND, legend));
    }
    if !app.preferences.viewport_analysis_status {
        descriptions.push(("analysis:legend", legacy_description(app)));
    }
    if (!app.preferences.viewport_analysis_status || !app.preferences.viewport_status_details) && !app.session.continuity.is_empty() {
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

/// Keep that the button of `row` of legend `id` was pressed, for [`clicked_row`].
pub(crate) fn keep_click(ctx: &egui::Context, id: &str, row: String) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(format!("{id}:clicked")), row));
}

/// The row of legend `id` whose button was pressed this frame, told once.
pub(crate) fn clicked_row(ctx: &egui::Context, id: &str) -> Option<String> {
    ctx.data_mut(|data| data.remove_temp::<String>(egui::Id::unique(format!("{id}:clicked"))))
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
                for event in crate::ui_kit::details(ui, id, description, free.height() * 0.6, None) {
                    if let DetailEvent::Target(row) | DetailEvent::Action(row) = event {
                        keep_click(ui.ctx(), id, row);
                    }
                }
            });
        });
    crate::scenario::publish_target(id, result.response.rect);
    Some(result.response.rect)
}
