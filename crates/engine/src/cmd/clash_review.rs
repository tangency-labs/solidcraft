//! Reviewing the clashes of a design (`assembly.clash_review.set`, `.save_check` and `.list`, and
//! `inspect.clearance` with `review`, #39281): each pair that overlaps or comes too close can be
//! accepted, marked to fix or left open, a check can be saved, and a later check says what is new,
//! changed or fixed since. An accepted pair is an intended contact ([`super::intended_contacts`]),
//! so there is one place for each decision and the ones of an older design count.
//!
//! This file finds the bodies of the saved findings in the model again ([`Bodies::find`]); how one
//! finding compares with another is [`solidcraft_doc::clash_review`]'s. The check itself is
//! [`super::clearance::clearance`].

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use solidcraft_doc::clash_review::{
    Answer, ClashCheck, ClashDecision, Decision, MAX_CLASHES, SavedFinding, SeenBody, Stands, State, Unanswered, Undone, review,
};
use solidcraft_doc::motion::{ContactSide, IntendedContact};
use solidcraft_doc::{Document, ModelState};

use super::CommandSpec;
use super::clearance::{Checked, PairAnswer, clearance_worker_limit};
use super::intended_contacts::{saved_pair, side_info, sides};
use super::interference::{Decided, Declared};
use crate::params::{bad, bool_, finite, num, str_};
use crate::schema::clash_review::{
    ClashChange, ClashDecisionInfo, ClashDecisionState, ClashReviewList, ClashReviewListParams, ClashReviewSaveCheckParams, ClashReviewSaved,
    ClashReviewSet, ClashReviewSetParams, ClashState, FixedPair, NotCheckedPair, PairReview, ReviewCounts, ReviewSummary, SavedCheck,
};
use crate::schema::clearance::{Clearance, MAX_CLEARANCE, REVIEW_MESSAGE};
use crate::schema::intended_contacts::MAX_REASON;
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const SET_CONTRACT: TypedContract<ClashReviewSetParams> = TypedContract::new();
const SAVE_CHECK_CONTRACT: TypedContract<ClashReviewSaveCheckParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ClashReviewListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("assembly.clash_review.set", "Decide on Clash", crate::checked!("assembly.clash_review.set", set))
        .icon("interference")
        .contract(&SET_CONTRACT)
        .output(output_schema_for::<ClashReviewSet>)
        .params(
            "a, b: a body's name, or an occurrence's id or name (every body under it); state: \"accepted\" (meant to meet: the pair becomes an intended contact, as assembly.intended_contact.add saves it) | \"to_fix\" | \"open\" (not settled); \
             reason?: why (at most 500 characters; needed to accept a pair; left out, a pair decided the same way before keeps its reason); clearance?: mm (gaps below this are saved with the decision; default the last saved check's, else 0) \
             → decision {a, b: {body? | occurrence?, name, found}, state, reason?}, replaced (the pair had a decision before), removed? (a pair whose part is gone can only be set to open, which takes its decision out), findings (how many overlaps and gaps the two sides have now), count. \
             The overlap or gap the pair has now is saved with the decision: inspect.clearance with review: true says \"changed\" once it is another one, until the pair is decided again. A decision for two bodies counts over one for an occurrence they are in. One undo step",
        ),
    CommandSpec::new("assembly.clash_review.save_check", "Save Clash Check", crate::checked!("assembly.clash_review.save_check", save_check))
        .icon("interference")
        .contract(&SAVE_CHECK_CONTRACT)
        .output(output_schema_for::<ClashReviewSaved>)
        .params(
            "clearance?, min_volume?, tolerance?, skip_within?, envelopes?, ignore_thread_engagement?: as inspect.clearance takes them (default: the last saved check's, else inspect.clearance's) \
             → check {clearance, min_volume, tolerance, skip_within?, envelopes?, ignore_thread_engagement?, configuration?, findings: how many are saved}, counts {new, changed, open, to_fix, accepted, fixed, not_checked} (how the design compared with the check saved before). \
             Checks every solid body and saves the overlaps and gaps found, at most 10000, as what later checks are compared with. A decided pair keeps the values it was decided on, so a changed one stays changed until it is decided again; a finding that could not be checked is kept as it was; a fixed one is taken out, its decision stays. One undo step",
        ),
    CommandSpec::new("assembly.clash_review.list", "List Clash Decisions", crate::checked!("assembly.clash_review.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ClashReviewList>)
        .params("→ decisions: [{a, b: {body? | occurrence?, name, found}, state: accepted | to_fix | open, reason?}] (the intended contacts as accepted ones, then the others, in the order saved; a side the design no longer has is found: false and matches nothing), check? {clearance, min_volume, tolerance, …, findings} (the last saved check)"),
];

/// The `review` parameter of `inspect.clearance`.
pub(super) fn requested(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("review") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, REVIEW_MESSAGE)),
    }
}

/// The bodies of the model as a review sees them.
struct Bodies<'a> {
    s: &'a Session,
    st: &'a ModelState,
    by_name: HashMap<&'a str, usize>,
    by_maker: HashMap<u64, Vec<usize>>,
    /// The first body of a feature, at a place, with a name of its own: a pattern makes thousands
    /// with one feature, and each of them is looked up.
    by_place: HashMap<(u64, Vec<u64>, &'a str), usize>,
    /// Where each body of the model is.
    paths: Vec<Vec<u64>>,
}

