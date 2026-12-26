//! Joint rule-set files (#21885): company rule sets exported and imported as JSON
//! (`docs/formats/joint-rule-sets.md`). A file is hostile input: it is bounded in size and set
//! count, every set passes [`Company::validate`], and one bad set refuses the whole file with a
//! message naming the set and the field.
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::joint_rules::{Company, MAX_NAME_CHARS, hidden_char, name_key, snapshot};

/// Largest file read, bytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;
/// Most sets a file holds.
pub const MAX_SETS: usize = 64;
/// The `format` tag.
pub const FORMAT: &str = "solidcraft-joint-rules";
const VERSION: u64 = 1;
/// A set's keys: [`Company`]'s fields, then the base edition written for the reader.
const FIELDS: &[&str] = &["name", "base", "edge_factor", "pitch_factor", "bolts", "thicknesses", "punching", "edition"];
/// Longest text taken from the file into a message, in characters.
const SHOWN: usize = 160;

#[derive(Serialize)]
struct File<'a> {
    format: &'a str,
    version: u64,
    sets: Vec<Entry<'a>>,
}

#[derive(Serialize)]
struct Entry<'a> {
    #[serde(flatten)]
    company: &'a Company,
    /// The base set's edition when written, for the reader; ignored on read.
    #[serde(skip_serializing_if = "Option::is_none")]
    edition: Option<String>,
}

/// `sets` as a rule-set file (pretty JSON), each carrying its base set's current edition.
pub fn write_file(sets: &[Company]) -> String {
    let sets = sets.iter().map(|company| Entry { company, edition: snapshot(company.base).map(|s| s.edition) }).collect();
    // Writing plain data to a string doesn't fail; an empty file would be refused on read.
    serde_json::to_string_pretty(&File { format: FORMAT, version: VERSION, sets }).unwrap_or_default()
}

/// The company sets in rule-set file `bytes`, each validated; any bad set refuses the file.
pub fn read_file(bytes: &[u8]) -> Result<Vec<Company>, String> {
    let file = |why: String| Err(format!("joint rule file: {why}"));
    if bytes.len() > MAX_FILE_BYTES {
        return file(format!("size is {} bytes, over the {MAX_FILE_BYTES} byte limit", bytes.len()));
    }
    let bytes = bytes.strip_prefix("\u{feff}".as_bytes()).unwrap_or(bytes);
    // serde_json refuses nesting past its recursion limit, so a deep file is an error here.
    let value: Value = match serde_json::from_slice(bytes) {
        Ok(v) => v,
        Err(e) => return file(format!("not valid JSON: {}", cut(&e.to_string()))),
    };
    let Value::Object(top) = value else { return file("must be a JSON object".into()) };
    if let Some(key) = top.keys().find(|k| !matches!(k.as_str(), "format" | "version" | "sets")) {
        return file(format!("unknown field {:?}", cut(key)));
    }
    if top.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return file(format!("format must be {FORMAT:?}"));
    }
    if let Some(v) = top.get("version").filter(|v| v.as_u64() != Some(VERSION)) {
        return file(format!("version must be {VERSION}, not {}", cut(&v.to_string())));
    }
    let Some(sets) = top.get("sets").and_then(Value::as_array) else { return file("sets must be a list".into()) };
    if sets.len() > MAX_SETS {
        return file(format!("sets lists {}, at most {MAX_SETS}", sets.len()));
    }
    let mut out: Vec<Company> = Vec::with_capacity(sets.len());
    for (i, v) in sets.iter().enumerate() {
        let c = read_set(v).map_err(|why| format!("joint rule file, set {}: {why}", i + 1))?;
        if let Some(first) = out.iter().find(|o| name_key(&o.name) == name_key(&c.name)) {
            return Err(format!(
                "joint rule file, set {}: company set \"{}\": name repeats \"{}\" (names are unique ignoring case)",
                i + 1,
                c.name,
                first.name
            ));
        }
        out.push(c);
    }
    Ok(out)
}

