//! The Cable Route tool's form. The controller owns picks, preview and the Apply
//! transaction. Display the engine's reached poses, not an extrapolation to the
//! requested motion, and never treat missing interference verdicts as clearance.

use crate::cable_route::{CableDraft, Pick};
use crate::dialogs::tool_body::{ToolBody, desktop_fields};
use crate::i18n::tr_diagnostic;
use crate::prefs::format_length;
use crate::tool_form::{Accessory, Control, Field, Numeric};
use serde_json::Value;
use solidcraft_engine::{Session, schema::route_check::MAX_ANCHORS};
use solidcraft_ui_intent::form::CardDelete;

pub(crate) fn show(app: &mut crate::SolveApp, ui: &mut egui::Ui) {
    let Some(d) = &mut app.cable_route else { return };
    let session = &app.session;
    let units = &session.doc.units;
    let decimals = app.preferences.length_decimals;
    desktop_fields(ui, |host| {
        let mut controls = Controls::new(d);
        let cut_length = d.cut_length;
        host.show(fields(d, &mut controls, units, decimals));
        if d.cut_length != cut_length {
            d.length_edited();
        }
        controls.commit(d);
        if d.flexible && !d.pulls.is_empty() {
            pull(host, d);
        }
        if let Some(error) = &d.error {
            host.show([Field::error_status("cable_error", &tr_diagnostic(error))]);
        }
        if d.busy {
            host.show([Field::status("cable_busy", tr!("ui.cable.busy"))]);
        } else {
            if let Some(length) = d.length_mm {
                host.show([Field::value("length", tr!("ui.length"), &format_length(length, units, decimals))]);
            }
            if let Some(report) = &d.report {
                diagnostics(host, report, units, decimals, None);
            }
        }
        if !d.anchors.is_empty() && host.expanded("anchor_settings", tr!("ui.cable.anchor_settings"), d.anchors.iter().any(|a| a.point.is_none())) {
            anchors(host, d, units, decimals);
        }
        if host.expanded("motion", tr!("ui.cable.motion"), false) {
            motion(host, d, session, decimals);
        }
    });
}

/// Per-presentation form buffers. An absent dimension stays absent until its
/// toggle is pressed; in particular the minimum is never a presumed safety rule.
pub(crate) struct Controls {
    points: String,
    edge: String,
    pick_points: bool,
    clear_points: bool,
    pick_edge: bool,
    clear_edge: bool,
    diameter: bool,
    limit: bool,
    virtual_round: bool,
}

impl Controls {
    pub(crate) fn new(d: &CableDraft) -> Self {
        let points = match (d.pick, d.anchors.len()) {
            (Pick::Replace(i), _) => tr!("ui.cable.replace", number = &i.saturating_add(1).to_string()),
            (_, 0) => tr!("ui.cable.pick_start").to_owned(),
            (_, 1) => tr!("ui.cable.pick_end").to_owned(),
            (_, n) => tr!("ui.cable.add", count = &n.to_string()),
        };
        Self {
            points,
            edge: String::new(),
            pick_points: false,
            clear_points: false,
            pick_edge: false,
            clear_edge: false,
            diameter: d.od.is_some(),
            limit: d.min_bend_radius.is_some(),
            virtual_round: d.virtual_radius.is_some(),
        }
    }

    fn commit(self, d: &mut CableDraft) {
        if self.diameter && d.od.is_none() {
            d.od = Some(4.0);
        }
        if self.limit != d.min_bend_radius.is_some() {
            d.min_bend_radius = self.limit.then_some(10.0);
        }
        if self.virtual_round != d.virtual_radius.is_some() {
            d.virtual_radius = self.virtual_round.then_some(5.0);
        }
        if self.clear_edge {
            d.clear_guide();
        } else if self.pick_points {
            d.pick = if matches!(d.pick, Pick::Point | Pick::Replace(_)) { Pick::None } else { Pick::Point };
        } else if self.pick_edge && d.flexible {
            d.pick = if d.pick == Pick::Guide { Pick::None } else { Pick::Guide };
        } else if !d.flexible && d.pick == Pick::Guide {
            d.pick = Pick::None;
        }
    }
}