/// Why a body a finding was saved with is not in the model.
enum Missing {
    /// It was deleted, or another body took it in.
    Gone,
    /// The feature that makes it is still there, but does not show it now: why.
    Hidden(String),
}

impl<'a> Bodies<'a> {
    fn new(s: &'a Session, st: &'a ModelState) -> Self {
        let mut by_maker: HashMap<u64, Vec<usize>> = HashMap::new();
        for (i, b) in st.bodies.iter().enumerate() {
            by_maker.entry(b.feature).or_default().push(i);
        }
        let named: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
        let paths: Vec<Vec<u64>> = st.bodies.iter().map(|b| named.get(&b.name).cloned().unwrap_or_default()).collect();
        let mut by_place = HashMap::new();
        for (i, (b, path)) in st.bodies.iter().zip(&paths).enumerate() {
            by_place.entry((b.feature, path.clone(), b.definition_name())).or_insert(i);
        }
        Bodies { s, st, by_name: st.bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect(), by_maker, by_place, paths }
    }

    fn name(&self, i: usize) -> &'a str {
        self.st.bodies.get(i).map_or("", |b| b.name.as_str())
    }

    fn source(&self, i: usize) -> &'a str {
        self.st.bodies.get(i).map_or("", |b| b.definition_name())
    }

    fn path(&self, i: usize) -> &[u64] {
        self.paths.get(i).map_or(&[], Vec::as_slice)
    }

    /// The body `seen` is now, as review markups find theirs: made by the same feature. A component
    /// placed more than once has it once at each place, so it is the one at the same place that
    /// counts, whatever it is called there now: deleting the first copy hands its name to the next.
    fn find(&self, seen: &SeenBody) -> Option<usize> {
        if seen.gone {
            return None;
        }
        let source = seen.source.as_deref().unwrap_or(&seen.body);
        if seen.feature != 0
            && let Some(&i) = self.by_place.get(&(seen.feature, seen.path.clone(), source))
        {
            return Some(i);
        }
        let made = self.by_maker.get(&seen.feature).filter(|_| seen.feature != 0).map_or(&[][..], Vec::as_slice);
        let mut here = made.iter().copied().filter(|&i| self.path(i) == seen.path);
        if let (Some(only), None) = (here.next(), here.next()) {
            return Some(only);
        }
        // Remade under its name by Convert to Sheet Metal, or saved without its feature.
        let remade = |i: &usize| {
            self.path(*i) == seen.path
                && self.st.bodies.get(*i).is_some_and(|b| seen.feature == 0 || super::markups::converted(&self.s.doc, b, seen.feature))
        };
        if let Some(i) = self.by_name.get(seen.body.as_str()).copied().filter(remade) {
            return Some(i);
        }
        // Put into a component since, or taken out of one: its place got longer or shorter.
        let mut regrouped =
            made.iter().copied().filter(|&i| self.source(i) == source && (self.path(i).ends_with(&seen.path) || seen.path.ends_with(self.path(i))));
        match (regrouped.next(), regrouped.next()) {
            (Some(i), None) => Some(i),
            _ => None,
        }
    }

    /// Why `seen`, saved in `configuration`, is not in the model.
    fn missing(&self, seen: &SeenBody, configuration: Option<&str>) -> Missing {
        let doc: &Document = &self.s.doc;
        if seen.gone || (seen.feature != 0 && doc.feature(seen.feature).is_none()) {
            return Missing::Gone;
        }
        let (what, active) = (format!("the body `{}`", seen.body), doc.configs.active.as_deref());
        if let Some(why) = super::markups::hidden_why(self.s, &[seen.feature], active, &what, &super::markups::MARKUP) {
            return Missing::Hidden(why);
        }
        if configuration != active {
            return Missing::Hidden(format!("{what} is not in this configuration; the finding was saved {}", in_configuration(configuration)));
        }
        if let Some(r) = self.s.model.results.iter().find(|r| r.id == seen.feature && r.error.is_some()) {
            return Missing::Hidden(format!("{what} is made by `{}`, which failed", r.name));
        }
        let placed = |id: &u64| doc.active_occurrences().any(|o| o.id == *id);
        if let Some(o) = seen.path.iter().filter(|id| !placed(id)).find_map(|id| doc.occurrences.iter().find(|o| o.id == *id)) {
            return Missing::Hidden(format!("{what} is under `{}`, which is not placed now", o.name));
        }
        Missing::Gone
    }

    /// Body `i` as a finding saves it.
    fn seen(&self, i: usize) -> Option<SeenBody> {
        let b = self.st.bodies.get(i)?;
        let source = b.definition_name();
        Some(SeenBody {
            body: b.name.clone(),
            source: (source != b.name).then(|| source.to_string()),
            feature: b.feature,
            path: self.path(i).to_vec(),
            gone: false,
            stands: b.measure().ok().and_then(|m| Stands::new(m.volume, b.radii(), m.centroid.into(), &b.support_frame())),
        })
    }

    /// The names of the bodies under `side`; the component envelopes under an occurrence only with
    /// `envelopes`, as a check takes them.
    fn under(&self, side: &ContactSide, envelopes: bool) -> Vec<&'a str> {
        match side {
            ContactSide::Body(name) => self.by_name.get_key_value(name.as_str()).map(|(n, _)| *n).into_iter().collect(),
            ContactSide::Occurrence(id) => {
                let known = super::envelopes::Envelopes::of(self.s, self.st);
                let inside = (0..self.st.bodies.len()).filter(|&i| self.path(i).contains(id)).map(|i| self.name(i));
                inside.filter(|name| known.by_default(name, envelopes)).collect()
            }
            ContactSide::GoneBody(_) => Vec::new(),
        }
    }
}

