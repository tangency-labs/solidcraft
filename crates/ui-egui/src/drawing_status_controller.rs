//! Read-only status refresh coordinator for D07/D26.
//! The host performs the engine query and supplies locations from the drawing record.
use crate::drawing_dimension_status::{DrawingAttention, from_status};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct DrawingStatusController {
    generation: u64,
    attention: Option<DrawingAttention>,
}

impl DrawingStatusController {
    /// Discard previous results when the drawing context changes or its status is refreshed.
    pub fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.attention = None;
        self.generation
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn accept_status(&mut self, generation: u64, status: Value, locations: &BTreeMap<String, (String, String)>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.attention = Some(from_status(&status).with_locations(locations));
        true
    }

    pub fn snapshot(&self) -> Option<&DrawingAttention> {
        self.attention.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn locations_are_mapped_by_id_for_current_and_affected_dimensions() {
        let mut c = DrawingStatusController::default();
        let locations = BTreeMap::from([("ok".into(), ("v1".into(), "s1".into())), ("lost".into(), ("v2".into(), "s2".into()))]);
        assert!(c.accept_status(0, json!({"dimensions":[{"dimension":"ok","status":"ok"},{"dimension":"lost","status":"lost"},{"dimension":"unknown","status":"ambiguous"}]}), &locations));
        let a = c.snapshot().unwrap();
        assert_eq!(a.dimensions_needing_attention(), 2);
        assert_eq!(a.dimensions[0].sheet.as_deref(), Some("s1"));
        assert_eq!(a.dimensions[1].view.as_deref(), Some("v2"));
        assert_eq!(a.dimensions[1].sheet.as_deref(), Some("s2"));
        assert!(a.dimensions[2].sheet.is_none() && a.dimensions[2].view.is_none());
    }

    #[test]
    fn invalidation_rejects_late_status_and_drawing_locations() {
        let mut c = DrawingStatusController::default();
        let old = c.generation();
        let locations = BTreeMap::from([("d".into(), ("old-view".into(), "old-sheet".into()))]);
        let status = json!({"dimensions":[{"dimension":"d","status":"lost"}]});
        assert!(c.accept_status(old, status.clone(), &locations));
        c.invalidate();
        assert!(c.snapshot().is_none());
        assert!(!c.accept_status(old, status.clone(), &locations));
        assert!(c.snapshot().is_none());
        let next = BTreeMap::from([("d".into(), ("new-view".into(), "new-sheet".into()))]);
        assert!(c.accept_status(c.generation(), status, &next));
        assert_eq!(c.snapshot().unwrap().dimensions[0].sheet.as_deref(), Some("new-sheet"));
    }

    #[test]
    fn status_transitions_current_stale_lost_and_back_to_current() {
        let mut c = DrawingStatusController::default();
        let locations = BTreeMap::from([("d".into(), ("v".into(), "s".into()))]);
        for (status, stale, count) in [("ok", false, 0), ("ok", true, 1), ("lost", false, 1), ("ok", false, 0)] {
            let generation = c.invalidate();
            assert!(c.snapshot().is_none());
            assert!(c.accept_status(generation, json!({"dimensions":[{"dimension":"d","status":status,"out_of_date":stale}]}), &locations));
            assert_eq!(c.snapshot().unwrap().dimensions_needing_attention(), count);
            assert_eq!(c.snapshot().unwrap().dimensions[0].sheet.as_deref(), Some("s"));
        }
    }
}
