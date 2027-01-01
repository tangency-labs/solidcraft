//! Save symmetric Thicken selections with distinct source and inner skin names.
//! Older designs with numbered offset skins are rewritten to the same exact faces.
//! The last release warns about the newer format and keeps fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    crate::symmetric_thicken_skin_names::migrate(v, |s| s.split_once('@').map_or((s, String::new()), |(base, rest)| (base, format!("@{rest}"))))
}