fn in_configuration(name: Option<&str>) -> String {
    name.map_or_else(|| "with no configuration".to_string(), |c| format!("in configuration `{c}`"))
}

/// What a name in the saved findings means in the model now.
#[derive(Clone, Copy, PartialEq)]
enum Means {
    Body(usize),
    Gone,
    /// A body that is not shown now, or one name saved for several bodies.
    Unsure,
}

/// The saved findings, with the bodies the model has them as.
struct SavedFindings<'a> {
    list: &'a [SavedFinding],
    /// Of each: its two bodies.
    now: Vec<[Option<usize>; 2]>,
    /// Which finding a pair of bodies (the lower number first) has; with `true`, the one away from
    /// the split that two cables join at.
    by_pair: HashMap<(usize, usize, bool), usize>,
    names: HashMap<&'a str, Means>,
    /// The other names a body was saved under.
    earlier: HashMap<usize, Vec<&'a str>>,
}

impl<'a> SavedFindings<'a> {
    fn new(bodies: &Bodies<'_>, list: &'a [SavedFinding]) -> Self {
        let mut now: Vec<[Option<usize>; 2]> = list.iter().map(|f| [bodies.find(&f.a), bodies.find(&f.b)]).collect();
        // Two findings can come down to one pair of bodies, when a feature made several bodies and
        // one is left. The pair is the finding's that was saved under its name, so those come first;
        // the body of the other finding is gone.
        let by_name = |seen: &SeenBody, i: usize| bodies.source(i) == seen.source.as_deref().unwrap_or(&seen.body);
        let mut by_pair = HashMap::new();
        for named_first in [true, false] {
            for (k, (f, pair)) in list.iter().zip(&mut now).enumerate() {
                let [Some(a), Some(b)] = *pair else { continue };
                let named = [by_name(&f.a, a), by_name(&f.b, b)];
                if (named == [true, true]) != named_first {
                    continue;
                }
                let key = (a.min(b), a.max(b), f.elsewhere);
                if a != b && !by_pair.contains_key(&key) {
                    by_pair.insert(key, k);
                } else if !named_first {
                    for (slot, named) in pair.iter_mut().zip(named) {
                        *slot = slot.filter(|_| named);
                    }
                }
            }
        }
        let mut names: HashMap<&str, Means> = HashMap::new();
        for (f, pair) in list.iter().zip(&now) {
            for (seen, i) in [(&f.a, pair[0]), (&f.b, pair[1])] {
                if seen.gone {
                    continue;
                }
                let means = match i {
                    Some(i) => Means::Body(i),
                    None if matches!(bodies.missing(seen, f.configuration.as_deref()), Missing::Gone) => Means::Gone,
                    None => Means::Unsure,
                };
                let known = names.entry(seen.body.as_str()).or_insert(means);
                if *known != means {
                    *known = Means::Unsure;
                }
            }
        }
        let mut earlier: HashMap<usize, Vec<&str>> = HashMap::new();
        for (name, means) in &names {
            if let Means::Body(i) = means
                && bodies.name(*i) != *name
            {
                earlier.entry(*i).or_default().push(name);
            }
        }
        SavedFindings { list, now, by_pair, names, earlier }
    }

    /// The sides that mean body `i` in a decision. A name that was another body's when the
    /// findings were saved says nothing about this one: the decision under it is the other's.
    fn sides_now(&self, bodies: &Bodies<'_>, i: usize) -> Vec<ContactSide> {
        let name = bodies.name(i);
        let own = Some(name).filter(|n| self.names.get(n).is_none_or(|m| *m == Means::Body(i)));
        let named = own.into_iter().chain(self.earlier.get(&i).into_iter().flatten().copied()).map(|n| ContactSide::Body(n.to_string()));
        named.chain(bodies.path(i).iter().copied().map(ContactSide::Occurrence)).collect()
    }
}

/// The sides that mean a body a finding was saved with, when the model does not have it.
fn sides_then(seen: &SeenBody) -> Vec<ContactSide> {
    let names = [ContactSide::GoneBody(seen.body.clone()), ContactSide::Body(seen.body.clone())];
    let named = names.into_iter().skip(usize::from(!seen.gone)).take(1);
    named.chain(seen.path.iter().copied().map(ContactSide::Occurrence)).collect()
}

/// A decision as a comparison carries it.
#[derive(Clone)]
struct Kept {
    state: Decision,
    reason: Option<String>,
    sides: (ContactSide, ContactSide),
}

impl From<Decided<'_>> for Kept {
    fn from(d: Decided<'_>) -> Self {
        Kept { state: d.state, reason: d.reason.map(str::to_string), sides: (d.sides.0.clone(), d.sides.1.clone()) }
    }
}

/// A pair the check found.
struct FoundPair {
    /// The two bodies as the check names them.
    names: (String, String),
    /// How they meet now, the bodies in the order of the saved finding when there is one.
    now: SavedFinding,
    /// Its place in the saved findings, when it has one.
    saved: Option<usize>,
    decision: Option<Kept>,
    state: State,
}

