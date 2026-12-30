//! Offset Surface's distance that changes along the faces (#40206), as the command takes it where
//! it takes one length: `{"along": direction, "at": [[position, length], …], "smooth": bool}`. The
//! position runs from 0, where the picked faces begin along the direction, to 1, where they end;
//! along a curved edge from 0 at its start to 1 at its end.
//!
//! The contract and the handler read it by the one [`changing_distance`], so both say the same; a
//! feature saves it as [`solidcraft_doc::OffsetChange`].

use schemars::{Schema, SchemaGenerator, json_schema};
use serde_json::{Map, Value, json};
use solidcraft_doc::Expr;

use super::features_more::RibGrowthParam;
use super::types::LengthExpr;
use crate::params;

/// What the object holds, for a message about one that doesn't.
const FORM: &str = r#"`{"along": [x, y, z], "at": [[0, length], …, [1, length]]}`"#;

/// The most positions a distance is given at, the kernel's.
const MOST: usize = solidcraft_kernel::OffsetAlong::MOST;

/// A distance that changes, as given.
#[derive(Debug)]
pub(crate) struct ChangingDistance<'a> {
    /// The direction, a vector or a reference, or a curved edge, for the handler to read.
    pub along: &'a Value,
    /// Each position with its distance: from 0 to 1, each past the one before it.
    pub at: Vec<(f64, Expr)>,
    pub smooth: bool,
}

/// `given` read; `Err` with what is wrong, for after the name of the parameter it is given in.
/// Whether a distance works out to a length, and what the direction names, are not read here.
pub(crate) fn changing_distance(given: &Map<String, Value>) -> Result<ChangingDistance<'_>, String> {
    if let Some(key) = given.keys().find(|key| !matches!(key.as_str(), "along" | "at" | "smooth")) {
        return Err(format!("a distance that changes is {FORM}; it takes no `{key}`"));
    }
    let value = |key: &str| given.get(key).filter(|v| !v.is_null());
    let along = value("along").ok_or_else(|| format!("a distance that changes needs `along`, the direction it changes in: {FORM}"))?;
    let smooth = match value("smooth") {
        None => false,
        Some(v) => v.as_bool().ok_or("`smooth` must be true or false")?,
    };
    let list = value("at").ok_or_else(|| format!("a distance that changes needs `at`, its distances: {FORM}"))?;
    let list = list.as_array().ok_or_else(|| format!("`at` must be a list of positions, each with its distance: {FORM}"))?;
    if !(2..=MOST).contains(&list.len()) {
        return Err(format!("`at` must hold 2 to {MOST} distances, the first at 0 and the last at 1"));
    }
    let mut at: Vec<(f64, Expr)> = Vec::with_capacity(list.len());
    for (i, entry) in list.iter().enumerate() {
        let [position, distance] = entry
            .as_array()
            .and_then(|e| <&[Value; 2]>::try_from(e.as_slice()).ok())
            .ok_or_else(|| format!("`at[{i}]` must be a position from 0 to 1 and the distance there: `[position, length]`"))?;
        let position = position.as_f64().ok_or_else(|| format!("`at[{i}]`: the position must be a number from 0 to 1"))?;
        match at.last() {
            None if position != 0.0 => return Err("`at[0]` must be at position 0, where the faces begin".into()),
            Some((before, _)) if position <= *before => return Err(format!("`at[{i}]` must be at a position past the one before it")),
            _ => {}
        }
        let distance = params::expr(&json!({ "distance": distance }), "distance")
            .ok_or_else(|| format!("`at[{i}]`: the distance {}", params::expr_problem(Some(distance))))?;
        at.push((position, distance));
    }
    if at.last().is_some_and(|(last, _)| *last != 1.0) {
        return Err(format!("`at[{}]`, the last one, must be at position 1, where the faces end", at.len().saturating_sub(1)));
    }
    Ok(ChangingDistance { along, at, smooth })
}

/// The schema of [`changing_distance`].
pub(crate) fn changing_distance_schema(generator: &mut SchemaGenerator) -> Schema {
    let along = generator.subschema_for::<RibGrowthParam>();
    let length = generator.subschema_for::<LengthExpr>();
    json_schema!({
        "type": "object",
        "description": "A distance that changes along the faces: each point moves along its normal by the distance at its position along a direction or a curved edge.",
        "properties": {
            "along": {
                "description": "The direction: a nonzero [x,y,z] vector, {axis: name}, {edge: [x,y,z]} on a straight edge, or {sketch, curve} naming a line. With {edge: [x,y,z]} on a curved edge the distance follows that edge: each point has the position of the edge's point nearest it.",
                "allOf": [along]
            },
            "at": {
                "description": "Each position with the distance there: 0 where the picked faces begin along the direction, 1 where they end; along a curved edge the share of its length, held past its ends. The first is at 0, the last at 1, each past the one before it.",
                "type": "array",
                "items": {"type": "array", "prefixItems": [{"type": "number", "minimum": 0, "maximum": 1}, length], "minItems": 2, "maxItems": 2},
                "minItems": 2,
                "maxItems": MOST
            },
            "smooth": {
                "description": "With three or more distances: true runs smoothly through them, never past the two it is between; false changes evenly from each to the next.",
                "type": ["boolean", "null"],
                "default": false
            }
        },
        "required": ["along", "at"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(given: &Value) -> Result<Vec<(f64, String)>, String> {
        let read = changing_distance(given.as_object().unwrap())?;
        Ok(read.at.iter().map(|(at, d)| (*at, d.to_string())).collect())
    }

    /// Distances as numbers and expressions, at the ends and in between.
    #[test]
    fn distances_are_read_with_their_positions() {
        let given = json!({"along": [0, 0, 1], "at": [[0, 2], [0.25, "w / 2"], [1, "5 mm"]], "smooth": true});
        assert_eq!(read(&given).unwrap(), [(0.0, "2".into()), (0.25, "w / 2".into()), (1.0, "5 mm".into())]);
        assert!(changing_distance(given.as_object().unwrap()).unwrap().smooth);
    }

    /// Anything else is refused by name.
    #[test]
    fn a_course_that_does_not_run_from_0_to_1_is_refused_by_name() {
        for (given, says) in [
            (json!({"at": [[0, 2], [1, 3]]}), "needs `along`"),
            (json!({"along": [0, 0, 1]}), "needs `at`"),
            (json!({"along": [0, 0, 1], "from": 2}), "it takes no `from`"),
            (json!({"along": [0, 0, 1], "at": 2}), "`at` must be a list"),
            (json!({"along": [0, 0, 1], "at": [[0, 2]]}), "`at` must hold 2 to"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], 3]}), "`at[1]` must be a position"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], [1, 3, 4]]}), "`at[1]` must be a position"),
            (json!({"along": [0, 0, 1], "at": [["a", 2], [1, 3]]}), "`at[0]`: the position must be a number"),
            (json!({"along": [0, 0, 1], "at": [[0.1, 2], [1, 3]]}), "`at[0]` must be at position 0"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], [0.5, 3], [0.5, 4], [1, 3]]}), "`at[2]` must be at a position past"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], [0.9, 3]]}), "`at[1]`, the last one, must be at position 1"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], [1, []]]}), "`at[1]`: the distance"),
            (json!({"along": [0, 0, 1], "at": [[0, 2], [1, 3]], "smooth": 1}), "`smooth` must be true or false"),
        ] {
            let said = read(&given).unwrap_err();
            assert!(said.contains(says), "{given}: {said}");
        }
    }
}
