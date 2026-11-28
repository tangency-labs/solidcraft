//! Read-only Drawing attention card. Kept separate from sheet rendering (#13211).
//! The host supplies a current DrawingAttention snapshot; no CAD command runs here.
use crate::drawing_dimension_status::{DimensionItem, DrawingAttention};
use crate::ui_kit;
use std::collections::BTreeMap;

fn tr(id: &str) -> String {
    solidcraft_ui_text::format(id, &[])
}
fn fmt(id: &str, values: &[(&str, &str)]) -> String {
    solidcraft_ui_text::format(id, values)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttentionRow {
    pub id: String,
    pub state: String,
    pub reason: String,
    pub location: String,
}

pub fn rows(snapshot: &DrawingAttention) -> Vec<AttentionRow> {
    rows_with_names(snapshot, &BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new())
}

pub fn rows_with_names(
    snapshot: &DrawingAttention,
    dimensions: &BTreeMap<String, String>,
    views: &BTreeMap<String, String>,
    sheets: &BTreeMap<String, String>,
) -> Vec<AttentionRow> {
    snapshot
        .dimensions
        .iter()
        .filter(|d| d.needs_attention())
        .map(|d| AttentionRow {
            id: dimensions.get(&d.id).cloned().unwrap_or_else(|| tr("ui.drawing_attention.dimension")),
            state: state(d),
            reason: reason(d),
            location: match (d.sheet.as_ref().and_then(|id| sheets.get(id)), d.view.as_ref().and_then(|id| views.get(id))) {
                (Some(sheet), Some(view)) => fmt("ui.drawing_attention.sheet_view", &[("sheet", sheet), ("view", view)]),
                (None, Some(view)) => fmt("ui.drawing_attention.view_only", &[("view", view)]),
                _ => tr("ui.drawing_attention.unknown"),
            },
        })
        .collect()
}

pub(crate) fn summary(snapshot: &DrawingAttention) -> String {
    let count = snapshot.dimensions_needing_attention();
    if count > 0 {
        fmt("ui.drawing_attention.count", &[("count", &count.to_string())])
    } else if snapshot.held {
        tr("ui.drawing_attention.held")
    } else if snapshot.waiting_views > 0 {
        fmt("ui.drawing_attention.waiting", &[("count", &snapshot.waiting_views.to_string())])
    } else if !snapshot.warnings.is_empty() {
        tr("ui.drawing_attention.other")
    } else {
        tr("ui.drawing_attention.clear")
    }
}

fn state(d: &DimensionItem) -> String {
    // D26: shape plus localized words, never colour alone.
    let (symbol, label) = match d.status.as_str() {
        "lost" => ("✕", "ui.drawing_attention.lost"),
        "ambiguous" => ("⚠", "ui.drawing_attention.ambiguous"),
        "ok" | "overridden" if d.out_of_date => ("⟳", "ui.drawing_attention.stale"),
        "overridden" => ("ⓘ", "ui.drawing_attention.overridden"),
        "ok" => ("ⓘ", "ui.drawing_attention.inspect"),
        _ => ("ⓘ", "ui.drawing_attention.other"),
    };
    format!("{symbol} {}", tr(label))
}

fn reason(d: &DimensionItem) -> String {
    if let Some(error) = &d.inspect_error {
        return fmt("ui.drawing_attention.inspection_failed", &[("error", error)]);
    }
    if let Some(why) = &d.why
        && !why.trim().is_empty()
    {
        return why.clone();
    }
    if d.out_of_date {
        return tr("ui.drawing_attention.changed");
    }
    tr("ui.drawing_attention.reference")
}

/// Draw a status card only; callers decide its position and refresh cadence.
/// State is conveyed by both text and a shape, never by colour alone.
pub fn show(
    ui: &mut egui::Ui,
    snapshot: &DrawingAttention,
    dimensions: &BTreeMap<String, String>,
    views: &BTreeMap<String, String>,
    sheets: &BTreeMap<String, String>,
) {
    let items = rows_with_names(snapshot, dimensions, views, sheets);
    ui_kit::section_heading(ui, solidcraft_ui_text::tr("ui.drawing_attention.title"));
    if items.is_empty() {
        if summary(snapshot) == tr("ui.drawing_attention.clear") {
            ui_kit::check_status_line(ui, "drawing_attention_clear", &summary(snapshot), ui_kit::CheckStatus::Ok);
        } else {
            ui_kit::text(ui, &summary(snapshot), ui_kit::Text::Note("drawing_attention_clear"));
        }
    } else {
        ui_kit::text(ui, &fmt("ui.drawing_attention.count", &[("count", &items.len().to_string())]), ui_kit::Text::Note("drawing_attention_count"));
        for item in items {
            ui.separator();
            ui_kit::text(ui, &format!("{} · {}", item.id, item.state), ui_kit::Text::Note("drawing_attention_dimension"));
            ui_kit::text(ui, item.reason.as_str(), ui_kit::Text::Note("drawing_attention_reason"));
            ui_kit::text(ui, item.location.as_str(), ui_kit::Text::Note("drawing_attention_location"));
        }
    }
    if snapshot.held {
        ui_kit::text(ui, solidcraft_ui_text::tr("ui.drawing_attention.held"), ui_kit::Text::Note("drawing_attention_held"));
    }
    if snapshot.waiting_views > 0 {
        ui_kit::text(
            ui,
            &fmt("ui.drawing_attention.waiting", &[("count", &snapshot.waiting_views.to_string())]),
            ui_kit::Text::Note("drawing_attention_waiting"),
        );
    }
    for warning in &snapshot.warnings {
        ui_kit::text(ui, warning, ui_kit::Text::Note("drawing_attention_warning"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing_dimension_status::from_status;
    use serde_json::json;

    #[test]
    fn shows_only_affected_dimensions_and_never_guesses_location() {
        let snapshot = from_status(&json!({"dimensions":[
            {"dimension":"d1","status":"lost","why":"Edge deleted"},
            {"dimension":"d2","status":"ok","out_of_date":true},
            {"dimension":"d3","status":"ok"}
        ]}));
        let list = rows(&snapshot);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].state, format!("✕ {}", tr("ui.drawing_attention.lost")));
        assert_eq!(list[0].reason, "Edge deleted");
        assert_eq!(list[0].location, tr("ui.drawing_attention.unknown"));
        assert_eq!(list[1].state, format!("⟳ {}", tr("ui.drawing_attention.stale")));
    }

    #[test]
    fn unresolved_names_do_not_show_encoded_identifiers() {
        let snapshot = from_status(&json!({"views":[{"view":"encoded-view","sheet":"encoded-sheet","status":"current"}],
            "dimensions":[{"dimension":"encoded-dimension","status":"lost"}]}))
        .with_inspections(&BTreeMap::from([("encoded-dimension".into(), Ok(json!({"view":"encoded-view"})))]));
        let list = rows(&snapshot);
        assert_eq!(list[0].id, tr("ui.drawing_attention.dimension"));
        assert_eq!(list[0].location, tr("ui.drawing_attention.unknown"));
        let named = rows_with_names(
            &snapshot,
            &BTreeMap::from([("encoded-dimension".into(), "Dimension 1".into())]),
            &BTreeMap::from([("encoded-view".into(), "Top".into())]),
            &BTreeMap::from([("encoded-sheet".into(), "Sheet 1".into())]),
        );
        assert_eq!(named[0].id, "Dimension 1");
        assert_eq!(named[0].location, fmt("ui.drawing_attention.sheet_view", &[("sheet", "Sheet 1"), ("view", "Top")]));
    }

    #[test]
    fn summary_never_claims_current_while_updates_or_warnings_are_pending() {
        for status in [json!({"held":true}), json!({"waiting":2}), json!({"param_warnings":["warning"]})] {
            assert_ne!(summary(&from_status(&status)), tr("ui.drawing_attention.clear"));
        }
        assert_eq!(summary(&from_status(&json!({}))), tr("ui.drawing_attention.clear"));
    }

    #[test]
    fn inspection_error_is_visible_without_claiming_repair() {
        let mut snapshot = from_status(&json!({"dimensions":[{"dimension":"d","status":"ambiguous"}]}));
        snapshot.dimensions[0].inspect_error = Some("not available".to_owned());
        let list = rows(&snapshot);
        assert_eq!(list[0].reason, fmt("ui.drawing_attention.inspection_failed", &[("error", "not available")]));
        assert_eq!(list[0].state, format!("⚠ {}", tr("ui.drawing_attention.ambiguous")));
    }
}