/// A saved finding the check did not find.
struct Absent {
    saved: usize,
    /// `None`: it was clear in the saved check already.
    state: Option<State>,
    /// Why it was not checked.
    why: String,
    /// Which of its bodies are gone, by name.
    gone: Vec<String>,
    decision: Option<Kept>,
}

/// A check compared with the saved one.
struct Compared {
    reply: Clearance,
    check: ClashCheck,
    found: Vec<FoundPair>,
    absent: Vec<Absent>,
    /// The pairs the check could not measure that no saved finding stands for.
    unmeasured: Vec<NotCheckedPair>,
}

/// `p` with the saved check's settings where it leaves them out.
fn with_saved_settings(s: &Session, p: &Value) -> Value {
    let mut out = p.as_object().cloned().unwrap_or_default();
    if let Some(saved) = &s.doc.assembly.clash_review.check {
        let limit = |v: f64, max: f64| finite(v).filter(|v| (0.0..=max).contains(v)).map(|v| json!(v));
        let skip = saved.skip_within.as_deref().filter(|w| ["occurrence", "component"].contains(w));
        for (key, value) in [
            ("clearance", limit(saved.clearance, MAX_CLEARANCE)),
            ("min_volume", limit(saved.min_volume, f64::MAX)),
            ("tolerance", limit(saved.tolerance, 1.0)),
            ("skip_within", skip.map(|w| json!(w))),
            ("envelopes", Some(json!(saved.envelopes))),
            ("ignore_thread_engagement", Some(json!(saved.ignore_thread_engagement))),
        ] {
            // `null` is a setting left out, but `skip_within: null` says that no pair is skipped.
            let given = out.get(key).is_some_and(|v| !v.is_null() || key == "skip_within");
            if let (Some(value), false) = (value, given) {
                out.insert(key.into(), value);
            }
        }
    }
    Value::Object(out)
}

/// The settings of a check that ran with `p`, the defaults filled in.
fn settings(s: &Session, p: &Value) -> ClashCheck {
    ClashCheck {
        clearance: num(p, "clearance").unwrap_or(0.0),
        min_volume: num(p, "min_volume").unwrap_or(super::clearance::MIN_VOLUME),
        tolerance: num(p, "tolerance").unwrap_or(super::clearance::TOLERANCE),
        skip_within: str_(p, "skip_within").map(str::to_string),
        envelopes: bool_(p, "envelopes").unwrap_or(false),
        ignore_thread_engagement: bool_(p, "ignore_thread_engagement").unwrap_or(false),
        configuration: s.doc.configs.active.clone(),
    }
}

