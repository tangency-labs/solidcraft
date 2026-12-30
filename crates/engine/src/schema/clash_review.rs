//! Contract and reply types for `assembly.clash_review.*` in `cmd/clash_review.rs`, and what
//! `inspect.clearance` says with `review` (#39281): the decisions on clashes a design saves, and
//! what a new check says since the last saved one.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::clash_review::{ClashCheck, Decision, Found, State};

use super::clearance::{SkipWithin, clearance, clearance_schema, envelopes_key, ignore_thread_engagement_key};
use super::clearance::{min_volume, min_volume_schema, tolerance, tolerance_schema};
use super::intended_contacts::ContactSideInfo;
use super::motion::PartRef;

/// Save what was decided about a pair of parts that clash or come too close: accepted (they are
/// meant to meet), to fix, or open (not settled). The overlap or gap the pair has now is saved with
/// it, so a later check says when it is another one. A pair decided again takes the new decision
/// and the new values. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ClashReviewSetParams {
    /// One side: a body's name, or an occurrence's id or name, which means every body under it.
    pub a: PartRef,
    /// The other side, in the same forms.
    pub b: PartRef,
    pub state: ClashDecisionState,
    /// Why, such as "press fit". Needed to accept a pair; left out, a pair decided the same way
    /// before keeps its reason.
    #[serde(default)]
    #[schemars(length(max = 500))]
    pub reason: Option<String>,
    /// Gaps below this are saved with the decision, in mm: 0 to 1 000 000 (default: the last saved
    /// check's, else 0).
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
}

/// Check the whole design and save what it finds as the check to compare later ones with. A
/// decided pair keeps the values it was decided on, so a changed one stays changed until it is
/// decided again; a finding that could not be checked is kept as it was. One undo step.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ClashReviewSaveCheckParams {
    /// Pairs closer than this are findings, in mm: 0 to 1 000 000. As every setting here, it is
    /// the last saved check's when left out, else the default of `inspect.clearance` (0).
    #[serde(default, deserialize_with = "clearance")]
    #[schemars(schema_with = "clearance_schema")]
    pub clearance: Option<f64>,
    /// Smaller overlaps count as contact, in mm³ (0.01).
    #[serde(default, deserialize_with = "min_volume")]
    #[schemars(schema_with = "min_volume_schema")]
    pub min_volume: Option<f64>,
    /// A gap below this is contact, in mm: 0 to 1 (1e-6).
    #[serde(default, deserialize_with = "tolerance")]
    #[schemars(schema_with = "tolerance_schema")]
    pub tolerance: Option<f64>,
    #[serde(default)]
    pub skip_within: Option<SkipWithin>,
    /// True checks each component envelope instead of the bodies inside it (false).
    #[serde(default, deserialize_with = "envelopes_key")]
    pub envelopes: Option<bool>,
    /// True leaves out a threaded part in a tapped hole of its own thread (false).
    #[serde(default, deserialize_with = "ignore_thread_engagement_key")]
    pub ignore_thread_engagement: Option<bool>,
}

/// No parameters: `assembly.clash_review.list` lists every decision.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ClashReviewListParams {}

/// What a person decided about a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClashDecisionState {
    /// They are meant to meet. The same as an intended contact (`assembly.intended_contact.add`).
    Accepted,
    /// A clash to be fixed.
    ToFix,
    /// Not settled yet.
    Open,
}

impl From<Decision> for ClashDecisionState {
    fn from(d: Decision) -> Self {
        match d {
            Decision::Accepted => ClashDecisionState::Accepted,
            Decision::ToFix => ClashDecisionState::ToFix,
            Decision::Open => ClashDecisionState::Open,
        }
    }
}

/// A pair's state, seen from the last saved check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClashState {
    /// Not in the last saved check, and nothing decided.
    New,
    /// The overlap, the gap or the place is another one than the one decided on, or than the one
    /// in the last saved check when nothing was decided.
    Changed,
    /// As it was, and not settled.
    Open,
    /// As it was, to be fixed.
    ToFix,
    /// As it was, accepted.
    Accepted,
    /// In the last saved check, and measured clear now.
    Fixed,
    /// In the last saved check, or decided, and not measured by this check. Never read as fixed.
    NotChecked,
}

impl From<State> for ClashState {
    fn from(s: State) -> Self {
        match s {
            State::New => ClashState::New,
            State::Changed(_) => ClashState::Changed,
            State::Open => ClashState::Open,
            State::ToFix => ClashState::ToFix,
            State::Accepted => ClashState::Accepted,
            State::Fixed => ClashState::Fixed,
            State::NotChecked => ClashState::NotChecked,
        }
    }
}

/// What changed about a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClashChange {
    /// The overlap is at another place of one of the bodies, also round a centre that stayed, or
    /// the bodies moved against each other, by more than 0.1 mm (`moved_mm`). The overlap or gap
    /// may be another one as well.
    Moved,
    /// The shared volume or the gap differs by more than 1 % and by more than the check's
    /// `min_volume` or `tolerance`.
    Value,
}

/// What a check compares a pair with: the overlap or the gap it had.
#[derive(Clone, Debug, Default, Serialize, JsonSchema)]
pub struct ClashValue {
    /// The volume the two shared, when they overlapped (mm³).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_mm3: Option<f64>,
    /// Where that volume had its centre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 3]>,
    /// How far apart they were, when they did not overlap (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance_mm: Option<f64>,
}

