//! Adapter from the local weld editor to saved, undoable weld graphic commands.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    weld_panel::{NoticeKind, Picks, WeldNotice, WeldPanelEvent, WeldPanelState},
};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct WeldDialog {
    pub panel: WeldPanelState,
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<crate::selection::SelInput>)> {
    (id == "weld.create").then(|| {
        let mut state = WeldDialog::default();
        state.panel.number = next_number(app);
        state.panel.symbol_standard = if solidcraft_engine::doc::weld::SYMBOL_STANDARDS.contains(&app.preferences.weld_symbol_standard.as_str()) {
            app.preferences.weld_symbol_standard.clone()
        } else {
            "iso2553_2019_a".into()
        };
        (Kind::Weld(Box::new(state)), Vec::new())
    })
}
fn next_number(app: &SolveApp) -> String {
    format!("W{}", app.session.doc.welds.iter().map(|w| w.number).max().unwrap_or(0).saturating_add(1))
}

/// Chip strings are display labels, not stable picks. Never turn them into fabricated references.
pub fn params(state: &WeldDialog) -> Result<Value, String> {
    let p = &state.panel;
    if [&p.picks.line, &p.picks.groove, &p.picks.point, &p.picks.hole, &p.picks.ring, &p.picks.area].iter().any(|p| !p.is_empty()) {
        return Err(tr!("ui.weld.create.local_picks").into());
    }
    let weld_type = p.weld_type.info().label.strip_prefix("ui.weld.type.").ok_or_else(|| tr!("ui.weld.create.invalid_type").to_string())?;
    let mut size = serde_json::Map::new();
    for (key, value) in [
        ("a", &p.size.a),
        ("z", &p.size.z),
        ("z1", &p.size.z1),
        ("z2", &p.size.z2),
        ("h", &p.size.h),
        ("s", &p.size.s),
        ("d", &p.size.d),
        ("n", &p.size.n),
        ("l", &p.size.l),
        ("e", &p.size.e),
        ("t", &p.size.t),
        ("w", &p.size.w),
    ] {
        use crate::weld_panel::WeldType;
        let visible = match p.weld_type {
            WeldType::Fillet => key == if p.size_by_leg { "z" } else { "a" } || matches!(key, "z1" | "z2" | "s"),
            WeldType::Butt => key != "s" || p.partial_penetration,
            WeldType::Tack => key == "l" || (key == "e" && p.tack_mode == 0) || (key == "n" && p.tack_mode == 1),
            // a spot's count belongs to a row along a picked edge, which this panel cannot pick yet
            WeldType::Spot => key != "n",
            WeldType::Seam | WeldType::Surfacing | WeldType::Plug | WeldType::Stud | WeldType::Edge => true,
        };
        if visible && solidcraft_engine::doc::weld::size_keys(weld_type).contains(&key) && !value.trim().is_empty() {
            size.insert(key.into(), json!(value));
        }
    }
    // each half's height and the second half's face (W23): only while the switch is on, on a
    // fillet, and a height only for a half that is not flat (a flat half's draft is kept, unsent)
    let halves = p.different_halves && p.weld_type == crate::weld_panel::WeldType::Fillet;
    if halves {
        use crate::weld_panel::Face;
        if p.face != Face::Flat {
            size.insert("h".into(), json!(p.first_height()));
        }
        if p.face2 != Face::Flat {
            size.insert("h2".into(), json!(p.second_height()));
        }
    }
    let face = crate::weld_panel::symbol::face_name;
    let ends = ["square", "tapered", "rounded"].get(p.ends).copied();
    let spot_look = ["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"].get(p.spot_look).copied();
    let root = ["as_welded", "melt_through", "backing_run"].get(p.root).copied().unwrap_or("as_welded");
    let tack_mode = ["pitch", "count", "points"].get(p.tack_mode).copied().unwrap_or("pitch");
    let mut result = json!({
        "weld_type":weld_type, "picks":{}, "size":size,
        "symbol_standard":p.symbol_standard,
        "groove":solidcraft_engine::doc::weld::GROOVES.get(p.groove).copied().unwrap_or("v"),
        "penetration":if p.partial_penetration {"partial"} else {"full"},
        "root":root,
        "tack_mode":tack_mode,
        "root_gap":(!p.root_gap.trim().is_empty()).then_some(&p.root_gap),
        "add_fillet":p.add_fillet,
        "face":face(p.face),
        "face2":halves.then(|| face(p.face2)),
        "size_by_leg":p.size_by_leg,
        "blend_toes":p.blend_toes,
        "sheet_picked":p.sheet_picked,
        "tangent_chain":p.tangent_chain,
        "spans":if p.spans {
            let count = p.span_count.trim().parse::<u32>().map_err(|_| tr!("ui.weld.create.invalid_spans").to_string())?;
            Some(json!({"count":count,"length_mm":p.span_length,"pitch_mm":p.span_pitch}))
        } else {None},
        "both_sides":p.both_sides,
        "staggered":p.staggered,
        "sharp_mitre":p.sharp_mitre,
        // the toggle shows for edge welds only: no other weld takes it from a hidden panel
        "wrap_corners":p.wrap_corners && p.weld_type == crate::weld_panel::WeldType::Edge,
        "merge_crossing":p.merge_crossing,
        "different_halves":p.different_halves,
        "field_weld":p.field_weld,
        "all_around":p.all_around,
        "passes_shown":p.passes_shown,
        "penetration_shown":p.penetration_shown,
        "side":if p.side == 1 {"other"} else {"arrow"},
        "ends":ends,
        "process":p.process,
        "spot_look":spot_look,
        "reference_plane":"sketch",
        "density":(!p.density.trim().is_empty()).then_some(&p.density),
        "overlap":(!p.overlap.trim().is_empty()).then_some(&p.overlap),
        "symbol":crate::weld_panel::symbol::record(p).ok()
    });
    if let Some(object) = result.as_object_mut() {
        object.retain(|key, value| key == "symbol" || !value.is_null());
    }
    Ok(result)
}