/// Runs the check `p` asks for and compares it with the saved one.
fn compare(s: &Session, p: &Value, cmd: &str) -> Result<Compared> {
    // As the check places them: a finding saves where its bodies stand.
    let st = s.assembled(s.world_state()?);
    let bodies = Bodies::new(s, &st);
    let saved = SavedFindings::new(&bodies, &s.doc.assembly.clash_review.findings);
    // The saved pairs that are still there, for what the check says of those it does not find.
    let there: Vec<(usize, [String; 2])> = saved
        .now
        .iter()
        .enumerate()
        .filter_map(|(k, pair)| match *pair {
            [Some(a), Some(b)] => Some((k, [bodies.name(a).to_string(), bodies.name(b).to_string()])),
            _ => None,
        })
        .collect();
    let asked: Vec<[String; 2]> = there.iter().map(|(_, names)| names.clone()).collect();
    let Checked { reply, found, answers, elsewhere } = super::clearance::clearance(s, p, cmd, Some(&asked))?;
    let answers: HashMap<usize, PairAnswer> = there.iter().map(|(k, _)| *k).zip(answers).collect();
    // Two cables that join at a split can come near each other again away from it: that gap is a
    // finding of its own, with a saved one of its own.
    let mut found: Vec<_> = found.into_iter().map(|(a, b, value)| (a, b, value, false)).collect();
    let mut answers_elsewhere: HashMap<(usize, usize), PairAnswer> = HashMap::new();
    for (a, b, answer, value) in elsewhere {
        let (Some(&i), Some(&j)) = (bodies.by_name.get(a.as_str()), bodies.by_name.get(b.as_str())) else { continue };
        answers_elsewhere.insert((i.min(j), i.max(j)), answer);
        found.extend(value.map(|value| (a, b, value, true)));
    }
    let check = settings(s, p);
    let decided = Declared::new(s);

    // Each body's volume, shape and place once, in parallel: placed copies share their part's.
    let used: Vec<usize> = {
        let mut seen = HashSet::new();
        found.iter().flat_map(|(a, b, ..)| [a, b]).filter_map(|n| bodies.by_name.get(n.as_str()).copied()).filter(|i| seen.insert(*i)).collect()
    };
    let threads = clearance_worker_limit(used.len(), solidcraft_kernel::available_memory_bytes());
    let measured = solidcraft_kernel::map_with_local_pools(&used, threads, |&i| Ok(bodies.seen(i)));
    // Tests stand in for a worker that fails.
    #[cfg(test)]
    let measured = super::clearance::unmeshed_tests::lose_worker(measured);
    let mut seen: HashMap<usize, SeenBody> = HashMap::with_capacity(used.len());
    for (&i, body) in used.iter().zip(measured) {
        // A worker that failed says nothing about its body's pairs: no answer, not one without them.
        if let Some(body) = body.map_err(crate::EngineError::from)? {
            seen.insert(i, body);
        }
    }

    let mut was_found = HashSet::new();
    let mut pairs = Vec::with_capacity(found.len());
    for (a, b, value, elsewhere) in found {
        let (Some(&i), Some(&j)) = (bodies.by_name.get(a.as_str()), bodies.by_name.get(b.as_str())) else { continue };
        let (Some(first), Some(second)) = (seen.get(&i).cloned(), seen.get(&j).cloned()) else { continue };
        let mut now = SavedFinding {
            a: first,
            b: second,
            value,
            clearance: check.clearance,
            min_volume: check.min_volume,
            configuration: check.configuration.clone(),
            cleared: false,
            elsewhere,
        };
        let at = saved.by_pair.get(&(i.min(j), i.max(j), elsewhere)).copied();
        if let Some(k) = at {
            was_found.insert(k);
            if saved.now.get(k).is_some_and(|pair| pair[0] == Some(j)) {
                now = now.swapped();
            }
        }
        let decision = decided.decided(&saved.sides_now(&bodies, i), &saved.sides_now(&bodies, j)).map(Kept::from);
        let was = at.and_then(|k| saved.list.get(k));
        let Some(state) = review(decision.as_ref().map(|d| d.state), was, Answer::Found(&now), &check) else { continue };
        pairs.push(FoundPair { names: (a, b), now, saved: at, decision, state });
    }

    let mut absent = Vec::new();
    for (k, (f, pair)) in saved.list.iter().zip(&saved.now).enumerate() {
        if was_found.contains(&k) {
            continue;
        }
        let mut answer = answers.get(&k);
        if f.elsewhere
            && let [Some(i), Some(j)] = *pair
        {
            match answers_elsewhere.get(&(i.min(j), i.max(j))) {
                Some(away) => answer = Some(away),
                // The pair is not listed as a split now: its one row is about all of the two cables.
                None if answer == Some(&PairAnswer::Found) => continue,
                None => {}
            }
        }
        let (mut gone, mut hidden) = (Vec::new(), None);
        for (seen, i) in [(&f.a, pair[0]), (&f.b, pair[1])] {
            if i.is_none() {
                match bodies.missing(seen, f.configuration.as_deref()) {
                    Missing::Gone => gone.push(seen.body.clone()),
                    Missing::Hidden(why) => hidden = hidden.or(Some(why)),
                }
            }
        }
        let sides = |seen: &SeenBody, i: Option<usize>| i.map_or_else(|| sides_then(seen), |i| saved.sides_now(&bodies, i));
        let decision = decided.decided(&sides(&f.a, pair[0]), &sides(&f.b, pair[1])).map(Kept::from);
        let state_of = |now: Answer<'_>| review(decision.as_ref().map(|d| d.state), Some(f), now, &check);
        let (state, why) = if !gone.is_empty() {
            // Whatever the settings and wherever the other one is: a body that is gone clashes with none.
            ((!f.cleared).then_some(State::Fixed), String::new())
        } else if let Some(why) = hidden {
            (state_of(Answer::NotMeasured), why)
        } else {
            match answer {
                Some(PairAnswer::Clear) => (state_of(Answer::Clear), f.unanswered_by(&check).map(|u| unanswered(u, f, &check)).unwrap_or_default()),
                Some(PairAnswer::Unmeasured(why)) => (state_of(Answer::NotMeasured), why.clone()),
                Some(PairAnswer::LeftOut) => (state_of(Answer::NotMeasured), "this check leaves the pair out".to_string()),
                Some(PairAnswer::Found) => {
                    (state_of(Answer::NotMeasured), "a threaded part in its tapped hole, left out with `ignore_thread_engagement`".to_string())
                }
                None => (state_of(Answer::NotMeasured), "the check did not reach it".to_string()),
            }
        };
        absent.push(Absent { saved: k, state, why, gone, decision });
    }
    let unmeasured = reply.unchecked.iter().filter_map(|u| {
        let b = u.b.as_deref()?;
        let (&i, &j) = (bodies.by_name.get(u.a.as_str())?, bodies.by_name.get(b)?);
        // What could not be measured of a split is the rest of the two cables.
        let pair = (i.min(j), i.max(j));
        if saved.by_pair.contains_key(&(pair.0, pair.1, answers_elsewhere.contains_key(&pair))) {
            return None;
        }
        let decision = decided.decided(&saved.sides_now(&bodies, i), &saved.sides_now(&bodies, j));
        Some(NotCheckedPair {
            a: u.a.clone(),
            b: b.to_string(),
            why: u.reason.clone(),
            was: None,
            decision: decision.as_ref().map(|d| d.state.into()),
            reason: decision.and_then(|d| d.reason).map(str::to_string),
        })
    });
    let unmeasured = unmeasured.collect();
    Ok(Compared { reply, check, found: pairs, absent, unmeasured })
}

/// Why a pair measured clear is not called fixed.
fn unanswered(why: Unanswered, f: &SavedFinding, check: &ClashCheck) -> String {
    match why {
        Unanswered::Configuration => {
            let (then, now) = (in_configuration(f.configuration.as_deref()), in_configuration(check.configuration.as_deref()));
            format!("saved {then}, checked {now}")
        }
        Unanswered::Clearance => format!("saved with a clearance of {} mm, checked with {} mm", f.clearance, check.clearance),
        Unanswered::MinVolume => format!("saved with a least volume of {} mm³, checked with {} mm³", f.min_volume, check.min_volume),
    }
}