fn edge_label(edge: &Value, units: &str, decimals: u8) -> Option<String> {
    let edge = edge.get("guide").unwrap_or(edge);
    let part = edge.get("occurrence")?.as_str()?;
    let radius = format_length(edge.get("radius")?.as_f64()?, units, decimals);
    Some(tr!("ui.cable.edge_read", part = part, radius = &radius))
}

/// A saved cable can have one explicit length per span, including zero, and
/// their sum can exceed the command's limit on a *new* cut. Opening the panel
/// must not clamp that sum and silently redistribute stock across the spans.
fn dimension<'a>(label: &'a str, value: &'a mut f64, units: &'a str, decimals: u8) -> Numeric<'a> {
    let bounds = value.min(0.000001)..=value.max(1e7_f64.next_down());
    Numeric::BoundedLength(label, value, units, decimals, bounds, 0.1)
}

/// Shared by the live form and the command's input registration.
pub(crate) fn fields<'a>(d: &'a mut CableDraft, controls: &'a mut Controls, units: &'a str, decimals: u8) -> Vec<Field<'a>> {
    let flexible = d.flexible;
    let picking = matches!(d.pick, Pick::Point | Pick::Replace(_));
    let guiding = d.pick == Pick::Guide;
    let hint = match d.pick {
        Pick::Guide => tr!("ui.cable.edge_hint"),
        Pick::Point if d.anchors.len() >= 2 => tr!("ui.cable.insert_hint"),
        Pick::None if d.anchors.len() >= 2 && flexible => tr!("ui.cable.pull_hint"),
        Pick::None if d.anchors.len() >= 2 => tr!("ui.cable.path_hint"),
        _ => tr!("ui.cable.points_hint"),
    };
    let mut rows = vec![
        Field::binary("flexible", "", &mut d.flexible, [tr!("ui.cable.path"), tr!("ui.cable.flexible")]).target("cable:flexible"),
        Field::control(
            "anchors",
            Control::Pick {
                label: tr!("ui.cable.anchors"),
                text: &controls.points,
                active: picking,
                filled: false,
                tip: tr!("ui.cable.points_hint"),
                clear_tip: "",
                handles: ["cable:anchors", ""],
                pick: &mut controls.pick_points,
                clear: &mut controls.clear_points,
            },
        )
        .enabled(picking || d.anchors.len() < MAX_ANCHORS),
        Field::hint("pick_hint", hint),
    ];
    if flexible {
        rows.push(Field::numeric("cut_length", dimension(tr!("ui.cable.cut"), &mut d.cut_length, units, decimals)).target("cable:cut_length"));
    }
    if let Some(od) = &mut d.od {
        rows.push(Field::numeric("od", dimension(tr!("ui.diameter"), od, units, decimals)).target("cable:od"));
    } else {
        // An existing path may not specify stock. Don't invent a diameter on rename.
        rows.push(Field::toggle("add_diameter", tr!("ui.diameter"), &mut controls.diameter).target("cable:add_diameter"));
    }
    rows.push(Field::toggle("limit", tr!("ui.cable.limit"), &mut controls.limit).target("cable:limit"));
    if let Some(radius) = &mut d.min_bend_radius {
        rows.push(Field::numeric("min_bend_radius", dimension(tr!("ui.radius"), radius, units, decimals)).target("cable:min_bend_radius"));
    }
    if flexible {
        let saved = d.guide.as_ref().and_then(|v| v.get("state")).and_then(Value::as_str);
        let guide = if guiding { d.hover.as_ref().or(d.guide.as_ref()) } else { d.guide.as_ref() };
        controls.edge = guide.and_then(|v| edge_label(v, units, decimals)).unwrap_or_else(|| tr!("ui.cable.pick_edge").to_owned());
        rows.push(Field::control(
            "guide",
            Control::Pick {
                label: tr!("ui.cable.guide"),
                text: &controls.edge,
                active: guiding,
                // A failed pick is still a choice to discard, even without a resolved edge.
                filled: d.guide.is_some(),
                tip: tr!("ui.cable.edge_hint"),
                clear_tip: tr!("ui.clear"),
                handles: ["cable:guide", "cable:guide:clear"],
                pick: &mut controls.pick_edge,
                clear: &mut controls.clear_edge,
            },
        ));
        if saved == Some("broken") {
            rows.push(Field::warning("guide_broken", tr!("ui.cable.guide_missing")));
        } else if saved.is_some() && !guiding {
            rows.push(Field::hint("saved_guide", tr!("ui.cable.repick")));
        }
        if guiding || (saved.is_none() && (d.guide.is_some() || d.virtual_radius.is_some())) {
            rows.push(Field::toggle("virtual_round", tr!("ui.cable.virtual_round"), &mut controls.virtual_round).target("cable:virtual_round"));
            if let Some(radius) = &mut d.virtual_radius {
                rows.push(
                    Field::numeric("virtual_radius", Numeric::BoundedLength(tr!("ui.radius"), radius, units, decimals, 0.000001..=1e6, 0.1))
                        .target("cable:virtual_radius"),
                );
            }
            rows.push(Field::toggle("flip", tr!("ui.cable.flip"), &mut d.flip).target("cable:flip"));
        }
    }
    rows.push(Field::text("name", tr!("Name"), &mut d.name, "").target("cable:name"));
    rows.push(Field::toggle("body", tr!("ui.cable.body"), &mut d.body).enabled(!d.has_body).target("cable:body"));
    rows
}

