//! Turn one current clearance row into a discussion. Only the engine supplies the pin and
//! the description. A reference is a freshness check, never authority to supply geometry.

use std::collections::HashMap;

use sha2::{Digest, Sha256};
use solidcraft_io::markups::MAX_COORD;

use super::{Compared, FoundPair, Measurement, SeenBody, compare, pair_review};
use crate::params::bad;
use crate::schema::clash_review::{ClashDecisionState, ClashMarkup, ClashReviewSaveCheckParams, ClashState, PairReview};
use crate::schema::clearance::SkipWithin;
use crate::{Result, Session};

pub(super) struct Places<'a> {
    settings: ClashReviewSaveCheckParams,
    complete: bool,
    session: HashMap<(&'a str, &'a str), &'a str>,
}

impl<'a> Places<'a> {
    pub(super) fn new(compared: &'a Compared) -> Self {
        let c = &compared.check;
        let reply = &compared.reply;
        let settings = ClashReviewSaveCheckParams {
            clearance: Some(c.clearance),
            min_volume: Some(c.min_volume),
            tolerance: Some(c.tolerance),
            skip_within: match c.skip_within.as_deref() {
                Some("occurrence") => Some(SkipWithin::Occurrence),
                Some("component") => Some(SkipWithin::Component),
                _ => None,
            },
            envelopes: Some(c.envelopes),
            ignore_thread_engagement: Some(c.ignore_thread_engagement),
        };
        let session =
            reply.intended.iter().map(|r| &r.pair).filter(|p| p.session).map(|p| ((p.a.as_str(), p.b.as_str()), p.reason.as_str())).collect();
        let complete = !reply.truncated
            && reply.unchecked.is_empty()
            && !crate::cmd::caller_cancelled()
            && compared.found.len() == reply.overlaps.len() + reply.near.len() + reply.intended.len();
        Self { settings, complete, session }
    }

    fn reason(&self, pair: &FoundPair) -> Option<&str> {
        self.session.get(&(pair.names.0.as_str(), pair.names.1.as_str())).copied()
    }

    /// Bind the two occurrence paths and maker ids, their positions, the exact measurement,
    /// the comparison, and both kinds of reason. Timing, cache hits and row indices may vary.
    pub(super) fn reference(&self, pair: &FoundPair, review: &PairReview) -> Option<ClashMarkup> {
        let identified = |body: &SeenBody| body.feature != 0 && body.stands.is_some();
        if !self.complete || !identified(&pair.now.a) || !identified(&pair.now.b) {
            return None;
        }
        let measurement = pair.measurement?;
        measurement.point(MAX_COORD)?;
        let bytes = serde_json::to_vec(&(&pair.names, &pair.now, measurement, &self.settings, review, self.reason(pair))).ok()?;
        let key = format!("{:x}", Sha256::digest(bytes));
        Some(ClashMarkup { a: pair.names.0.clone(), b: pair.names.1.clone(), check: self.settings.clone(), key })
    }
}

/// Inspect just the selected pair, with the settings the reviewer saw. In particular a body
/// that inherited a deleted occurrence's name must never inherit its discussion.
pub(in crate::cmd) fn for_markup(s: &Session, finding: &ClashMarkup, cmd: &str) -> Result<([f64; 3], String)> {
    let stale = || bad(cmd, "this clash is no longer the same measured finding. Run inspect.clearance with review again and select a current pair");
    if crate::cmd::caller_cancelled() || finding.key.len() != 64 || finding.a == finding.b {
        return Err(stale());
    }
    let st = s.world_state()?;
    for name in [&finding.a, &finding.b] {
        if st.bodies.iter().filter(|b| &b.name == name).count() != 1 {
            return Err(stale());
        }
    }
    let mut params = serde_json::to_value(&finding.check).map_err(|_| stale())?;
    params["pairs"] = serde_json::json!([[finding.a, finding.b]]);
    let compared = compare(s, &params, cmd)?;
    let [pair] = compared.found.as_slice() else { return Err(stale()) };
    let was = pair.saved.and_then(|k| s.doc.assembly.clash_review.findings.get(k));
    let review = pair_review(pair, was);
    let places = Places::new(&compared);
    let current = places.reference(pair, &review).ok_or_else(stale)?;
    if current.a != finding.a || current.b != finding.b || current.key != finding.key {
        return Err(stale());
    }
    let measurement = pair.measurement.ok_or_else(stale)?;
    let at = measurement.point(MAX_COORD).ok_or_else(stale)?;
    Ok((at, note(pair, measurement, &review, places.reason(pair))))
}

fn side(body: &SeenBody) -> String {
    let placement = if body.path.is_empty() { "root".to_string() } else { format!("occurrence {:?}", body.path) };
    let source = body.source.as_ref().map(|name| format!(", source {name:?}")).unwrap_or_default();
    format!("{:?} (feature {}, {placement}{source})", body.body, body.feature)
}

fn note(pair: &FoundPair, measurement: Measurement, review: &PairReview, session: Option<&str>) -> String {
    // The comparison may have reversed the bodies to match a saved pair. The endpoints
    // are always in the check's order, so put the body descriptions in that order too.
    let (a, b) = (&pair.now.a, &pair.now.b);
    let (a, b) = if a.body == pair.names.0 { (a, b) } else { (b, a) };
    let mut lines = vec![format!("{} and {}", side(a), side(b))];
    if let Some(name) = &pair.now.configuration {
        lines.push(format!("Configuration {name:?}"));
    }
    lines.push(match measurement {
        Measurement::Overlap { volume, center } => format!("Overlap {volume} mm³ at {center:?} mm"),
        Measurement::Gap { distance, from, to } => format!("Gap {distance} mm from {from:?} to {to:?} mm (clearance {} mm)", pair.now.clearance),
    });
    let state = match review.state {
        ClashState::New => "New",
        ClashState::Changed => "Changed",
        ClashState::Accepted => "Accepted",
        ClashState::ToFix => "To fix",
        ClashState::Open => "Open",
        ClashState::Fixed => "Fixed",
        ClashState::NotChecked => "Not checked",
    };
    let decision = match review.decision {
        Some(ClashDecisionState::Accepted) => "accepted",
        Some(ClashDecisionState::ToFix) => "to fix",
        Some(ClashDecisionState::Open) => "open",
        None => "none",
    };
    let reason = review.reason.as_ref().map(|r| format!(" ({r:?})")).unwrap_or_default();
    lines.push(format!("{state}. Saved decision: {decision}{reason}"));
    if let Some(reason) = session {
        lines.push(format!("Intended for this session: {reason:?}"));
    }
    if let Some(was) = &review.was {
        if let (Some(v), Some(c)) = (was.volume_mm3, was.center) {
            lines.push(format!("Previous overlap {v} mm³ at {c:?} mm"));
        } else if let Some(d) = was.distance_mm {
            lines.push(format!("Previous gap {d} mm"));
        }
    }
    if let Some(moved) = review.moved_mm {
        lines.push(format!("Moved by {moved} mm"));
    }
    lines.join("\n")
}
