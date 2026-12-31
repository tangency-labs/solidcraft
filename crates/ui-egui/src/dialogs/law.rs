//! The primitive editor holds text while a number is incomplete. Send the
//! same versioned numeric recipe as Python and let the command validate it.
use cad_geom::law::Recipe;
use serde_json::{Map, Number, Value, json};

type Fields = Vec<(&'static str, String)>;

pub(super) fn initial(choice: usize) -> Fields {
    match choice {
        1 => fields(Recipe::Sphere { radius: 25., amplitude: 5., k: 5, phase: 0. }, [32, 32]),
        2 => fields(Recipe::Latitude { radius: 25., amplitude: 5., k: 5, phase: 0., elevation: 3., bands: 5 }, [32, 32]),
        _ => fields(Recipe::Torus { major: 30., minor: 10., amplitude: 3., n: 7, m: 2, phase: 0. }, [96, 64]),
    }
}

pub(super) fn fields(recipe: Recipe, spans: [u16; 2]) -> Fields {
    let mut out = match recipe {
        Recipe::Torus { major, minor, amplitude, n, m, phase } => vec![
            ("major", major.to_string()),
            ("minor", minor.to_string()),
            ("amplitude", amplitude.to_string()),
            ("n", n.to_string()),
            ("m", m.to_string()),
            ("phase", phase.to_string()),
        ],
        Recipe::Sphere { radius, amplitude, k, phase } | Recipe::Latitude { radius, amplitude, k, phase, .. } => {
            vec![("radius", radius.to_string()), ("amplitude", amplitude.to_string()), ("k", k.to_string()), ("phase", phase.to_string())]
        }
    };
    if let Recipe::Latitude { elevation, bands, .. } = recipe {
        out.extend([("elevation", elevation.to_string()), ("bands", bands.to_string())]);
    }
    out.extend([("spans_u", spans[0].to_string()), ("spans_v", spans[1].to_string())]);
    out
}

pub(super) fn family(rows: &[(&str, String)]) -> usize {
    if rows.iter().any(|(key, _)| *key == "major") {
        0
    } else if rows.iter().any(|(key, _)| *key == "elevation") {
        2
    } else {
        1
    }
}

pub(super) fn label(key: &str) -> &'static str {
    match key {
        "major" => "law.major",
        "minor" => "law.minor",
        "radius" => "law.radius",
        "amplitude" => "law.amplitude",
        "n" => "law.n",
        "m" => "law.m",
        "k" => "law.k",
        "phase" => "law.phase",
        "elevation" => "law.elevation",
        "bands" => "law.bands",
        "spans_u" => "law.spans_u",
        "spans_v" => "law.spans_v",
        _ => "cmd.solid.law_surface",
    }
}

pub(super) fn parameters(rows: &[(&str, String)], params: &mut Map<String, Value>) {
    let tag = match family(rows) {
        0 => "torus.v1",
        2 => "latitude.v1",
        _ => "sphere.v1",
    };
    let mut recipe = Map::new();
    recipe.insert("family".into(), json!(tag));
    let mut spans = [Value::Null, Value::Null];
    for (key, raw) in rows {
        // A missing, fractional or malformed count must reach the command
        // as an invalid value. Never truncate it or replace it by a default.
        let value = match *key {
            "m" | "n" | "k" | "bands" | "spans_u" | "spans_v" => raw.trim().replace('\u{2212}', "-").parse::<i64>().ok().map(Number::from),
            _ => crate::ui_kit::parse_number(raw).and_then(Number::from_f64),
        }
        .map_or_else(|| Value::String(raw.clone()), Value::Number);
        match *key {
            "spans_u" => spans[0] = value,
            "spans_v" => spans[1] = value,
            _ => {
                recipe.insert((*key).into(), value);
            }
        }
    }
    params.insert("recipe".into(), Value::Object(recipe));
    params.insert("spans".into(), json!(spans));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_primitive_round_trips_a_changed_phase_and_grid() {
        for choice in 0..3 {
            let mut rows = initial(choice);
            assert_eq!(family(&rows), choice);
            for (key, raw) in &mut rows {
                match *key {
                    "phase" => *raw = "-0.125".into(),
                    "m" => *raw = "-2".into(),
                    "spans_u" | "spans_v" => *raw = "48".into(),
                    _ => {}
                }
            }
            let mut params = Map::new();
            parameters(&rows, &mut params);
            let recipe: Recipe = serde_json::from_value(params["recipe"].clone()).unwrap();
            let spans: [u16; 2] = serde_json::from_value(params["spans"].clone()).unwrap();
            assert_eq!(fields(recipe, spans), rows);
        }
    }
}