fn pull(host: &mut impl ToolBody, d: &mut CableDraft) {
    let (mut pin, mut reset) = (false, false);
    let buttons = vec![
        ("cable:pin", tr!("ui.cable.pin"), d.can_apply() && d.anchors.len() < MAX_ANCHORS, &mut pin),
        ("cable:reset", tr!("ui.cable.reset"), true, &mut reset),
    ];
    host.show([Field::control("pull", Control::Actions { buttons }).with_help(tr!("ui.cable.pin_help"))]);
    if pin {
        d.pin();
    } else if reset {
        d.undo_pull();
    }
}

pub(crate) fn anchors(host: &mut impl ToolBody, d: &mut CableDraft, units: &str, decimals: u8) {
    let count = d.anchors.len();
    let mut remove = None;
    for (i, a) in d.anchors.iter_mut().enumerate() {
        let part = if a.point.is_none() {
            tr!("ui.cable.broken")
        } else if a.path.is_empty() {
            tr!("ui.cable.root")
        } else {
            &a.label
        };
        let title = tr!("ui.cable.anchor", number = &(i + 1).to_string(), part = part);
        let (mut replace, mut delete, mut directed) = (false, false, a.direction.is_some());
        let replacing = d.pick == Pick::Replace(i);
        let interior = i > 0 && i + 1 < count;
        let rounded = a.round;
        let id = format!("cable:anchor:{i}");
        let target = format!("{id}:replace");
        let mut rows = vec![];
        let position;
        if let Some(p) = a.point {
            position = [p.x, p.y, p.z].map(|v| format_length(v, units, decimals)).join(", ");
            rows.push(Field::value("position", tr!("Position"), &position));
        } else {
            rows.push(Field::warning("missing", tr!("ui.cable.missing")));
        }
        rows.push(Field::action("replace", if replacing { tr!("ui.cancel") } else { tr!("Replace") }, true, &mut replace).target(&target));
        if d.flexible {
            if interior {
                rows.push(Field::toggle("slides", tr!("ui.cable.slides"), &mut a.slides));
            }
            rows.push(Field::toggle("direction", tr!("ui.cable.direction"), &mut directed));
            if let Some([x, y, z]) = &mut a.direction {
                rows.push(Field::hint("direction_hint", tr!("ui.cable.direction_hint")));
                for (id, label, value) in [("x", tr!("X"), x), ("y", tr!("Y"), y), ("z", tr!("Z"), z)] {
                    rows.push(Field::numeric(id, Numeric::Number(label, value, -1e7..=1e7, 0.01, "")));
                }
            }
        } else if interior {
            rows.push(Field::toggle("round", tr!("ui.cable.round"), &mut a.round));
            if rounded && let Some(radius) = &mut a.radius {
                rows.push(Field::numeric("radius", dimension(tr!("ui.radius"), radius, units, decimals)));
            }
        }
        host.show([Field::reference_card(&id, &title, "component", a.point.is_none(), rows).with_card_delete(CardDelete {
            tooltip: tr!("ui.delete"),
            target: &format!("{id}:remove"),
            clicked: &mut delete,
        })]);
        if d.flexible && directed != a.direction.is_some() {
            a.direction = directed.then_some([1.0, 0.0, 0.0]);
        }
        if a.round != rounded {
            a.radius = a.round.then_some(a.radius.unwrap_or(5.0));
        }
        if replace {
            d.pick = if replacing { Pick::None } else { Pick::Replace(i) };
        }
        if delete {
            remove = Some(i);
        }
    }
    if let Some(i) = remove {
        d.remove(i);
    }
}

