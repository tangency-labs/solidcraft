//! When a join, pattern join, mirror combine or split leaves a [`Document::body_masses`] entry
//! misleading, the design saves a short record so commands and `assembly.mass_properties` can
//! say so without changing the weight numbers.

use serde::{Deserialize, Serialize};

/// What changed about a given body mass, tied to the feature that caused it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyMassCaveat {
    pub feature: u64,
    pub kind: BodyMassCaveatKind,
}

/// The situation a caveat describes; every variant names the bodies and kilograms involved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BodyMassCaveatKind {
    /// The body still has the given mass in `body_masses`, but more solid was merged into it.
    Partial { body: String, given_kg: f64, sum_kg: Option<f64> },
    /// A consumed body's given mass is no longer stored; the survivor is named.
    Dropped { from: String, into: String, given_kg: f64 },
    /// A split-off piece weighs by material; the named body keeps the given mass.
    SplitPiece { body: String, piece: String, given_kg: f64 },
}

/// Rename bodies named in caveats when a body name changes.
pub fn remap_bodies(caveats: &mut [BodyMassCaveat], pairs: &[(&str, &str)]) {
    if pairs.is_empty() || caveats.is_empty() {
        return;
    }
    let map: std::collections::BTreeMap<&str, &str> = pairs.iter().copied().collect();
    let rename = |name: &mut String| {
        if let Some(next) = map.get(name.as_str()) {
            name.clone_from(&next.to_string());
        }
    };
    for caveat in caveats {
        match &mut caveat.kind {
            BodyMassCaveatKind::Partial { body, .. } => rename(body),
            BodyMassCaveatKind::Dropped { from, into, .. } => {
                rename(from);
                rename(into);
            }
            BodyMassCaveatKind::SplitPiece { body, piece, .. } => {
                rename(body);
                rename(piece);
            }
        }
    }
}

/// Drop caveats that name a deleted body.
pub fn forget_bodies(caveats: &mut Vec<BodyMassCaveat>, gone: &std::collections::BTreeSet<String>) {
    caveats.retain(|c| !c.body_names().iter().any(|n| gone.contains(*n)));
}

/// Whether `caveat` names `body` in any of its fields.
pub fn mentions_body(caveat: &BodyMassCaveat, body: &str) -> bool {
    caveat.body_names().iter().any(|n| *n == body)
}

impl BodyMassCaveat {
    fn body_names(&self) -> Vec<&str> {
        match &self.kind {
            BodyMassCaveatKind::Partial { body, .. } => vec![body.as_str()],
            BodyMassCaveatKind::Dropped { from, into, .. } => vec![from.as_str(), into.as_str()],
            BodyMassCaveatKind::SplitPiece { body, piece, .. } => vec![body.as_str(), piece.as_str()],
        }
    }

    /// English text for command replies and mass reports.
    pub fn warning(&self) -> String {
        match &self.kind {
            BodyMassCaveatKind::Partial { body, given_kg, sum_kg } => {
                let mut out = format!(
                    "body `{body}` still has the given mass of {given_kg} kg, but it may no longer cover the whole body"
                );
                if let Some(sum) = sum_kg.filter(|s| s.is_finite() && *s > 0.0) {
                    out.push_str(&format!("; the pieces at material density sum to about {sum:.4} kg"));
                }
                out
            }
            BodyMassCaveatKind::Dropped { from, into, given_kg } => format!(
                "body `{from}` had a given mass of {given_kg} kg; it was dropped when `{from}` was joined into `{into}`"
            ),
            BodyMassCaveatKind::SplitPiece { body, piece, given_kg } => format!(
                "body `{piece}` weighs what its material says; `{body}` keeps the given mass of {given_kg} kg and does not include `{piece}`"
            ),
        }
    }
}