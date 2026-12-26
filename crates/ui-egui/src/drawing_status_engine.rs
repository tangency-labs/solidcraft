//! Bridge between drawing status, saved record locations and the explicit update action.
use crate::drawing_status_controller::DrawingStatusController;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::ids::encode;
use std::collections::BTreeMap;

/// Refresh with one read-only engine command. Locations are already in the saved drawing:
/// each dimension names its view, and each view names its sheet.
pub fn refresh(session: &mut Session, controller: &mut DrawingStatusController) -> Result<(), String> {
    let generation = controller.invalidate();
    let status = session.execute("drawing.status", &json!({})).map_err(|error| error.to_string())?;
    let drawing = session.drawing("drawing.status").map_err(|error| error.to_string())?;
    let views: BTreeMap<_, _> = drawing.views.iter().map(|view| (view.id, view.sheet)).collect();
    let locations = drawing
        .dimensions
        .iter()
        .filter_map(|dimension| views.get(&dimension.view).map(|sheet| (encode(dimension.id), (encode(dimension.view), encode(*sheet)))))
        .collect();
    controller.accept_status(generation, status, &locations);
    Ok(())
}

/// Use the host command path only on an explicit Update click. The result is a request
/// to draw the views, not proof that they are already current.
pub(crate) fn request_update(run: impl FnOnce(&str, Value) -> Result<Value, String>) -> Result<(), String> {
    run("drawing.update", json!({})).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_refresh_does_not_keep_a_previous_snapshot() {
        let mut session = Session::default();
        let mut controller = DrawingStatusController::default();
        controller.accept_status(0, json!({"dimensions":[{"dimension":"old","status":"lost"}]}), &BTreeMap::new());
        assert!(refresh(&mut session, &mut controller).is_err());
        assert!(controller.snapshot().is_none());
    }

    #[test]
    fn explicit_update_uses_the_host_command_and_propagates_errors() {
        let mut calls = Vec::new();
        assert_eq!(
            request_update(|id, params| {
                calls.push((id.to_owned(), params));
                Ok(json!({"waiting":2}))
            }),
            Ok(())
        );
        assert_eq!(calls, vec![("drawing.update".to_owned(), json!({}))]);
        assert_eq!(request_update(|_, _| Err("update refused".into())), Err("update refused".into()));
    }
}
