//! Interspace pins in a source package. Check the binding and byte identity at the
//! file boundary. Only an independent verifier can decide geometric compatibility.
use super::invalid;
use crate::Result;
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use solidcraft_doc::part_source::ContractBinding;
use solidcraft_format::container::{Reader, digest};
use solidscript_lab::{DefinitionKind, ExprKind, Kind, SourceFile, parse_file};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

// Limits include repeated references to a shared contract.
const MAX_CONTRACT: usize = 2 << 20;
const MAX_RESOLVED: usize = 16 << 20;

/// Reject duplicate keys before a map can silently discard them. Decode escaped
/// names first. This applies to the outer package manifest and all nested objects.
pub(super) fn unique_json(bytes: &[u8]) -> Result<Value> {
    struct Unique(Value);
    struct Checked;
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            d.deserialize_any(Checked).map(Unique)
        }
    }
    impl<'de> Visitor<'de> for Checked {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("JSON with unique keys")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> std::result::Result<Value, M::Error> {
            let mut object = serde_json::Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if object.contains_key(&key) {
                    return Err(M::Error::custom("duplicate JSON key"));
                }
                object.insert(key, map.next_value::<Unique>()?.0);
            }
            Ok(Value::Object(object))
        }
        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> std::result::Result<Value, S::Error> {
            let mut values = Vec::new();
            while let Some(Unique(v)) = seq.next_element()? {
                values.push(v);
            }
            Ok(Value::Array(values))
        }
        fn visit_bool<E: Error>(self, v: bool) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_str<E: Error>(self, v: &str) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_unit<E: Error>(self) -> std::result::Result<Value, E> {
            Ok(Value::Null)
        }
        fn visit_i64<E: Error>(self, v: i64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_u64<E: Error>(self, v: u64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
        fn visit_f64<E: Error>(self, v: f64) -> std::result::Result<Value, E> {
            Ok(v.into())
        }
    }
    serde_json::from_slice::<Unique>(bytes).map(|v| v.0).map_err(invalid)
}

fn identifier(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'))
}

// The header and feature namespace belong to this binding. Numeric tolerances,
// topology, placement and evidence remain the Interspace reader's responsibility.
fn check_contract(binding: &ContractBinding) -> Result<()> {
    if binding.bytes.len() > MAX_CONTRACT || digest(&binding.bytes) != binding.sha256 {
        return Err(invalid("Interspace contract size or digest mismatch"));
    }
    let doc = unique_json(&binding.bytes)?;
    if !doc.as_object().is_some_and(|v| v.len() == 8)
        || doc.get("format").and_then(Value::as_str) != Some("interspace/1")
        || !identifier(&binding.id)
        || !identifier(&binding.revision)
        || doc.get("id").and_then(Value::as_str) != Some(&binding.id)
        || doc.get("revision").and_then(Value::as_str) != Some(&binding.revision)
        || !matches!(doc.get("unit").and_then(Value::as_str), Some("m" | "mm"))
        || !doc.get("frame").is_some_and(Value::is_object)
    {
        return Err(invalid("Interspace contract header disagrees with its pin or is unsupported"));
    }
    let mut names = HashSet::new();
    for kind in ["profiles", "permitted", "excluded"] {
        let entries = doc
            .get(kind)
            .and_then(Value::as_array)
            .filter(|a| a.len() <= 1024 && (!a.is_empty() || kind == "excluded"))
            .ok_or_else(|| invalid("invalid Interspace requirement list"))?;
        for entry in entries {
            let volume = if kind == "excluded" { entry.get("volume") } else { Some(entry) };
            let name = volume.and_then(|v| v.get("id")).and_then(Value::as_str);
            if !name.is_some_and(|s| identifier(s) && names.insert(s)) {
                return Err(invalid("invalid or duplicate Interspace requirement identifier"));
            }
        }
    }
    Ok(())
}

