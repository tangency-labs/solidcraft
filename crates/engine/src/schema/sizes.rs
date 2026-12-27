//! A size that varies, as every surface tool takes it: `{"sizes": [{"at": [x, y, z], "size":
//! length}, …]}`, the size changing evenly between the places (tangency-labs/solidcraft#36297,
//! recommendation 1; #34041, #34045). A tool takes it wherever it takes a length, as an entry of
//! a list with one length per pick too. Fillet's and Chamfer's own forms stay as they are.
//!
//! The contract and the handler read it by the one [`sizes`], so both say the same; a feature
//! saves it as [`solidcraft_doc::SizePlaces`]. `places` in each function says where the two places a
//! tool builds a size between go ("one at each end of the edge").
//!
//! The places are in world coordinates, where the sheet is shown, or with `"frame": "component"` where
//! it is modelled, as a feature saves them ([`in_component`]). As for a net's points
//! ([`super::control_net::NetFrame`]) the frame is said and never guessed: a point has the same numbers
//! in both when it is on another place of a moved sheet.

use cad_values::Vec3;
use schemars::{Schema, SchemaGenerator, json_schema};
use serde_json::{Map, Value, json};
use solidcraft_doc::Expr;

use super::control_net::{NetFrame, net_frame};
use super::types::{LengthExpr, Point3};
use crate::params;

/// What the object holds, for a message about one that doesn't.
const FORM: &str = r#"`{"sizes": [{"at": [x, y, z], "size": length}, …]}`"#;