/// Handle the same events for the live host and headless lifecycle tests.
pub(crate) fn event(app: &mut SolveApp, d: &mut Dialog, event: WeldPanelEvent) -> bool {
    match event {
        WeldPanelEvent::Cancel => return false,
        WeldPanelEvent::Done | WeldPanelEvent::NewBead => {
            let Kind::Weld(state) = &d.kind else { return true };
            let result = params(state).and_then(|p| app.run("weld.create", p));
            match result {
                Ok(created) => {
                    // what the builder said of the weld just made, from the beads the evaluation
                    // laid: shown in the panel kept open, or on the status line when it closes
                    let told = built_notices(app, created["id"].as_u64());
                    if event == WeldPanelEvent::Done {
                        tell_on_status(app, &told);
                        return false;
                    }
                    if let Kind::Weld(state) = &mut d.kind {
                        applied_again(app, state);
                        state.panel.notices = told;
                    }
                    d.error = None;
                }
                Err(error) => d.refuse(app, error),
            }
        }
        WeldPanelEvent::DefineSymbol => d.refuse(app, tr!(app, "ui.weld.create.symbol_unavailable").into()),
        WeldPanelEvent::Pick(_) | WeldPanelEvent::PickAgain(_) => d.refuse(app, tr!(app, "ui.weld.create.local_picks").into()),
        _ => {}
    }
    true
}

/// After the shared tool host applied the dialog's weld (the production path, whose panel body
/// emits no Done or New Bead): what the builder said of the weld just made, the design's newest,
/// from the beads the evaluation laid. Kept open for the next bead (`again`), the panel shows
/// every notice; closing, the status line tells them all.
pub(crate) fn applied(app: &mut SolveApp, d: &mut Dialog, again: bool) {
    // `weld.create` adds the new weld after the others
    let newest = app.session.doc.welds.last().map(|w| w.id);
    let told = built_notices(app, newest);
    if !again {
        tell_on_status(app, &told);
    } else if let Kind::Weld(state) = &mut d.kind {
        state.panel.notices = told;
    }
}