fn declared(doc: &SourceFile, source: &str, target: &str) -> bool {
    // Quoted Partdown titles may contain dots. The last component is always a local identifier.
    let Some((owner, name)) = target.rsplit_once('.') else { return false };
    let Some(def) = doc.definitions.iter().find(|d| d.name == owner) else { return false };
    let Some(item) = def.items.iter().find(|i| i.name == name) else { return false };
    if item.kind == Kind::Frame {
        return true;
    }
    if def.kind != DefinitionKind::Assembly || !matches!(item.kind, Kind::Use | Kind::Occurrence) {
        return false;
    }
    let Some(ExprKind::Call { callee, .. }) = item.values.first().and_then(|&i| doc.expressions.get(i)).map(|e| &e.kind) else { return false };
    let Some(kind) = doc.expressions.get(*callee).and_then(|e| source.get(e.span.clone())) else { return false };
    match item.kind {
        Kind::Use => matches!(kind, "part" | "assembly"),
        _ => doc.definitions.iter().any(|d| d.name == kind && matches!(d.kind, DefinitionKind::Part | DefinitionKind::Assembly)),
    }
}

fn validate(bindings: &[ContractBinding], source: &str) -> Result<()> {
    if bindings.is_empty() {
        return Ok(());
    }
    let doc = parse_file(source).map_err(invalid)?;
    let mut targets = HashSet::new();
    let mut revisions = HashMap::new();
    let mut available = MAX_RESOLVED;
    for pin in bindings {
        if !targets.insert(&pin.target) || pin.target.trim() != pin.target || !declared(&doc, source, &pin.target) {
            return Err(invalid("Interspace target must uniquely name a declared frame or occurrence"));
        }
        if revisions.insert((&pin.id, &pin.revision), &pin.sha256).is_some_and(|sha| *sha != pin.sha256) {
            return Err(invalid("conflicting bytes for the same Interspace revision"));
        }
        available = available.checked_sub(pin.bytes.len()).ok_or_else(|| invalid("Interspace payload budget"))?;
        check_contract(pin)?;
    }
    Ok(())
}

pub(super) fn manifest(bindings: &[ContractBinding], source: &str) -> Result<Option<Value>> {
    validate(bindings, source)?;
    Ok((!bindings.is_empty())
        .then(|| Value::Array(bindings.iter().map(|p| json!({"target":p.target,"id":p.id,"revision":p.revision,"sha256":p.sha256})).collect())))
}

pub(super) fn read<R: Read + Seek>(reader: &mut Reader<R>, manifest: Option<&Value>, source: &str) -> Result<Vec<ContractBinding>> {
    let entries = match manifest {
        None => &[][..],
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => return Err(invalid("expected Interspace binding list")),
    };
    let mut bindings = Vec::new();
    let mut referenced = HashSet::new();
    let mut available = MAX_RESOLVED;
    for entry in entries {
        if !entry.as_object().is_some_and(|o| o.len() == 4) {
            return Err(invalid("invalid Interspace pin"));
        }
        let field = |key: &str| entry.get(key).and_then(Value::as_str).map(String::from).ok_or_else(|| invalid("missing Interspace pin field"));
        let sha256 = field("sha256")?;
        let path = format!("blobs/{sha256}.interspace");
        let bytes = reader.limited_blob_named(&path, "interspace", MAX_CONTRACT.min(available))?.to_vec();
        available -= bytes.len();
        referenced.insert(path);
        bindings.push(ContractBinding { target: field("target")?, id: field("id")?, revision: field("revision")?, sha256, bytes });
    }
    if reader.part_names().iter().any(|n| n.ends_with(".interspace") && !referenced.contains(n)) {
        return Err(invalid("unreferenced Interspace contract"));
    }
    validate(&bindings, source)?;
    Ok(bindings)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solidcraft_format::container::Writer;
    use std::io::Cursor;

    const DESIGN: &str = r#"partdown 3
assembly "Tray v1.2" {
    param rise = 2 mm
    frame seat = place(origin:[0,0,rise])
    use insert = part("insert.part")
    joint fasten = fixed(seat, insert.world)
}"#;
    const CONTRACT: &str = r#"{
        "format": "interspace/1", "id": "seat", "revision": "rev.2", "unit": "mm",
        "frame": {"origin":["0","0","0"],"x":["1","0","0"],"y":["0","1","0"]},
        "profiles": [{"id":"pad","kind":"circular-contact","frame":{"origin":["0","0","0"],"x":["1","0","0"],"y":["0","1","0"]},
            "radius":"1","tolerance":"0.1","continuity":"none"}],
        "permitted": [{"id":"tray","lo":["-4","-4","-2"],"hi":["4","4","0"]}],
        "excluded": []
    }
