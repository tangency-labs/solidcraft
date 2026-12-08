//! A curve pick's `sides` (`"type": "curves"`, #23291) is kept only where it names exactly what
//! the pick reads it by: one entry per loop, each entry naming exactly its loop's curves. Before
//! #27999 a pick with a side on a sketch's projected face outline could save an entry naming the
//! projected curve instead of the loop's own, or more entries than loops (#27962), and such a
//! design was refused as damaged as it opened (#28092). As an older design opens, an entry that
//! does not name exactly its loop's curves is emptied, and `sides` is taken away when the count
//! differs or no entry is left. The pick never read those entries (a loop is matched by its sides
//! only when they name its curves), so the design builds as it did. The last release opens a
//! design with this change with a warning about the newer format, and reads it as before.
use std::collections::BTreeSet;

use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    // every `profiles` in the features, a feature's or a section's alike, without recursion; a
    // linked part's importer options are the plugin's own and are kept as they are
    let Some(features) = v.get_mut("features") else { return Ok(()) };
    let mut stack = vec![features];
    while let Some(node) = stack.pop() {
        match node {
            Value::Object(map) => {
                for (key, value) in map.iter_mut() {
                    match key.as_str() {
                        "importer" => {}
                        "profiles" => {
                            mend(value);
                            stack.push(value);
                        }
                        _ => stack.push(value),
                    }
                }
            }
            Value::Array(items) => stack.extend(items.iter_mut()),
            _ => {}
        }
    }
    Ok(())
}

/// A curve pick's `sides`, mended as [`kept_sides`] says; anything else is left as it is.
fn mend(pick: &mut Value) {
    let Some(map) = pick.as_object_mut() else { return };
    if map.get("type").and_then(Value::as_str) != Some("curves") {
        return;
    }
    match kept_sides(map.get("loops"), map.get("sides")) {
        Kept::All => {}
        Kept::None => {
            map.remove("sides");
        }
        Kept::Some(sides) => {
            map.insert("sides".into(), Value::Array(sides));
        }
    }
}

/// What a curve pick keeps of its `sides`.
enum Kept {
    /// Every entry as it is (or no `sides`, or a shape the validator judges).
    All,
    /// No entry: `sides` goes.
    None,
    /// These entries, the ones that do not match emptied.
    Some(Vec<Value>),
}

fn kept_sides(loops: Option<&Value>, sides: Option<&Value>) -> Kept {
    let (Some(loops), Some(sides)) = (loops.and_then(Value::as_array), sides.and_then(Value::as_array)) else {
        return Kept::All;
    };
    // a loop of anything but curve ids, or an entry of anything but `{curve, side}` sides, is
    // left for the validator to refuse
    let Some(loops) = loops.iter().map(curve_ids).collect::<Option<Vec<_>>>() else {
        return Kept::All;
    };
    let Some(named) = sides.iter().map(sided_curves).collect::<Option<Vec<_>>>() else {
        return Kept::All;
    };
    if named.len() != loops.len() {
        return Kept::None;
    }
    let mut changed = false;
    let mut kept = Vec::with_capacity(sides.len());
    for ((entry, named), curves) in sides.iter().zip(&named).zip(&loops) {
        if named.is_empty() || named == curves {
            kept.push(entry.clone());
        } else {
            changed = true;
            kept.push(Value::Array(Vec::new()));
        }
    }
    if kept.iter().all(|entry| entry.as_array().is_some_and(Vec::is_empty)) {
        Kept::None
    } else if changed {
        Kept::Some(kept)
    } else {
        Kept::All
    }
}

/// A loop's curve ids, or `None` where it is not a list of them.
fn curve_ids(loop_: &Value) -> Option<BTreeSet<&str>> {
    loop_.as_array()?.iter().map(Value::as_str).collect()
}