impl From<Found> for ClashValue {
    fn from(f: Found) -> Self {
        match f {
            Found::Overlap { volume, center, .. } => ClashValue { volume_mm3: Some(volume), center: Some(center), distance_mm: None },
            Found::Gap(d) => ClashValue { distance_mm: Some(d), ..ClashValue::default() },
        }
    }
}

/// What became of a pair since the last saved check.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct PairReview {
    pub state: ClashState,
    /// What was decided about the pair; absent when nobody did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ClashDecisionState>,
    /// The reason saved with the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For a changed pair: what changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ClashChange>,
    /// For a changed pair: the overlap or gap it is compared with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<ClashValue>,
    /// For a pair that moved: how far (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_mm: Option<f64>,
    /// Pass this whole object as `finding` to `markup.from_clash`. Only a current, exactly
    /// measured pair in a complete check has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<ClashMarkup>,
}

/// What to check again. No position, measurement or decision comes from the caller.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClashMarkup {
    pub a: String,
    pub b: String,
    pub check: ClashReviewSaveCheckParams,
    /// Identifies both placements and the reviewed result at the time it was read.
    pub key: String,
}

/// Open a discussion at a measured clash. The design and its saved decisions stay as they are.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClashMarkupParams {
    /// The complete `review.markup` of an overlap, near pair or intended pair from inspect.clearance.
    pub finding: ClashMarkup,
    /// An optional comment after the measured result.
    #[serde(default)]
    pub text: Option<String>,
    /// The camera to recall when opening the markup.
    #[serde(default)]
    pub view: Option<super::markups::MarkupView>,
    /// Who is leaving the note (default: agent).
    #[serde(default)]
    pub by: Option<String>,
    /// A markup set file. Defaults to the one beside the design.
    #[serde(default)]
    pub set: Option<String>,
}

/// How a check compares with the last saved one.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReviewSummary {
    /// The last saved check; absent when the design has none, and every pair nobody decided about
    /// is new.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared_with: Option<SavedCheck>,
    pub counts: ReviewCounts,
    /// The saved findings that are gone: their bodies were measured clear of each other, or one of
    /// them is not in the design any more (`gone`).
    pub fixed: Vec<FixedPair>,
    /// The saved findings this check does not answer, and the pairs of `unchecked`, with why.
    pub not_checked: Vec<NotCheckedPair>,
}

/// How many pairs are in each state.
#[derive(Clone, Copy, Debug, Default, Serialize, JsonSchema)]
pub struct ReviewCounts {
    pub new: usize,
    pub changed: usize,
    pub open: usize,
    pub to_fix: usize,
    pub accepted: usize,
    pub fixed: usize,
    pub not_checked: usize,
}

impl ReviewCounts {
    pub fn add(&mut self, state: ClashState) {
        let n = match state {
            ClashState::New => &mut self.new,
            ClashState::Changed => &mut self.changed,
            ClashState::Open => &mut self.open,
            ClashState::ToFix => &mut self.to_fix,
            ClashState::Accepted => &mut self.accepted,
            ClashState::Fixed => &mut self.fixed,
            ClashState::NotChecked => &mut self.not_checked,
        };
        *n += 1;
    }
}

/// A saved finding that is gone.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FixedPair {
    pub a: String,
    pub b: String,
    /// The overlap or gap it had.
    pub was: ClashValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ClashDecisionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Which of the two the design no longer has, by the name it had. Absent when it has both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
}

/// A pair that was not checked.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NotCheckedPair {
    pub a: String,
    pub b: String,
    /// Why it was not.
    pub why: String,
    /// The overlap or gap saved of it; absent for a pair the last saved check did not find.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<ClashValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ClashDecisionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The saved check: its settings, as `inspect.clearance` takes them, and how much it found.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SavedCheck {
    pub clearance: f64,
    pub min_volume: f64,
    pub tolerance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_within: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub envelopes: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_thread_engagement: bool,
    /// The configuration that was active. Absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
    /// How many findings are saved to compare with.
    pub findings: usize,
}

impl SavedCheck {
    pub fn of(check: &ClashCheck, findings: usize) -> Self {
        SavedCheck {
            clearance: check.clearance,
            min_volume: check.min_volume,
            tolerance: check.tolerance,
            skip_within: check.skip_within.clone(),
            envelopes: check.envelopes,
            ignore_thread_engagement: check.ignore_thread_engagement,
            configuration: check.configuration.clone(),
            findings,
        }
    }
}

/// A saved decision.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ClashDecisionInfo {
    pub a: ContactSideInfo,
    pub b: ContactSideInfo,
    pub state: ClashDecisionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What `assembly.clash_review.set` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ClashReviewSet {
    /// The decision as saved.
    pub decision: ClashDecisionInfo,
    /// Whether the pair had a decision before.
    pub replaced: bool,
    /// Whether the decision was taken out: a pair whose part is gone, set to open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// How many overlaps and gaps the two sides have now.
    pub findings: usize,
    /// How many decisions the design saves now, the intended contacts among them.
    pub count: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `assembly.clash_review.save_check` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ClashReviewSaved {
    /// The check as saved.
    pub check: SavedCheck,
    /// How the design compared with the check saved before.
    pub counts: ReviewCounts,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `assembly.clash_review.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ClashReviewList {
    /// Every decision: the intended contacts as accepted ones, then those to fix and open, each in
    /// the order saved.
    pub decisions: Vec<ClashDecisionInfo>,
    /// The last saved check. Absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<SavedCheck>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