fn read_set(v: &Value) -> Result<Company, String> {
    let Value::Object(o) = v else { return Err("must be a JSON object".into()) };
    let who = match o.get("name").and_then(Value::as_str) {
        Some(n) => format!("company set {:?}: ", n.chars().take(MAX_NAME_CHARS).collect::<String>()),
        None => String::new(),
    };
    let at = |why: String| format!("{who}{why}");
    if let Some(key) = o.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        return Err(at(format!("unknown field {:?}", cut(key))));
    }
    let c = Company {
        name: field(o, "name").map_err(at)?,
        base: field(o, "base").map_err(at)?,
        edge_factor: field(o, "edge_factor").map_err(at)?,
        pitch_factor: field(o, "pitch_factor").map_err(at)?,
        bolts: field(o, "bolts").map_err(at)?,
        thicknesses: field(o, "thicknesses").map_err(at)?,
        punching: field(o, "punching").map_err(at)?,
    };
    if let Some(e) = o.get("edition") {
        // Read and ignored (the base set's current edition applies), but still bounded text.
        let ok = e.as_str().is_some_and(|s| s.chars().count() <= MAX_NAME_CHARS && !s.chars().any(hidden_char));
        if !ok {
            return Err(at(format!("edition must be text of at most {MAX_NAME_CHARS} characters without control characters")));
        }
    }
    c.validate()?;
    Ok(c)
}

/// Field `key` of a set, or why not, naming it.
fn field<T: DeserializeOwned>(o: &Map<String, Value>, key: &str) -> Result<T, String> {
    let v = o.get(key).ok_or_else(|| format!("{key} is missing"))?;
    T::deserialize(v).map_err(|e| format!("{key}: {}", cut(&e.to_string())))
}