fn motion(host: &mut impl ToolBody, d: &mut CableDraft, session: &Session, decimals: u8) {
    let units = &session.doc.units;
    let previous = (d.joint, d.from, d.to, d.samples);
    let drivable = crate::joint_symbols::drivable(session);
    let joints: Vec<_> = session.doc.assembly.joints.iter().filter(|j| drivable.contains(&j.id)).collect();
    let names: Vec<_> = joints.iter().map(|j| crate::dialogs_assembly::joint_choice(&j.name, j.kind)).collect();
    let labels: Vec<_> = std::iter::once(tr!("ui.cable.current")).chain(names.iter().map(String::as_str)).collect();
    let mut selected = joints.iter().position(|j| Some(j.id) == d.joint).map_or(0, |i| i + 1);
    host.show([Field::choice("joint", tr!("cmd.joint_create"), &mut selected, &labels).target("cable:joint")]);
    let joint = selected.checked_sub(1).and_then(|i| joints.get(i));
    d.joint = joint.map(|j| j.id);
    if let Some(joint) = joint {
        let range = |label, value| {
            if joint.kind.is_angle(0) {
                Numeric::Number(label, value, -1e7..=1e7, 1.0, "°")
            } else {
                Numeric::BoundedLength(label, value, units, decimals, -1e7..=1e7, 0.1)
            }
        };
        let mut samples = d.samples as i64;
        host.show([
            Field::numeric("from", range(tr!("From"), &mut d.from)).target("cable:from"),
            Field::numeric("to", range(tr!("To"), &mut d.to)).target("cable:to"),
            Field::numeric("samples", Numeric::Integer(tr!("ui.details_samples"), &mut samples, 2..=500, "")).target("cable:samples"),
        ]);
        d.samples = samples.clamp(2, 500) as usize;
    }
    let parts_changed = d.flexible && parts(host, session, &mut d.against);
    if parts_changed || (d.joint, d.from, d.to, d.samples) != previous {
        d.motion = None;
        d.motion_error = None;
    }
    let mut run = false;
    let ready = d.can_apply();
    host.show([Field::action("check", tr!("ui.cable.check"), ready, &mut run).target("cable:check")]);
    if run {
        d.check_motion();
    }
    if let Some(error) = &d.motion_error {
        host.show([Field::error_status("motion_error", &tr_diagnostic(error))]);
    } else if let Some(report) = &d.motion {
        let samples = if d.joint.is_some() { d.samples } else { 1 };
        let check_parts = d.flexible && !d.against.is_empty();
        diagnostics(host, report, units, decimals, Some((samples, check_parts)));
    }
}

/// Match the displayed choice to an occurrence, never to a component name:
/// two placements of the same part can have different interference results.
fn parts(host: &mut impl ToolBody, session: &Session, against: &mut Vec<u64>) -> bool {
    let occurrences = &session.doc.occurrences;
    let options: Vec<_> = session
        .doc
        .active_occurrences()
        .filter(|o| !against.contains(&o.id))
        .map(|o| (o.id, format!("{} · #{}", o.name, o.id), format!("cable:part:{}", o.id)))
        .collect();
    let mut chosen = String::new();
    host.show([Field::accessory(
        "parts",
        Accessory::FilteredChoice {
            label: tr!("cmd.inspect_interference"),
            value: &mut chosen,
            placeholder: tr!("ui.cable.add_part"),
            options: options.iter().map(|(_, name, target)| (name.as_str(), target.as_str())).collect(),
            pending: None,
            font_preview: None,
            highlighted: &mut None,
        },
    )
    .enabled(!options.is_empty())
    .target("cable:parts")]);
    let mut changed = false;
    if let Some((id, _, _)) = options.iter().find(|(_, name, _)| *name == chosen) {
        against.push(*id);
        changed = true;
    }
    against.retain(|id| {
        let name = occurrences.iter().find(|o| o.id == *id).map_or("", |o| o.name.as_str());
        let handle = format!("cable:part:{id}:remove");
        let mut remove = false;
        host.show([Field::accessory(
            &handle,
            Accessory::Removable { label: &format!("{name} · #{id}"), summary: "", tip: tr!("ui.clear"), remove: &mut remove },
        )
        .target(&handle)]);
        changed |= remove;
        !remove
    });
    changed
}

