//! A wall that an Extrude, Revolve, Sweep, Rib or Split Body sweeps over a spline drops the joint
//! knots between the spline's spans that it does not need (#32052): a closed spline through 4
//! points makes a wall with 7 x 2 control points, where it had 13 x 2. An Edit Face or a control
//! net edit is saved for the net it was made on, and does not follow its face onto another. This
//! step marks the features of an older design that sweep walls (`bezier_joint_knots`), which keep
//! the nets they were saved with, through an edit of the feature too; new features have no mark.
//! The last release warns about the newer format, opens what it can read, makes every wall with
//! its joint knots, and keeps the mark it cannot read when saving. There an Edit Face made on a new
//! feature's wall says that its control net changed.
use serde_json::Value;

/// The types of the features that sweep a wall over a run of a spline's spans.
const SWEPT: &[&str] = &["extrude", "revolve", "sweep", "rib", "split", "surface_extrude", "surface_revolve", "surface_sweep"];

pub const EACH_FEATURE: &[&str] = &["extrude", "revolve", "sweep", "rib", "split"];

pub fn step(v: &mut Value) -> crate::Result<()> {
    for feature in v.get_mut("features").and_then(Value::as_array_mut).into_iter().flatten() {
        if feature.get("type").and_then(Value::as_str).is_some_and(|t| SWEPT.contains(&t))
            && let Some(o) = feature.as_object_mut()
        {
            o.insert("bezier_joint_knots".into(), Value::Bool(true));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn older_features_that_sweep_walls_keep_their_joint_knots() {
        let mut v = json!({"features": [
            {"type": "extrude"}, {"type": "revolve"}, {"type": "sweep"}, {"type": "rib"}, {"type": "split"},
            {"type": "surface_extrude"}, {"type": "surface_revolve"}, {"type": "surface_sweep"},
            {"type": "sketch"}, {"type": "loft"}, {"type": "box", "name": "extrude"}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f["bezier_joint_knots"] == json!(true)).collect();
        assert_eq!(marked, [true, true, true, true, true, true, true, true, false, false, false]);
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once);
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