impl Compared {
    /// How many pairs are in each state.
    fn counts(&self) -> ReviewCounts {
        let mut counts = ReviewCounts::default();
        let states = self.found.iter().map(|f| f.state).chain(self.absent.iter().filter_map(|x| x.state));
        states.for_each(|state| counts.add(state.into()));
        counts.not_checked += self.unmeasured.len();
        counts
    }
}

fn pair_review(f: &FoundPair, was: Option<&SavedFinding>) -> PairReview {
    let change = match f.state {
        State::Changed(change) => Some(change),
        _ => None,
    };
    PairReview {
        state: f.state.into(),
        decision: f.decision.as_ref().map(|d| d.state.into()),
        reason: f.decision.as_ref().and_then(|d| d.reason.clone()),
        change: change.map(|c| if c.moved.is_some() { ClashChange::Moved } else { ClashChange::Value }),
        was: change.and(was).map(|w| w.value.into()),
        moved_mm: change.and_then(|c| c.moved),
    }
}

/// `inspect.clearance` with `review`: its reply, each pair with its state, and what became of the
/// saved findings.
pub(super) fn reviewed(s: &Session, p: &Value, cmd: &str) -> Result<Clearance> {
    let compared = compare(s, &with_saved_settings(s, p), cmd)?;
    let kept = &s.doc.assembly.clash_review;
    let counts = compared.counts();
    let mut states: HashMap<(&str, &str, bool), PairReview> = HashMap::new();
    for f in &compared.found {
        let was = f.saved.and_then(|k| kept.findings.get(k));
        states.insert((f.names.0.as_str(), f.names.1.as_str(), f.now.elsewhere), pair_review(f, was));
    }
    let mut fixed = Vec::new();
    let mut not_checked = Vec::new();
    for x in &compared.absent {
        let Some(f) = kept.findings.get(x.saved) else { continue };
        let decision = x.decision.as_ref().map(|d| ClashDecisionState::from(d.state));
        let reason = x.decision.as_ref().and_then(|d| d.reason.clone());
        let (a, b, was) = (f.a.body.clone(), f.b.body.clone(), f.value.into());
        match x.state.map(ClashState::from) {
            Some(ClashState::Fixed) => fixed.push(FixedPair { a, b, was, decision, reason, gone: x.gone.clone() }),
            Some(_) => not_checked.push(NotCheckedPair { a, b, why: x.why.clone(), was: Some(was), decision, reason }),
            None => {}
        }
    }
    not_checked.extend(compared.unmeasured);
    let mut reply = compared.reply;
    for row in &mut reply.overlaps {
        row.review = states.remove(&(row.pair.a.as_str(), row.pair.b.as_str(), false));
    }
    for row in &mut reply.near {
        // A pair that is also in `intended` is here for its gap away from the split.
        let (a, b) = (row.pair.a.as_str(), row.pair.b.as_str());
        row.review = states.remove(&(a, b, true)).or_else(|| states.remove(&(a, b, false)));
    }
    for row in &mut reply.intended {
        row.review = states.remove(&(row.pair.a.as_str(), row.pair.b.as_str(), false));
    }
    reply.review = Some(ReviewSummary {
        compared_with: kept.check.as_ref().map(|c| SavedCheck::of(c, kept.findings.iter().filter(|f| !f.cleared).count())),
        counts,
        fixed,
        not_checked,
    });
    Ok(reply)
}

/// Brings the names in the saved findings and decisions up to date with the bodies they stand for:
/// a copy that took the name of a deleted one keeps its own decisions, and the deleted one's no
/// longer match anything.
pub(super) fn follow_names(s: &mut Session) -> Result<()> {
    let kept = &s.doc.assembly.clash_review.findings;
    if kept.is_empty() {
        return Ok(());
    }
    let st = s.world_state()?;
    let bodies = Bodies::new(s, &st);
    let saved = SavedFindings::new(&bodies, kept);
    let mut renamed: HashMap<String, Option<(String, Option<String>)>> = HashMap::new();
    for (name, means) in &saved.names {
        match means {
            Means::Body(i) if bodies.name(*i) != *name && saved.names.get(bodies.name(*i)) != Some(&Means::Unsure) => {
                let (now, source) = (bodies.name(*i), bodies.source(*i));
                renamed.insert(name.to_string(), Some((now.to_string(), (source != now).then(|| source.to_string()))));
            }
            Means::Gone if bodies.by_name.contains_key(name) => {
                renamed.insert(name.to_string(), None);
            }
            _ => {}
        }
    }
    if renamed.is_empty() {
        return Ok(());
    }
    let assembly = &mut s.doc_mut().assembly;
    let contacts = assembly.intended_contacts.iter_mut().flat_map(|c| [&mut c.a, &mut c.b]);
    for side in contacts.chain(assembly.clash_review.decisions.iter_mut().flat_map(|d| [&mut d.a, &mut d.b])) {
        let ContactSide::Body(name) = side else { continue };
        match renamed.get(name) {
            Some(Some((now, _))) => *name = now.clone(),
            Some(None) => *side = ContactSide::GoneBody(std::mem::take(name)),
            None => {}
        }
    }
    for body in assembly.clash_review.findings.iter_mut().flat_map(|f| [&mut f.a, &mut f.b]).filter(|b| !b.gone) {
        match renamed.get(&body.body) {
            Some(Some((now, source))) => (body.body, body.source) = (now.clone(), source.clone()),
            Some(None) => body.gone = true,
            None => {}
        }
    }
    Ok(())
}