/// The places of a size that varies, each with its size, in the order given; `Err` with what is
/// wrong, for after the name of the parameter it is given in. Whether a size works out to a
/// length, and whether the places suit the sheet, are not read here.
pub(crate) fn sizes(given: &Map<String, Value>, places: &str) -> Result<Vec<(Vec3, Expr)>, String> {
    if let Some(key) = given.keys().find(|key| !matches!(key.as_str(), "sizes" | "frame")) {
        return Err(format!("a size that varies is {FORM}; it takes no `{key}`"));
    }
    if net_frame(given.get("frame")).is_none() {
        return Err(r#"`frame` must be "world" or "component""#.into());
    }
    let Some(list) = given.get("sizes").filter(|list| !list.is_null()) else {
        return Err(format!("a size that varies needs `sizes`: {FORM}"));
    };
    let Some(list) = list.as_array() else {
        return Err(format!("`sizes` must be a list of places, each with its size: {FORM}"));
    };
    let read = list.iter().enumerate().map(|(i, entry)| place(entry).map_err(|(key, problem)| format!("`sizes[{i}]{key}` {problem}")));
    let read: Vec<(Vec3, Expr)> = read.collect::<Result<_, String>>()?;
    let points: Vec<Vec3> = read.iter().map(|(at, _)| *at).collect();
    match solidcraft_doc::places_problem(&points, places) {
        Some(problem) => Err(problem),
        None => Ok(read),
    }
}

/// Whether the places of `given`, a size that varies, are where the sheet is modelled.
pub(crate) fn in_component(given: &Value) -> bool {
    given.is_object() && net_frame(given.get("frame")) == Some(NetFrame::Component)
}

/// One place of [`sizes`]; `Err` with the key at fault (`.at`, or none) and what is wrong.
fn place(entry: &Value) -> Result<(Vec3, Expr), (&'static str, String)> {
    let Some(entry) = entry.as_object() else {
        return Err(("", "must be a place and its size: `{\"at\": [x, y, z], \"size\": length}`".into()));
    };
    if let Some(key) = entry.keys().find(|key| !matches!(key.as_str(), "at" | "size")) {
        return Err(("", format!("takes `at` and `size`, not `{key}`")));
    }
    let given = |key: &str| entry.get(key).filter(|v| !v.is_null());
    let at = given("at").ok_or(("", "needs `at`, the place as [x, y, z]".to_string()))?;
    let size = given("size").ok_or(("", "needs `size`, the size at its place".to_string()))?;
    let at = params::vec3(at).ok_or((".at", "must be a point [x, y, z] of numbers".to_string()))?;
    let size = params::expr(&json!({ "size": size }), "size").ok_or_else(|| (".size", params::expr_problem(Some(size)).to_string()))?;
    Ok((at, size))
}

/// The schema of [`sizes`].
pub(crate) fn sizes_schema(generator: &mut SchemaGenerator, description: &str) -> Schema {
    let at = generator.subschema_for::<Point3>();
    let size = generator.subschema_for::<LengthExpr>();
    json_schema!({
        "type": "object",
        "description": description,
        "properties": {
            "sizes": {
                "type": "array",
                "items": {"type": "object", "properties": {"at": at, "size": size}, "required": ["at", "size"], "additionalProperties": false},
                "minItems": 2,
                "maxItems": 2
            },
            "frame": {
                "description": "What the places are in: `world`, where the sheet is shown, or `component`, where it is modelled, as `timeline.inspect` has a saved feature's.",
                "enum": ["world", "component", null],
                "default": "world"
            }
        },
        "required": ["sizes"],
        "additionalProperties": false
    })
}

/// `given` with the `at` of each place mapped by `map` (`None`: it stays), into another frame:
/// `given` is one size that varies, or a list with some. `None` where nothing is changed.
/// Anything that isn't of the form stays as it is, for the handler to refuse, and so do places given
/// where the sheet is modelled ([`in_component`]).
pub(crate) fn map_places(given: &Value, map: &mut dyn FnMut(&Value) -> Option<Value>) -> Option<Value> {
    if let Value::Array(list) = given {
        let mapped: Vec<Option<Value>> = list.iter().map(|entry| entry.is_object().then(|| map_places(entry, &mut *map)).flatten()).collect();
        let changed = mapped.iter().any(Option::is_some);
        return changed.then(|| Value::Array(mapped.into_iter().zip(list).map(|(new, old)| new.unwrap_or_else(|| old.clone())).collect()));
    }
    if in_component(given) {
        return None;
    }
    let mut out = given.clone();
    let mut changed = false;
    for entry in out.get_mut("sizes")?.as_array_mut()? {
        let Some(at) = entry.get("at").and_then(&mut *map) else { continue };
        if let Some(entry) = entry.as_object_mut() {
            entry.insert("at".into(), at);
            changed = true;
        }
    }
    changed.then_some(out)
}

/// A size that varies as a command takes it, from a feature's own size and its places, each point
/// given by `at` (its place in the frame the command reads) and each size by `size`.
pub(crate) fn given_back(own: &Expr, places: &solidcraft_doc::SizePlaces, at: &dyn Fn(Vec3) -> Vec3, size: &dyn Fn(&Expr) -> Value) -> Value {
    let place = |p: Vec3, e: &Expr| {
        let p = at(p);
        json!({"at": [p.x, p.y, p.z], "size": size(e)})
    };
    let then = places.then.iter().map(|next| place(next.at.0, &next.size));
    json!({"sizes": std::iter::once(place(places.at.0, own)).chain(then).collect::<Vec<_>>()})
}

/// [`given_back`] with the places as the feature has them saved, and their frame said.
pub(crate) fn given_back_as_saved(own: &Expr, places: &solidcraft_doc::SizePlaces, size: &dyn Fn(&Expr) -> Value) -> Value {
    let mut given = given_back(own, places, &|at| at, size);
    if let Some(given) = given.as_object_mut() {
        given.insert("frame".into(), json!("component"));
    }
    given
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDS: &str = "one at each end";

    fn read(given: &Value) -> Result<Vec<(Vec3, Expr)>, String> {
        sizes(given.as_object().unwrap(), ENDS)
    }

    /// Two places, a point as a list or an object, a size as a number or an expression.
    #[test]
    fn sizes_are_read_with_their_places() {
        let given = json!({"sizes": [{"at": [0, 0, 0], "size": 1}, {"at": {"x": 20, "y": 1, "z": 2}, "size": " w / 2 "}]});
        assert_eq!(read(&given).unwrap(), [(Vec3::ZERO, Expr::new("1")), (Vec3::new(20.0, 1.0, 2.0), Expr::new("w / 2"))]);
    }

    /// Anything else is refused by name: another key, one missing, a place or a size of the wrong
    /// kind, one place, three, and two at one point.
    #[test]
    fn sizes_that_are_not_two_places_are_refused_by_name() {
        let (a, b) = (json!({"at": [0, 0, 0], "size": 1}), json!({"at": [20, 0, 0], "size": 3}));
        for (given, says) in [
            (json!({"start": 1, "end": 3}), "it takes no `end`"),
            (json!({"sizes": [a, b], "smooth": true}), "it takes no `smooth`"),
            (json!({"sizes": [a, b], "frame": "sheet"}), "`frame` must be \"world\" or \"component\""),
            (json!({"sizes": [a, b], "frame": 1}), "`frame` must be \"world\" or \"component\""),
            (json!({}), "needs `sizes`"),
            (json!({"sizes": null}), "needs `sizes`"),
            (json!({"sizes": a}), "`sizes` must be a list of places"),
            (json!({"sizes": []}), "needs two places, one at each end"),
            (json!({"sizes": [a]}), "needs two places, one at each end"),
            (json!({"sizes": [a, b, {"at": [30, 0, 0], "size": 1}]}), "not supported yet: a size that varies between 3 places"),
            (json!({"sizes": [a, 3]}), "`sizes[1]` must be a place and its size"),
            (json!({"sizes": [a, {"at": [20, 0, 0]}]}), "`sizes[1]` needs `size`"),
            (json!({"sizes": [{"size": 1}, b]}), "`sizes[0]` needs `at`"),
            (json!({"sizes": [a, {"at": [20, 0, 0], "size": 3, "from": 1}]}), "`sizes[1]` takes `at` and `size`, not `from`"),
            (json!({"sizes": [{"at": [0, 0], "size": 1}, b]}), "`sizes[0].at` must be a point [x, y, z]"),
            (json!({"sizes": [a, {"at": [20, 0, 0], "size": true}]}), "`sizes[1].size` must be a number or an expression"),
            (json!({"sizes": [a, {"at": [0, 0, 0], "size": 3}]}), "both sizes are at [0, 0, 0]"),
        ] {
            let e = read(&given).unwrap_err();
            assert!(e.contains(says), "{given}: {e}");
        }
    }

    /// The points of a size that varies are mapped, alone or in a list, and nothing else is.
    #[test]
    fn places_are_mapped_and_nothing_else() {
        let varies = |x: f64| json!({"sizes": [{"at": [x, 0.0, 0.0], "size": 1}, {"at": [x + 20.0, 0.0, 0.0], "size": "w"}]});
        let mut right = |at: &Value| params::vec3(at).map(|p| json!([p.x + 7.0, p.y, p.z]));
        assert_eq!(map_places(&varies(0.0), &mut right), Some(varies(7.0)));
        assert_eq!(map_places(&json!([5, varies(0.0), "w"]), &mut right), Some(json!([5, varies(7.0), "w"])));
        for stays in [json!(5), json!("w"), json!([5, 10]), json!({"start": 1}), json!({"sizes": 5}), json!({"sizes": [5]})] {
            assert_eq!(map_places(&stays, &mut right), None, "{stays}");
        }
        assert_eq!(map_places(&varies(0.0), &mut |_| None), None);
        let mut modelled = varies(0.0);
        modelled["frame"] = json!("component");
        assert_eq!(map_places(&modelled, &mut right), None);
        assert_eq!(map_places(&json!([modelled, varies(0.0)]), &mut right), Some(json!([modelled, varies(7.0)])));
    }

    /// What a feature saved reads back as it was given.
    #[test]
    fn saved_places_are_given_back_as_a_command_takes_them() {
        let given = json!({"sizes": [{"at": [0.0, 0.0, 0.0], "size": "1"}, {"at": [20.0, 0.0, 0.0], "size": "w"}]});
        let (own, places) = solidcraft_doc::SizePlaces::of_given(read(&given).unwrap()).unwrap();
        assert_eq!(given_back(&own, &places, &|p| p, &|e| json!(e.as_str())), given);
    }
}