"#;

    fn pin(target: &str, text: &str) -> ContractBinding {
        ContractBinding {
            target: target.into(),
            id: "seat".into(),
            revision: "rev.2".into(),
            sha256: digest(text.as_bytes()),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn reader(bytes: &[u8]) -> Reader<Cursor<Vec<u8>>> {
        let mut archive = Writer::new(super::super::LIMITS);
        archive.part(&format!("blobs/{}.interspace", digest(CONTRACT.as_bytes())), bytes, true).unwrap();
        Reader::new(Cursor::new(archive.finish().unwrap()), super::super::LIMITS).unwrap()
    }

    #[test]
    fn a_shared_contract_keeps_the_publishers_bytes_and_rejects_stale_pins() {
        let pins = [pin("Tray v1.2.seat", CONTRACT), pin("Tray v1.2.insert", CONTRACT)];
        let list = manifest(&pins, DESIGN).unwrap().unwrap();
        let bytes = CONTRACT.as_bytes();
        let loaded = read(&mut reader(bytes), Some(&list), DESIGN).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].bytes, bytes);
        assert_eq!(manifest(&loaded, DESIGN).unwrap().as_ref(), Some(&list));
        assert!(read(&mut reader(bytes), Some(&list), &DESIGN.replace("seat", "top")).is_err());
        assert!(read(&mut reader(CONTRACT.trim().as_bytes()), Some(&list), DESIGN).is_err());
        assert!(read(&mut reader(bytes), None, DESIGN).is_err());
    }

    #[test]
    fn a_root_part_can_pin_a_named_frame_and_edits_recheck_the_target() {
        let plate = include_str!("../../tests/partdown/base.part");
        let binding = pin("Base plate.mount", CONTRACT);
        let list = manifest(&[binding], plate).unwrap().unwrap();
        let edited = plate.replace("48 mm", "60 mm");
        assert!(read(&mut reader(CONTRACT.as_bytes()), Some(&list), &edited).is_ok());
        let stale = plate.replace("frame mount", "frame new_mount");
        assert!(read(&mut reader(CONTRACT.as_bytes()), Some(&list), &stale).is_err());
        assert!(manifest(&[pin("Base plate.bolts", CONTRACT)], plate).is_err());
    }

    #[test]
    fn only_unambiguous_frames_occurrences_and_artifact_revisions_are_accepted() {
        let target = "Tray v1.2.seat";
        for bad in ["seat", "Tray v1.2.rise", "Tray v1.2.fasten", "Tray v1.2.insert.top", "Tray v1.2.seat "] {
            assert!(manifest(&[pin(bad, CONTRACT)], DESIGN).is_err());
        }
        assert!(manifest(&[pin(target, CONTRACT), pin(target, CONTRACT)], DESIGN).is_err());
        assert!(manifest(&[pin(target, CONTRACT), pin("Tray v1.2.insert", CONTRACT.trim())], DESIGN).is_err());
        for bad in [
            CONTRACT.replace("rev.2", "rev.3"),
            CONTRACT.replace("interspace/1", "interspace/2"),
            CONTRACT.replace("tray", "pad"),
            CONTRACT.replace(r#""id":"pad""#, r#""id":"bad","\u0069d":"pad""#),
        ] {
            assert!(manifest(&[pin(target, &bad)], DESIGN).is_err());
        }
        assert!(unique_json(br#"{"interspace":[{"target":"one","target":"two"}]}"#).is_err());
    }
}