/// Notes how the bodies under `a` and `b` meet now as what the decision on the two was made on,
/// and says how many overlaps and gaps that is. A pair with a decision of its own keeps its
/// values, and so does one that cannot be measured.
pub(super) fn note_values(s: &mut Session, a: &ContactSide, b: &ContactSide, clearance: Option<f64>, cmd: &str) -> Result<usize> {
    let compared = {
        let st = s.world_state()?;
        let bodies = Bodies::new(s, &st);
        // Every overlap and gap between the two, also a pair the saved check leaves out.
        let mut p = with_saved_settings(s, &json!({"skip_within": null, "ignore_thread_engagement": false}));
        let envelopes = bool_(&p, "envelopes").unwrap_or(false);
        if let Some(p) = p.as_object_mut() {
            p.insert("bodies".into(), json!(bodies.under(a, envelopes)));
            p.insert("against".into(), json!(bodies.under(b, envelopes)));
            if let Some(clearance) = clearance {
                p.insert("clearance".into(), json!(clearance));
            }
        }
        compare(s, &p, cmd)?
    };
    let ours = |d: &Option<Kept>| d.as_ref().is_some_and(|d| (&d.sides.0 == a && &d.sides.1 == b) || (&d.sides.0 == b && &d.sides.1 == a));
    let found = compared.found.len();
    let findings = &mut s.doc_mut().assembly.clash_review.findings;
    for x in compared.absent.iter().filter(|x| x.state == Some(State::Fixed) && x.gone.is_empty() && ours(&x.decision)) {
        if let Some(f) = findings.get_mut(x.saved) {
            f.cleared = true;
        }
    }
    for f in compared.found.into_iter().filter(|f| ours(&f.decision)) {
        match f.saved.and_then(|k| findings.get_mut(k)) {
            Some(old) => *old = f.now,
            None => findings.push(f.now),
        }
    }
    if findings.len() > MAX_CLASHES {
        return Err(too_many(cmd));
    }
    Ok(found)
}

