//! `weld.part.library`: the kinds of weld-on parts with their sizes.

use serde_json::Value;

use super::{Group, WeldKind, What, default_length, kind, kinds};
use crate::params::bad;
use crate::schema::weld_on::{WeldPartKind, WeldPartLibrary, WeldPartSize};
use crate::{Result, Session};

const CMD: &str = "weld.part.library";

fn listed(k: &'static WeldKind) -> WeldPartKind {
    WeldPartKind {
        id: k.id,
        group: match k.group {
            Group::Stud => "stud",
            Group::Nut => "nut",
            Group::Screw => "screw",
            Group::Earthing => "earthing",
            Group::Pin => "pin",
            Group::Boss => "boss",
            Group::Plate => "plate",
        },
        what: match k.what {
            What::Stud => "stud",
            What::Nut => "nut",
            What::Screw => "screw",
            What::Tab => "tab",
            What::Pin => "pin",
        },
        name: k.name,
        label: k.label,
        standard: k.standard,
        source: k.source,
        one_maker: k.one_maker,
        processes: k.processes.to_vec(),
        materials: k.materials.to_vec(),
        keys: k.keys.to_vec(),
        proposed: k.proposed.to_vec(),
        sizes: k
            .rows
            .iter()
            .map(|row| WeldPartSize {
                size: row.size,
                dims: row.dims.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect(),
                lengths: row.lengths.to_vec(),
                default_length: default_length(row),
            })
            .collect(),
    }
}

pub(super) fn library(_s: &mut Session, p: &Value) -> Result<Value> {
    let kinds = match p.get("kind") {
        None | Some(Value::Null) => kinds().map(listed).collect(),
        Some(Value::String(id)) => vec![listed(kind(id).ok_or_else(|| bad(CMD, format!("unknown kind `{id}`")))?)],
        Some(_) => return Err(bad(CMD, "`kind` must be text")),
    };
    let reply = WeldPartLibrary { groups: vec!["stud", "nut", "screw", "earthing", "pin", "boss", "plate"], kinds, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}
