//! A weighted control spline's span that is no conic is an exact rational piece of a sketch's
//! profile (#34064), one wall of what is made from it. 0.75.0 and older drew each span as 24
//! chords, 24 flat walls, which later features of such a design name (a fillet on
//! `F5:side:s1#6|F5:top`, a sketch on `F5:side:s1#6`). The one wall has no place for a pick on a
//! piece's own edge or plane, so this step marks every such spline an older design saved
//! `chords`, which draws it the old way: the walls, their names and what was built on them stay.
//! It marks every curve a link owns too, whatever it was saved as: the saved curve can be older than
//! its source, which may since have had other weights, or none, or have been a line for a time, and
//! gives the chord walls the picks name as soon as its weights differ (again). The mark changes
//! nothing until then.
//! A curve drawn, projected or imported from now on saves no mark.
//!
//! A profile region a design saves (a sheet recess's or pocket's region, a converted sheet's
//! boundary) may also hold a span as a rational piece (`"type": "rational"`, its degree, control
//! points and weights) where it held the span's 24 chords. An older design has none, and reads as
//! before.
//!
//! The last release warns about the newer format number, opens what it can read and keeps the
//! rest; it does not know the mark and draws every such spline in chords.
use serde_json::Value;

/// Every curve the step marks has its weights saved or names its link.
pub const EACH_FEATURE: &[&str] = &["weights", "\"link\""];

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features {
        let curves = feature.get_mut("sketch").and_then(|s| s.get_mut("curves")).and_then(Value::as_array_mut);
        for curve in curves.into_iter().flatten() {
            if drawn_in_chords(curve)
                && let Some(curve) = curve.as_object_mut()
            {
                curve.insert("chords".into(), Value::Bool(true));
            }
        }
    }
    Ok(())
}

/// Whether a saved curve is one that older versions read another way, or that its link can make so:
/// it is linked, or a spline whose weights differ and whose degree isn't 2. (Every span of it may
/// be a conic raised in degree, which older versions had exact pieces for too: a marked one is
/// still read so.)
fn drawn_in_chords(curve: &Value) -> bool {
    if curve.get("link").is_some_and(|link| !link.is_null()) {
        return true;
    }
    let weights = curve.get("nurbs").and_then(|n| n.get("weights")).and_then(Value::as_array);
    curve.get("type").and_then(Value::as_str) == Some("spline")
        && curve.get("degree").and_then(Value::as_u64) != Some(2)
        && weights.is_some_and(|w| w.iter().zip(w.iter().skip(1)).any(|(a, b)| a.as_f64() != b.as_f64()))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    /// A spline whose weights differ, at a degree other than 2, is marked, and so is every curve a
    /// link owns, as its source may have had such weights or get them.
    #[test]
    fn saved_weighted_splines_keep_their_chords() {
        let spline = |degree: u64, weights: Value| {
            json!({"id": "s1", "type": "spline", "pts": [0, 1, 2, 3], "control": true, "degree": degree,
                "nurbs": {"knots": [0.0, 1.0], "weights": weights}})
        };
        let mut linked = spline(3, json!([1.0, 2.0, 2.5, 1.0]));
        linked["link"] = json!("j1");
        let by_link = |mut curve: Value| {
            curve["link"] = json!("j2");
            curve
        };
        let curves = [
            (spline(3, json!([1.0, 2.0, 2.5, 1.0])), true),
            (linked, true),
            (spline(1, json!([1.0, 2.0])), true),
            (spline(3, json!([2.0, 2.0, 2.0, 2.0])), false),
            (spline(2, json!([1.0, 0.5, 1.0])), false),
            (json!({"id": "s2", "type": "spline", "pts": [0, 1, 2, 3], "control": true, "degree": 3}), false),
            (json!({"id": "s3", "type": "spline", "pts": [0, 1, 2, 3], "control": true, "degree": 3, "nurbs": {"knots": [0.0, 1.0]}}), false),
            (json!({"id": "l1", "type": "line", "a": 0, "b": 1}), false),
            (json!({"id": "l2", "type": "line", "a": 0, "b": 1, "link": null}), false),
            (by_link(spline(3, json!([2.0, 2.0, 2.0, 2.0]))), true),
            (by_link(json!({"id": "s4", "type": "spline", "pts": [0, 1, 2, 3], "control": true, "degree": 3})), true),
            (by_link(json!({"id": "s5", "type": "line", "a": 0, "b": 1})), true),
        ];
        let saved: Vec<Value> = curves.iter().map(|(c, _)| c.clone()).collect();
        let mut v = json!({"features": [{"type": "sketch", "sketch": {"curves": saved}}, {"type": "sketch", "sketch": {}}, {"type": "extrude"}]});
        super::step(&mut v).unwrap();
        for (i, (curve, marked)) in curves.iter().enumerate() {
            let mut want = curve.clone();
            if *marked {
                want["chords"] = json!(true);
            }
            assert_eq!(v["features"][0]["sketch"]["curves"][i], want, "{i}");
        }
        assert_eq!(v["features"][1], json!({"type": "sketch", "sketch": {}}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }
}