/// Every notice of `told` on the status line, in the builder's order (a gap and a hole under the
/// toe both); nothing when there is none.
fn tell_on_status(app: &mut SolveApp, told: &[WeldNotice]) {
    let text = told.iter().filter_map(|n| n.text.as_deref()).collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        app.set_localized_status(text, false);
    }
}

/// The shared tool host owns placement, keyboard routing, validation and actions.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    if let Kind::Weld(state) = &mut d.kind {
        state.panel.number = next_number(app);
        let requested = crate::weld_panel::show_body(host, &mut state.panel);
        event(app, d, requested);
    }
}

/// The notices the weld panel words of weld `id`, as its beads were last laid (the model's
/// `weld_notices`, #24180 W19): none when it is not built.
pub(crate) fn built_notices(app: &SolveApp, id: Option<u64>) -> Vec<WeldNotice> {
    let Some(notices) = id.and_then(|id| app.session.model.weld_notices(id)) else {
        return Vec::new();
    };
    notices
        .iter()
        .filter_map(|n| n.told())
        .filter_map(|told| {
            let value = |name: &str| told.values.iter().find(|(n, _)| *n == name).map(|&(_, v)| v);
            match told.code {
                "stops_at_gap" => {
                    let (stretches, length) = (value("stretches")?, value("length")?);
                    let (stretches, length) = (format!("{stretches:.0}"), format!("{length:.1}"));
                    let text = tr!(app, "ui.weld.notice.stops_at_gap", stretches = &stretches, length = &length);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_at_gap", text: Some(text), action: None })
                }
                "stops_past_fillet_angle" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let degrees = format!("{:.0}", value("degrees")?);
                    let text = tr!(app, "ui.weld.notice.stops_past_fillet_angle", degrees = &degrees, source = source);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_past_fillet_angle", text: Some(text), action: None })
                }
                "stops_where_leg_leaves_face" => {
                    let degrees = format!("{:.0}", value("degrees")?);
                    let text = tr!(app, "ui.weld.notice.stops_where_leg_leaves_face", degrees = &degrees);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_where_leg_leaves_face", text: Some(text), action: None })
                }
                "hole_under_toe" => {
                    let part = told.words.iter().find(|(n, _)| *n == "part").map(|(_, w)| w.as_str())?;
                    let text = tr!(app, "ui.weld.notice.hole_under_toe", part = part);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.hole_under_toe", text: Some(text), action: None })
                }
                code @ ("row_end_gap" | "row_inset" | "row_spacing") => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let (value, passes) = (format!("{:.1}", value("value")?), format!("{:.1}", value("passes")?));
                    let (message, text) = match code {
                        "row_end_gap" => {
                            ("ui.weld.notice.row_end_gap", tr!(app, "ui.weld.notice.row_end_gap", value = &value, passes = &passes, source = source))
                        }
                        "row_inset" => {
                            ("ui.weld.notice.row_inset", tr!(app, "ui.weld.notice.row_inset", value = &value, passes = &passes, source = source))
                        }
                        _ => {
                            ("ui.weld.notice.row_spacing", tr!(app, "ui.weld.notice.row_spacing", value = &value, passes = &passes, source = source))
                        }
                    };
                    Some(WeldNotice { kind: NoticeKind::Warn, message, text: Some(text), action: None })
                }
                "concavity_past_standard" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let (throat, size) = (format!("{:.1}", value("throat")?), format!("{:.1}", value("size")?));
                    let text = tr!(app, "ui.weld.notice.concavity_past_standard", throat = &throat, size = &size, source = source);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.concavity_past_standard", text: Some(text), action: None })
                }
                _ => None,
            }
        })
        .collect()
}

pub(crate) fn applied_again(app: &SolveApp, state: &mut WeldDialog) {
    state.panel.picks = Picks::default();
    state.panel.notices.clear();
    state.panel.number = next_number(app);
}

#[cfg(test)]
#[path = "dialogs_weld_tests.rs"]
mod tests;