/// The curves a sides entry names, or `None` where it is not a list of sides as they are
/// written: exactly a `curve` id and a `side` this format knows.
fn sided_curves(entry: &Value) -> Option<BTreeSet<&str>> {
    const SIDES: [&str; 5] = ["inside", "outside", "left", "right", "both"];
    entry
        .as_array()?
        .iter()
        .map(|side| {
            let side = side.as_object()?;
            let known = side.len() == 2 && side.get("side").and_then(Value::as_str).is_some_and(|s| SIDES.contains(&s));
            known.then(|| side.get("curve").and_then(Value::as_str)).flatten()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn pick(loops: serde_json::Value, sides: serde_json::Value) -> serde_json::Value {
        json!({"features": [{"type": "extrude", "profiles": {"type": "curves", "loops": loops, "sides": sides}}]})
    }

    fn sides_after(mut v: serde_json::Value) -> Option<serde_json::Value> {
        super::step(&mut v).unwrap();
        let once = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, once, "running the step again changes nothing");
        v["features"][0]["profiles"].get("sides").cloned()
    }

    #[test]
    fn curve_pick_sides_that_do_not_name_their_loops_are_dropped() {
        let side = |c: &str, s: &str| json!({"curve": c, "side": s});
        let loops = json!([["r1", "r2", "r3", "r4"], ["ring"]]);
        // matching entries are kept, whatever their order
        let good = json!([[side("r4", "left"), side("r1", "left"), side("r2", "left"), side("r3", "left")], [side("ring", "inside")]]);
        assert_eq!(sides_after(pick(loops.clone(), good.clone())), Some(good));
        // an entry naming the projected outline's curve in place of the loop's own is emptied
        // (#27962), the matching one kept
        let wrong_first = json!([[side("p1", "left"), side("r2", "left"), side("r3", "left"), side("r4", "left")], [side("ring", "inside")]]);
        assert_eq!(sides_after(pick(loops.clone(), wrong_first)), Some(json!([[], [side("ring", "inside")]])));
        // no entry left: `sides` goes
        let all_wrong = json!([[side("p1", "left"), side("r2", "left")], []]);
        assert_eq!(sides_after(pick(loops.clone(), all_wrong)), None);
        // more entries than loops (the #28092 design: 4 loops, 5 entries): `sides` goes
        let more = json!([[side("r1", "left")], [side("ring", "inside")], [side("x", "left")]]);
        assert_eq!(sides_after(pick(loops.clone(), more)), None);
        // the #28092 design's own loops, a circle named more than once in one
        let reported = pick(
            json!([["c3", "c3", "c5", "c4", "c6", "c3"], ["c3", "a4", "l7", "l4", "a3"], ["c5", "c5"], ["c6", "c6"]]),
            json!([
                [side("a4", "outside"), side("c3", "outside"), side("l7", "right")],
                [side("c3", "inside"), side("c4", "outside"), side("c5", "outside"), side("c6", "outside")],
                [side("a3", "outside"), side("c3", "outside"), side("l4", "left")],
                [side("c6", "inside")],
                [side("c5", "inside")]
            ]),
        );
        assert_eq!(sides_after(reported), None);
        // a shape the validator judges is left as it is
        let odd = json!([["r1", 7]]);
        assert_eq!(sides_after(pick(odd.clone(), json!([[side("r1", "left")]]))), Some(json!([[side("r1", "left")]])));
        for malformed in [
            json!([[{"side": "left"}], []]),
            json!([[{"curve": "x"}], []]),
            json!([[{"curve": "x", "side": "above"}], []]),
            json!([[{"curve": "x", "side": "left", "extra": 1}], []]),
        ] {
            assert_eq!(sides_after(pick(loops.clone(), malformed.clone())), Some(malformed));
        }
    }

    #[test]
    fn a_linked_parts_importer_options_are_kept() {
        let options = json!({"type": "curves", "loops": [["a"]], "sides": [[{"curve": "b", "side": "left"}]]});
        let mut v = json!({"features": [
            {"type": "link", "importer": {"format": "x.y", "options": options.clone()}},
            {"type": "extrude", "importer": {"options": {"profiles": options.clone()}}}
        ]});
        let before = v.clone();
        super::step(&mut v).unwrap();
        assert_eq!(v, before, "a plugin's options are its own");
    }

    #[test]
    fn only_curve_picks_change() {
        let side = json!({"curve": "x", "side": "left"});
        let mut v = json!({"features": [
            {"type": "extrude", "profiles": {"type": "sided_curves", "loops": [[side.clone()]]}},
            {"type": "loft", "sections": [{"profiles": {"type": "curves", "loops": [["a"]], "sides": [[side]]}}]}
        ]});
        let sided = v["features"][0].clone();
        super::step(&mut v).unwrap();
        assert_eq!(v["features"][0], sided, "a sided pick is not a curve pick");
        assert!(v["features"][1]["sections"][0]["profiles"].get("sides").is_none(), "a nested curve pick is mended too");
    }
}