fn entries<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// The viewport and panel number anchors, spans and samples from one.
fn number(v: &Value) -> String {
    v.as_u64().map_or_else(|| "—".to_owned(), |i| i.saturating_add(1).to_string())
}

fn diagnostics(host: &mut impl ToolBody, report: &Value, units: &str, decimals: u8, motion: Option<(usize, bool)>) {
    let length = |v: &Value| v.as_f64().map_or_else(|| "—".to_owned(), |mm| format_length(mm, units, decimals));
    let count = report["samples"].as_u64().unwrap_or_default();
    let mut incomplete = count == 0
        || !report["stopped_at"].is_null()
        || !report["stopped_by_loop"].is_null()
        || !report["stopped_by_contact"].is_null()
        || !entries(report, "unmoved").is_empty();
    // A clamped joint can produce every sample without reaching the requested
    // range. A target without bodies can likewise leave other pairs decidable.
    let warnings = entries(report, "warnings");
    if !warnings.is_empty() {
        incomplete = true;
        if let Some(why) = warnings.iter().find_map(Value::as_str) {
            host.show([Field::warning("coverage", &tr_diagnostic(why))]);
        }
    }
    if let Some(routed) = report["routed_mm"].as_array() {
        incomplete |= routed.len() as u64 != count || routed.iter().any(Value::is_null);
    }
    if let Some((requested, _)) = motion {
        incomplete |= count != requested as u64;
        host.show([Field::status(
            "reached",
            &tr!(
                "ui.cable.reach",
                count = &count.to_string(),
                min = &length(&report["length"]["min_mm"]),
                max = &length(&report["length"]["max_mm"])
            ),
        )]);
    }
    let stop = number(&report["stopped_at"]);
    if let Some(joint) = report.pointer("/stopped_by_loop/joint").and_then(Value::as_str) {
        host.show([Field::warning("loop", &tr!("trace.stopped_by_loop", sample = &stop, joint = joint))]);
    } else if let Some(contact) = report.get("stopped_by_contact").filter(|c| c.is_object()) {
        let a = contact["a"].as_str().unwrap_or_default();
        let b = contact["b"].as_str().unwrap_or_default();
        host.show([Field::warning("contact", &tr!("trace.stopped_by_contact", sample = &stop, a = a, b = b))]);
    }
    if let Some(reason) = entries(report, "unmoved").first().and_then(|v| v["reason"].as_str()) {
        host.show([Field::warning("unmoved", &tr!("ui.cable.unmoved", reason = &tr_diagnostic(reason)))]);
    }
    if let Some(bend) = report.get("path_bend_risk") {
        host.show([Field::warning(
            "path_risk",
            &tr!(
                "ui.cable.path_risk",
                sample = &number(&bend["sample"]),
                anchor = &number(&bend["anchor"]),
                radius = &length(&bend["radius_mm"]),
                limit = &length(&bend["min_bend_radius_mm"])
            ),
        )]);
    }
    if let Some(row) = entries(&report["rounded"], "samples").iter().find(|row| row["result"] != "fits") {
        incomplete = true;
        host.show([Field::warning("corner", &tr!("ui.cable.corner", sample = &number(&row["sample"])))]);
    }
    if let Some(turn) = entries(report, "turns").iter().find(|turn| turn["folds"] == true) {
        host.show([Field::warning("fold", &tr!("ui.cable.fold", anchor = &number(&turn["anchor"])))]);
    }
    if let Some(shape) = report.get("shape") {
        let samples = entries(shape, "samples");
        incomplete |= samples.len() as u64 != count;
        if let Some(failed) = samples.iter().find(|s| s["result"] != "solved") {
            incomplete = true;
            let sample = number(&failed["sample"]);
            let why = match failed["result"].as_str() {
                Some("too_short") => tr!("ui.cable.short", sample = &sample, deficit = &length(&failed["deficit_mm"])),
                Some("straightened") => tr!("ui.cable.taut", sample = &sample, anchor = &number(&failed["anchor"])),
                Some("wall_refused") => tr_diagnostic(failed["reason"].as_str().unwrap_or(tr!("ui.cable.incomplete"))),
                _ => tr!("ui.cable.unsolved", sample = &sample),
            };
            host.show([Field::error_status("shape_failure", &why)]);
        }
        if shape["followed_accepted"] == false {
            incomplete = true;
            host.show([Field::warning("cold", tr!("ui.cable.cold"))]);
        }
        let bend = &shape["tightest"];
        if bend.is_object() {
            let radius = length(&bend["radius_mm"]);
            if motion.is_some() {
                host.show([Field::status(
                    "bend",
                    &tr!("ui.cable.bend", radius = &radius, span = &number(&bend["span"]), sample = &number(&bend["sample"])),
                )]);
            } else {
                host.show([Field::value("tightest", tr!("ui.cable.tightest"), &radius)]);
            }
        }
        if let Some(below) = shape["poses_below_radius"].as_u64().filter(|n| *n > 0) {
            host.show([Field::warning("below", &tr!("ui.cable.below", limit = &length(&shape["min_bend_radius_mm"]), count = &below.to_string()))]);
        }
        if let Some(sample) = shape.pointer("/self_contact/sample") {
            host.show([Field::warning("self_contact", &tr!("ui.cable.self_contact", sample = &number(sample)))]);
        }
        if let Some(wall) = shape["wall"].as_array() {
            let contacts = wall.iter().filter(|pose| pose["result"] == "contact").count();
            incomplete |= wall.len() as u64 != count || wall.iter().any(|pose| !matches!(pose["result"].as_str(), Some("contact" | "free")));
            host.show([Field::status("guide_contacts", &tr!("ui.cable.guide_contacts", count = &contacts.to_string()))]);
        }
    }
    if let Some((_, true)) = motion {
        incomplete |= !report["shape"].is_object();
        incomplete |= !interference(host, &report["solved_interference"], count, !incomplete);
    }
    if incomplete {
        host.show([Field::warning("incomplete", tr!("ui.cable.incomplete"))]);
    }
}

