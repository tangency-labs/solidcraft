//! Explicit, user-confirmed repair of a lost or ambiguous drawing dimension.
//! Preparing a repair request does not mutate the drawing.
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct RepairSelection {
    pub dimension: String,
    pub slot: String,
    pub pick: Value,
}

fn valid_slot(slot: &str) -> bool {
    matches!(slot, "a" | "b" | "edge" | "face" | "origin") || slot.parse::<usize>().is_ok_and(|n| n.to_string() == slot)
}

fn contains_path_key(value: &Value) -> bool {
    match value {
        Value::Object(obj) => obj.contains_key("path") || obj.values().any(contains_path_key),
        Value::Array(items) => items.iter().any(contains_path_key),
        _ => false,
    }
}

pub fn slot_payload(slot: &str) -> Value {
    match slot.parse::<u64>() {
        Ok(point) => json!(point),
        Err(_) => json!(slot),
    }
}

fn valid_pick(pick: &Value) -> bool {
    let Some(obj) = pick.as_object() else { return false };
    obj.len() == 1 && ["edge", "corner", "face"].iter().any(|k| obj.contains_key(*k)) && !contains_path_key(pick)
}

/// Prepare a repair request, but never issue a mutating command.
pub fn prepare(dimension: &str, status: &str, slot: &str, pick: Value) -> Result<RepairSelection, String> {
    if !matches!(status, "lost" | "ambiguous") {
        return Err("Only lost or ambiguous references can be repaired".into());
    }
    if dimension.trim().is_empty() || !valid_slot(slot) || !valid_pick(&pick) {
        return Err("A dimension, valid reference slot, and matching geometry pick are required".into());
    }
    Ok(RepairSelection { dimension: dimension.to_owned(), slot: slot.to_owned(), pick })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_lost_or_ambiguous_references_are_eligible() {
        for state in ["ok", "overridden", "suppressed", "failed", "unmeasurable", "out_of_date"] {
            assert!(prepare("d1", state, "edge", json!({"edge":{"body":"b","index":0}})).is_err(), "{state}");
        }
        for state in ["lost", "ambiguous"] {
            assert!(prepare("d1", state, "edge", json!({"edge":{"body":"b","index":0}})).is_ok());
        }
    }
    #[test]
    fn invalid_or_incomplete_user_selection_is_rejected() {
        assert!(prepare("", "lost", "edge", json!({"edge":{}})).is_err());
        assert!(prepare("d", "lost", "other", json!({"edge":{}})).is_err());
        assert!(prepare("d", "lost", "edge", json!({})).is_err());
        assert!(prepare("d", "lost", "edge", json!({"edge":{},"face":{}})).is_err());
        assert!(prepare("d", "lost", "edge", json!({"edge":{"path":[1]}})).is_err());
    }
    #[test]
    fn set_repair_sends_origin_by_name_and_targets_by_index() {
        let pick = json!({"corner":[0,0,0]});
        for (slot, expected) in [("origin", json!("origin")), ("0", json!(0)), ("1", json!(1))] {
            let request = prepare("d", "lost", slot, pick.clone()).unwrap();
            assert_eq!(slot_payload(&request.slot), expected);
            assert_eq!(request.pick, pick);
        }
        assert!(prepare("d", "lost", "01", pick).is_err());
    }
    #[test]
    fn path_values_are_allowed_and_numeric_slots_are_numbers() {
        assert!(prepare("d", "lost", "edge", json!({"edge":{"body":"path","index":0}})).is_ok());
        assert!(prepare("d", "lost", "edge", json!({"edge":{"path":[1]}})).is_err());
        assert_eq!(slot_payload("0"), json!(0));
        assert_eq!(slot_payload("edge"), json!("edge"));
    }
}