/// Text from the file cut short for a message.
fn cut(s: &str) -> String {
    s.chars().take(SHOWN).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::joint_rules::Set;

    fn acme() -> Company {
        Company {
            name: "Acme".into(),
            base: Set::Eurocode,
            edge_factor: 1.1,
            pitch_factor: 1.25,
            bolts: vec!["M16".into(), "M20".into()],
            thicknesses: vec![8.0, 10.0, 12.5],
            punching: false,
        }
    }

    /// Sets of each base written and read back are equal; the file carries the format, version and
    /// each set's base edition.
    #[test]
    fn joint_rule_file_round_trips() {
        let sets = vec![
            acme(),
            Company {
                name: "Beta Works".into(),
                edge_factor: 1.0,
                pitch_factor: 5.0,
                bolts: Vec::new(),
                thicknesses: Vec::new(),
                punching: true,
                ..acme()
            },
            Company { name: "Gamma".into(), base: Set::Aisc, bolts: vec!["3/4 in".into(), "M20".into()], ..acme() },
            Company { name: "Delta".into(), base: Set::As, bolts: vec!["M14".into()], ..acme() },
        ];
        let text = write_file(&sets);
        let json: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(json["format"], FORMAT);
        assert_eq!(json["version"], 1);
        assert_eq!(json["sets"][1]["edition"], "EN 1993-1-8:2005 + EN 1090-2:2018");
        assert_eq!((&json["sets"][2]["base"], &json["sets"][2]["edition"]), (&"aisc".into(), &"AISC 360-22 + AWS D1.1:2025".into()));
        assert_eq!((&json["sets"][3]["base"], &json["sets"][3]["edition"]), (&"as".into(), &"AS 4100:2020 + AS/NZS 5131".into()));
        assert_eq!(read_file(text.as_bytes()), Ok(sets));
        // Version left out means 1; the edition is optional and ignored; a byte order mark is skipped.
        let bare = r#"{"format": "solidcraft-joint-rules", "sets": [{"name": "Acme", "base": "eurocode", "edge_factor": 1.1, "pitch_factor": 1.25, "bolts": ["M16", "M20"], "thicknesses": [8, 10, 12.5], "punching": false, "edition": "EN 1993-1-8:1992"}]}"#;
        assert_eq!(read_file(format!("\u{feff}{bare}").as_bytes()), Ok(vec![acme()]));
        assert_eq!(read_file(write_file(&[]).as_bytes()), Ok(Vec::new()));
    }

    /// Every hostile file is refused, naming the set and the field (the file's own field for
    /// file-level faults), and never panics.
    #[test]
    fn joint_rule_file_refuses_hostile_sets() {
        let good = serde_json::to_value(acme()).expect("value");
        let set = |key: &str, v: Value| {
            let mut s = good.clone();
            if let Some(o) = s.as_object_mut() {
                o.insert(key.into(), v);
            }
            s
        };
        let file = |sets: Vec<Value>| serde_json::json!({"format": FORMAT, "version": 1, "sets": sets}).to_string();
        let at = |n: usize, name: &str| format!("joint rule file, set {n}: company set \"{name}\": ");
        let acme1 = at(1, "Acme");
        let mut cases: Vec<(String, String)> = vec![
            (file(vec![set("edge_factor", 0.9.into())]), format!("{acme1}edge_factor")),
            (file(vec![set("pitch_factor", 6.into())]), format!("{acme1}pitch_factor")),
            (file(vec![set("edge_factor", Value::Null)]), format!("{acme1}edge_factor")),
            (file(vec![set("bolts", serde_json::json!(["M99"]))]), format!("{acme1}bolts")),
            (file(vec![set("base", "none".into())]), format!("{acme1}base")),
            // An AISC set takes Table J3.3M's bolts, which don't include M14; Eurocode takes no inch bolt.
            (
                file(vec![{
                    let mut s = set("base", "aisc".into());
                    s["bolts"] = serde_json::json!(["M16", "M14"]);
                    s
                }]),
                format!("{acme1}bolts"),
            ),
            (file(vec![set("bolts", serde_json::json!(["7/8 in"]))]), format!("{acme1}bolts")),
            (file(vec![set("bogus", 1.into())]), format!("{acme1}unknown field \"bogus\"")),
            (file(vec![set("edition", "A\u{1}".into())]), format!("{acme1}edition")),
            (file(vec![set("thicknesses", serde_json::json!([8, 8]))]), format!("{acme1}thicknesses")),
            (file(vec![good.clone(), set("name", "ACME".into())]), format!("{}name repeats \"Acme\"", at(2, "ACME"))),
            // A final sigma is σ ignoring case: "ΟΣ" repeats "οσ".
            (file(vec![set("name", "οσ".into()), set("name", "ΟΣ".into())]), format!("{}name repeats \"οσ\"", at(2, "ΟΣ"))),
            (file(vec![set("name", "Ac\u{7}me".into())]), "joint rule file, set 1: a company set's name".into()),
            (file(vec![set("name", "Ac\u{202e}me".into())]), "joint rule file, set 1: a company set's name".into()),
            (file(vec![set("name", 5.into())]), "joint rule file, set 1: name: invalid type".into()),
            (file(vec![Value::Null]), "joint rule file, set 1: must be a JSON object".into()),
            (file(vec![good.clone(); MAX_SETS + 1]), "joint rule file: sets lists 65".into()),
            (r#"{"format": "solidcraft-joint-rules", "version": 2, "sets": []}"#.into(), "joint rule file: version must be 1, not 2".into()),
            (r#"{"format": "solidcraft-sheet-rules", "sets": []}"#.into(), "joint rule file: format must be".into()),
            (r#"{"format": "solidcraft-joint-rules", "sets": [], "extra": 1}"#.into(), "joint rule file: unknown field \"extra\"".into()),
            (r#"{"format": "solidcraft-joint-rules"}"#.into(), "joint rule file: sets must be a list".into()),
            (r#"{"format": "solidcraft-joint-rules", "sets": [{"edge_factor": NaN}]}"#.into(), "joint rule file: not valid JSON".into()),
            (format!("{}{}", "[".repeat(10_000), "]".repeat(10_000)), "joint rule file: not valid JSON".into()),
            ("[]".into(), "joint rule file: must be a JSON object".into()),
        ];
        // 300 KiB: refused for its size before it is parsed.
        let mut big = file(vec![good.clone()]);
        big.push_str(&" ".repeat(300 * 1024));
        cases.push((big, "joint rule file: size is".into()));
        // A NaN set written out reads back refused, not as a set.
        cases.push((write_file(&[Company { pitch_factor: f64::NAN, ..acme() }]), format!("{acme1}pitch_factor")));
        // A hostile key or value is shown cut short.
        cases.push((file(vec![set(&"k".repeat(100_000), 1.into())]), format!("{acme1}unknown field")));
        cases.push((file(vec![set("base", "x".repeat(100_000).into())]), format!("{acme1}base")));
        for (text, want) in cases {
            let e = read_file(text.as_bytes()).expect_err(&want);
            assert!(e.starts_with(&want), "{e}\nwanted {want}");
            assert!(e.chars().count() < 600, "{e}");
        }
    }
}