/// One real overlap is worth reporting even when other poses or pairs failed.
/// The opposite claim requires the full set of requested, decided pairs.
fn interference(host: &mut impl ToolBody, check: &Value, count: u64, motion_complete: bool) -> bool {
    let poses = entries(check, "samples");
    // The engine checks coverage after expanding occurrences: a parent and child
    // may name the same body. Require a decision for every pair at every pose.
    let bodies = poses.first().map_or(0, |p| entries(p, "parts").len());
    let mut complete = poses.len() as u64 == count && bodies > 0 && check["undecided"] == 0;
    let mut overlap = None;
    let mut reason = None;
    let mut pairs = 0_u64;
    for (sample, pose) in poses.iter().enumerate() {
        let parts = entries(pose, "parts");
        complete &= pose["sample"] == sample && parts.len() == bodies && pose["unbuilt"].is_null();
        reason = reason.or_else(|| pose["unbuilt"].as_str());
        for part in parts {
            pairs += 1;
            match part["result"].as_str() {
                Some("no_overlap") => (),
                Some("overlap") => {
                    overlap.get_or_insert((pose, part));
                }
                _ => {
                    complete = false;
                    reason = reason.or_else(|| part["reason"].as_str());
                }
            }
        }
    }
    complete &= pairs != 0 && check["decided"] == pairs;
    if let Some((pose, part)) = overlap {
        let name = part["part"].as_str().unwrap_or_default();
        let body = part["body"].as_str().unwrap_or_default();
        host.show([Field::warning("overlap", &tr!("ui.cable.overlap", sample = &number(&pose["sample"]), part = name, body = body))]);
    } else if complete && motion_complete {
        host.show([Field::status("no_overlap", tr!("ui.cable.no_overlap"))]);
    }
    if let Some(n) = check["undecided"].as_u64().filter(|n| *n > 0) {
        host.show([Field::warning("undecided", &tr!("ui.cable.undecided", count = &n.to_string()))]);
    }
    if let Some(why) = reason {
        host.show([Field::warning("unbuilt", &tr_diagnostic(why))]);
    }
    complete
}