fn too_many(cmd: &str) -> crate::EngineError {
    bad(cmd, format!("a design saves at most {MAX_CLASHES} findings: use a smaller `clearance` or a larger `min_volume`"))
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn info(s: &Session, st: &ModelState, a: &ContactSide, b: &ContactSide, state: ClashDecisionState, reason: Option<&str>) -> ClashDecisionInfo {
    ClashDecisionInfo { a: side_info(s, st, a), b: side_info(s, st, b), state, reason: reason.map(str::to_string) }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.clash_review.set";
    let state = match str_(p, "state") {
        Some("accepted") => ClashDecisionState::Accepted,
        Some("to_fix") => ClashDecisionState::ToFix,
        Some("open") => ClashDecisionState::Open,
        _ => return Err(bad(cmd, "`state` must be \"accepted\", \"to_fix\" or \"open\"")),
    };
    let given = str_(p, "reason").map(str::trim).filter(|r| !r.is_empty());
    if given.is_some_and(|r| r.chars().count() > MAX_REASON) {
        return Err(bad(cmd, format!("`reason` is longer than {MAX_REASON} characters")));
    }
    let clearance = match p.get("clearance") {
        None | Some(Value::Null) => None,
        Some(_) => match num(p, "clearance").filter(|c| (0.0..=MAX_CLEARANCE).contains(c)) {
            Some(c) => Some(c),
            None => return Err(bad(cmd, crate::schema::clearance::up_to_message("clearance", MAX_CLEARANCE))),
        },
    };
    follow_names(s)?;
    let (a, b) = match sides(s, p, cmd) {
        Ok(sides) => sides,
        // A part that is gone has no clash to decide on: all that is left is to take its decision out.
        Err(e) => return if state == ClashDecisionState::Open { take_out(s, p, cmd, e) } else { Err(e) },
    };

    let assembly = &s.doc.assembly;
    let contact = assembly.intended_contacts.iter().position(|c| c.is_pair(&a, &b));
    let undone = assembly.clash_review.decisions.iter().position(|d| d.is_pair(&a, &b));
    let before = undone.and_then(|k| assembly.clash_review.decisions.get(k)).filter(|d| ClashDecisionState::from(Decision::from(d.state)) == state);
    let before = before.and_then(|d| d.reason.as_deref());
    let accepted = contact.and_then(|k| assembly.intended_contacts.get(k)).map(|c| c.reason.as_str());
    let reason = given.or(if state == ClashDecisionState::Accepted { accepted } else { before }).map(str::to_string);
    if state == ClashDecisionState::Accepted && reason.is_none() {
        return Err(bad(cmd, "`reason` is required to accept a pair: why the two are meant to meet"));
    }
    let (of_contacts, of_decisions) = (assembly.intended_contacts.len(), assembly.clash_review.decisions.len());
    let full = if state == ClashDecisionState::Accepted {
        contact.is_none() && of_contacts >= MAX_CLASHES
    } else {
        undone.is_none() && of_decisions >= MAX_CLASHES
    };
    if full {
        return Err(bad(cmd, format!("a design saves at most {MAX_CLASHES} decisions")));
    }

    let assembly = &mut s.doc_mut().assembly;
    let undone_state = match state {
        ClashDecisionState::Accepted => None,
        ClashDecisionState::ToFix => Some(Undone::ToFix),
        ClashDecisionState::Open => Some(Undone::Open),
    };
    if let Some(state) = undone_state {
        assembly.intended_contacts.retain(|c| !c.is_pair(&a, &b));
        let decision = ClashDecision { a: a.clone(), b: b.clone(), state, reason: reason.clone() };
        match undone.and_then(|k| assembly.clash_review.decisions.get_mut(k)) {
            Some(old) => *old = decision,
            None => assembly.clash_review.decisions.push(decision),
        }
    } else {
        assembly.clash_review.decisions.retain(|d| !d.is_pair(&a, &b));
        let reason = reason.clone().unwrap_or_default();
        match contact.and_then(|k| assembly.intended_contacts.get_mut(k)) {
            Some(old) => old.reason = reason,
            None => assembly.intended_contacts.push(IntendedContact { a: a.clone(), b: b.clone(), reason }),
        }
    }
    let findings = note_values(s, &a, &b, clearance, cmd)?;
    let st = s.world_state()?;
    let decision = info(s, &st, &a, &b, state, reason.as_deref());
    let replaced = contact.is_some() || undone.is_some();
    reply(cmd, ClashReviewSet { decision, replaced, removed: false, findings, count: count(s), param_warnings: Vec::new() })
}

/// How many decisions the design saves.
fn count(s: &Session) -> usize {
    s.doc.assembly.intended_contacts.len() + s.doc.assembly.clash_review.decisions.len()
}

/// Takes out the decision on a pair whose part the design no longer has; `error`: what to say when
/// there is none.
fn take_out(s: &mut Session, p: &Value, cmd: &str, error: crate::EngineError) -> Result<Value> {
    let (Some(a), Some(b)) = (p.get("a"), p.get("b")) else { return Err(error) };
    let st = s.world_state()?;
    let assembly = &s.doc.assembly;
    let contact = saved_pair(s, &st, [a, b], cmd, assembly.intended_contacts.iter().map(|c| (&c.a, &c.b)));
    let undone = saved_pair(s, &st, [a, b], cmd, assembly.clash_review.decisions.iter().map(|d| (&d.a, &d.b)));
    let (sides, reason) = match (contact.and_then(|k| assembly.intended_contacts.get(k)), undone.and_then(|k| assembly.clash_review.decisions.get(k)))
    {
        (Some(c), _) => ((c.a.clone(), c.b.clone()), Some(c.reason.clone())),
        (None, Some(d)) => ((d.a.clone(), d.b.clone()), d.reason.clone()),
        (None, None) => return Err(error),
    };
    let decision = info(s, &st, &sides.0, &sides.1, ClashDecisionState::Open, reason.as_deref());
    let assembly = &mut s.doc_mut().assembly;
    assembly.intended_contacts.retain(|c| !c.is_pair(&sides.0, &sides.1));
    assembly.clash_review.decisions.retain(|d| !d.is_pair(&sides.0, &sides.1));
    reply(cmd, ClashReviewSet { decision, replaced: true, removed: true, findings: 0, count: count(s), param_warnings: Vec::new() })
}

fn save_check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.clash_review.save_check";
    follow_names(s)?;
    let compared = compare(s, &with_saved_settings(s, p), cmd)?;
    let counts = compared.counts();
    let old = &s.doc.assembly.clash_review.findings;
    let mut findings: Vec<SavedFinding> = Vec::with_capacity(compared.found.len());
    for f in compared.found {
        // What was decided was decided on the values of then.
        let decided_on = f.saved.filter(|_| f.decision.is_some()).and_then(|k| old.get(k));
        findings.push(decided_on.map_or(f.now, |was| SavedFinding { cleared: false, ..was.clone() }));
    }
    for x in &compared.absent {
        let Some(was) = old.get(x.saved) else { continue };
        match x.state {
            Some(State::NotChecked) => findings.push(was.clone()),
            // Gone for good, or nobody decided on it: nothing to compare with later.
            _ if !x.gone.is_empty() || x.decision.is_none() => {}
            _ => findings.push(SavedFinding { cleared: true, ..was.clone() }),
        }
    }
    if findings.len() > MAX_CLASHES {
        return Err(too_many(cmd));
    }
    let check = SavedCheck::of(&compared.check, findings.iter().filter(|f| !f.cleared).count());
    let kept = &mut s.doc_mut().assembly.clash_review;
    (kept.findings, kept.check) = (findings, Some(compared.check));
    reply(cmd, ClashReviewSaved { check, counts, param_warnings: Vec::new() })
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let st = s.world_state()?;
    let assembly = &s.doc.assembly;
    let accepted = assembly.intended_contacts.iter().map(|c| info(s, &st, &c.a, &c.b, ClashDecisionState::Accepted, Some(&c.reason)));
    let undone = assembly.clash_review.decisions.iter().map(|d| info(s, &st, &d.a, &d.b, Decision::from(d.state).into(), d.reason.as_deref()));
    let review = &assembly.clash_review;
    let check = review.check.as_ref().map(|c| SavedCheck::of(c, review.findings.iter().filter(|f| !f.cleared).count()));
    reply("assembly.clash_review.list", ClashReviewList { decisions: accepted.chain(undone).collect(), check, param_warnings: Vec::new() })
}
