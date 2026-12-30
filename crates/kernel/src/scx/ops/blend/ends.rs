//! How a blend ends at the end of a picked edge (scx PF9234, behaviour decision 206): the rule a
//! Fillet or Chamfer asks for all its ends and for single ones ([`EndRules`]), taken to scx's
//! `BlendOptions::ends` and `end_at`, and what each end was built by, for the feature to save.
//!
//! A feature holds its rules for the blends it makes ([`end_rules_scope`]); worker threads share
//! the scope ([`held`], [`within`]). With none held, or where every rule is
//! [`EndStyle::AsBefore`], nothing here runs and scx is asked as it was before the choice.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use scx_blend::{BlendAsk, BlendEnd, BlendOptions, Blended, EndAt, EndChoice, EndsNow, InsertError, NoChoice, OldRule};
use scx_brep::{Brep, EdgeId, VertexId};
use scx_num::error::ErrorKind;
use scx_num::vector3d::Point3;
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel_api::modelling::{BuiltEnds, EndRule, EndRules, EndStyle, OfferedEnd};
use solidcraft_values::Vec3;

use crate::failure::location::Site;
use crate::{Body, Result};

/// The rules a scope holds, and what the blends made under it built.
#[derive(Debug)]
pub(crate) struct Held {
    rules: EndRules,
    built: Mutex<BuiltEnds>,
}

thread_local! {
    static HELD: std::cell::RefCell<Option<Arc<Held>>> = const { std::cell::RefCell::new(None) };
}

/// What [`end_rules_scope`] holds: this thread's blends end by its rules until it is dropped, when
/// the ones held before it are back. It belongs to its thread.
#[must_use = "the rules hold only while the scope is kept"]
#[derive(Debug)]
pub struct EndRulesScope {
    before: Option<Arc<Held>>,
    held: Arc<Held>,
    own_thread: std::marker::PhantomData<*const ()>,
}

impl EndRulesScope {
    /// What the blends made under the scope so far built, on whichever thread.
    #[must_use]
    pub fn built(&self) -> BuiltEnds {
        self.held.built.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for EndRulesScope {
    fn drop(&mut self) {
        HELD.with(|h| *h.borrow_mut() = self.before.take());
    }
}

/// Every blend this thread makes ends by `rules` until the returned scope is dropped.
pub fn end_rules_scope(rules: EndRules) -> EndRulesScope {
    let built = Mutex::new(BuiltEnds { ends: Vec::new(), used: vec![false; rules.at.len()] });
    let held = Arc::new(Held { rules, built });
    EndRulesScope { before: HELD.with(|h| h.borrow_mut().replace(held.clone())), held, own_thread: std::marker::PhantomData }
}

/// What this thread's [`EndRulesScope`] holds, for the worker threads of
/// [`crate::par::map_on_threads`] to take.
pub(crate) fn held() -> Option<Arc<Held>> {
    HELD.with(|h| h.borrow().clone())
}

/// `f` with this thread's blends ending as `held` says, another thread's scope.
pub(crate) fn within<R>(held: Option<Arc<Held>>, f: impl FnOnce() -> R) -> R {
    struct Back(Option<Arc<Held>>);
    impl Drop for Back {
        fn drop(&mut self) {
            HELD.with(|h| *h.borrow_mut() = self.0.take());
        }
    }
    let _back = Back(HELD.with(|h| std::mem::replace(&mut *h.borrow_mut(), held)));
    f()
}

/// scx's style. [`EndStyle::StopAtWall`] is ours: [`asked`] settles it end by end ([`stops_at_wall`]), and
/// an end it leaves alone keeps the rule from before the choice.
fn asked_style(style: EndStyle) -> scx_blend::EndStyle {
    match style {
        EndStyle::AsBefore | EndStyle::StopAtWall => scx_blend::EndStyle::AsBefore,
        EndStyle::Square => scx_blend::EndStyle::Square,
        EndStyle::RunOn => scx_blend::EndStyle::RunOn,
    }
}

fn style_of(style: scx_blend::EndStyle) -> EndStyle {
    match style {
        scx_blend::EndStyle::AsBefore => EndStyle::AsBefore,
        scx_blend::EndStyle::Square => EndStyle::Square,
        scx_blend::EndStyle::RunOn => EndStyle::RunOn,
    }
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// Whether a style changes something at `end`: at an end without a choice every rule gives the same, but where the
/// opening widens behind the wall and scx can't follow it with this blend ([`NoChoice::NotFollowed`]), or what is
/// behind it could not be read. The rule from before the choice may have gone on there, and Stop does not.
fn chooses(choice: &EndChoice) -> bool {
    !matches!(choice, EndChoice::None(NoChoice::EndsOnFace | NoChoice::SheetEdge | NoChoice::EndsOnWall))
}

/// Whether [`EndStyle::StopAtWall`] stops the blend at `end` (behaviour decision 216): a wall ends the edge, and a
/// blend could go on past it all the same. Where the part goes on smoothly, where nothing goes on, and where what is
/// there can't be read, the end is as before the choice.
fn stops_at_wall(end: &BlendEnd) -> bool {
    matches!(end.default, EndsNow::OnFace { .. }) && matches!(end.choice, EndChoice::Offered | EndChoice::None(NoChoice::NotFollowed))
}

/// Something the feature says of an end that was not built by the rule kept for it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Note {
    /// The end kept the rule from before the choice, which no style gives there (or it could not be
    /// read), beside an end that asks one by name: built by this one.
    Nearest { built: EndStyle, read: bool },
    /// The end's own rule is to run on, and it has no choice.
    NoChoice,
    /// The end's own rule is to run on, and a wall ends the edge there, past which scx runs on no more: it did
    /// into a part that gets wider in a step until 0.5.0, and will again (scx PF12622). The rule is kept.
    AtWall,
    /// The end's own rule is to run on, and scx can't build this blend over the opening there.
    NotFollowed,
    /// An end's rule is to run on, and what is past it could not be read.
    Unread,
}

/// One end of the blend with the rule it is built by.
#[derive(Debug, Clone)]
struct Planned {
    edge: EdgeId,
    vertex: VertexId,
    point: Vec3,
    along: Vec3,
    /// What it is built by.
    style: EndStyle,
    /// Its rule among the scope's.
    rule: Option<usize>,
    note: Option<Note>,
    /// Whether it is an earlier feature's end, blended again with this one's
    /// ([`earlier_ends`]): not this feature's to save.
    earlier: bool,
    /// Whether a style changes something there ([`chooses`]).
    chooses: bool,
    /// Whether [`EndStyle::StopAtWall`] settled its style, which it does again at each build: there is
    /// nothing to save.
    by_wall: bool,
}

/// A blend's options with its ends' rules, and what to say and save once it is built.
pub(super) struct Asked<'a> {
    pub(super) opts: Cow<'a, BlendOptions>,
    plan: Option<Plan>,
}

struct Plan {
    held: Option<Arc<Held>>,
    ends: Vec<Planned>,
    /// The scope's rules that another rule for the same end stands for.
    stood_for: Vec<usize>,
}

/// How near an end a point picked for it lies: as an edge pick.
fn reach(brep: &Brep) -> f64 {
    let diagonal = brep.bounding_box().map_or(0.0, |b| {
        let (lo, hi) = (b.min(), b.max());
        v3(hi).dist(v3(lo))
    });
    diagonal * 0.05 + 1e-3
}

/// Each of `rules` with the end of `ends` it is for, one rule an end: the nearest first. A saved
/// rule goes to an end the edge leaves the same way, however far the edge has moved since; one just
/// picked, to an end within `reach` of its point.
fn matched(rules: &[EndRule], ends: &[(Vec3, Vec3)], reach: f64) -> Vec<Option<usize>> {
    let mut pairs: Vec<(bool, f64, usize, usize)> = Vec::new();
    for (i, rule) in rules.iter().enumerate() {
        for (j, (point, direction)) in ends.iter().enumerate() {
            let far = point.dist(rule.at);
            let fits = match rule.along {
                Some(along) => same_way(along, *direction),
                None => far <= reach,
            };
            if fits && far.is_finite() {
                // What the user picked comes before what a build recorded.
                pairs.push((!rule.picked, far, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut of = vec![None; rules.len()];
    let mut taken = vec![false; ends.len()];
    for (_, _, i, j) in pairs {
        let (Some(slot @ None), Some(free @ false)) = (of.get_mut(i), taken.get_mut(j)) else { continue };
        *slot = Some(j);
        *free = true;
    }
    of
}

/// The style of an end and what is said of it, for the rule `rule` (its style, whether it was built
/// before) or the rule of all ends, `all`.
fn style_at(end: &BlendEnd, rule: Option<(EndStyle, bool)>, all: EndStyle) -> (EndStyle, Option<Note>) {
    match (rule, &end.choice) {
        // The feature is built without it, and says so. (scx refuses a request that names it.)
        (Some((EndStyle::RunOn, _)), EndChoice::None(NoChoice::NotFollowed)) => (EndStyle::Square, Some(Note::NotFollowed)),
        (Some((EndStyle::RunOn, _)), EndChoice::None(NoChoice::BehindUnread)) => (EndStyle::Square, Some(Note::Unread)),
        (Some((EndStyle::RunOn, _)), EndChoice::None(NoChoice::EndsOnWall)) => (EndStyle::Square, Some(Note::AtWall)),
        (Some((EndStyle::RunOn, _)), EndChoice::None(_)) => (EndStyle::Square, Some(Note::NoChoice)),
        // Saved, so it could be read once; one just picked is scx's to refuse, by name.
        (Some((EndStyle::RunOn, true)), EndChoice::Unread(_)) => (EndStyle::Square, Some(Note::Unread)),
        (Some((style, _)), _) => (style, None),
        (None, _) => (all, None),
    }
}

/// `opts` for the blend of `asks` on `brep` under this thread's scopes ([`super::scoped_options`])
/// with its ends' rules. `opts.end_at` lists earlier features' ends blended again with it.
pub(super) fn asked<'a>(brep: &Brep, asks: &[BlendAsk], opts: &'a BlendOptions) -> std::result::Result<Asked<'a>, InsertError> {
    let opts = super::scoped_options(opts);
    let held = held();
    let rules = held.as_deref().map(|h| &h.rules);
    if opts.end_at.is_empty() && rules.is_none_or(|r| !r.asks_a_style()) {
        return Ok(Asked { opts, plan: None });
    }
    let all = rules.map_or(EndStyle::AsBefore, |r| r.all);
    let rules: &[EndRule] = rules.map_or(&[], |r| r.at.as_slice());
    let mut opts = opts;
    let as_before = |x: &EndAt| x.style == scx_blend::EndStyle::AsBefore;
    // A new blend asks nothing by name of its own: without an end to stop it is built as before the choice.
    let unasked = all == EndStyle::StopAtWall && rules.is_empty() && opts.end_at.iter().all(as_before);
    let ends = match crate::scx::with_cx(|cx| scx_blend::blend_ends(brep, asks, &opts, cx)) {
        // Ends that can't be read stand in the way of no blend that asks nothing of them: the blend itself
        // says what is wrong with it.
        Err(e) if unasked && !matches!(e.kind(), ErrorKind::Exhausted | ErrorKind::Cancelled) => {
            opts.to_mut().end_at.clear();
            return Ok(Asked { opts, plan: None });
        }
        ends => ends?,
    };
    let earlier = |e: &BlendEnd| opts.end_at.iter().find(|x| x.edge == e.edge && x.vertex == e.vertex);
    let own: Vec<usize> = ends.iter().enumerate().filter(|(_, e)| earlier(e).is_none()).map(|(i, _)| i).collect();
    let places: Vec<(Vec3, Vec3)> =
        own.iter().filter_map(|i| ends.get(*i)).map(|e| (v3(e.point), Vec3::new(e.direction.x, e.direction.y, e.direction.z))).collect();
    let reach = reach(brep);
    let of = matched(rules, &places, reach);
    let mut planned: Vec<Planned> = Vec::with_capacity(ends.len());
    for (i, end) in ends.iter().enumerate() {
        let rule = own.iter().position(|x| *x == i).and_then(|j| of.iter().position(|r| *r == Some(j)));
        let (style, note) = match earlier(end) {
            Some(x) => (style_of(x.style), None),
            None => style_at(end, rule.and_then(|r| rules.get(r)).map(|r| (r.style, r.along.is_some())), all),
        };
        let by_wall = style == EndStyle::StopAtWall;
        let style = match style {
            EndStyle::StopAtWall if stops_at_wall(end) => EndStyle::Square,
            EndStyle::StopAtWall => EndStyle::AsBefore,
            style => style,
        };
        planned.push(Planned {
            edge: end.edge,
            vertex: end.vertex,
            point: v3(end.point),
            along: Vec3::new(end.direction.x, end.direction.y, end.direction.z),
            style,
            rule,
            note,
            earlier: earlier(end).is_some(),
            chooses: chooses(&end.choice),
            by_wall,
        });
    }
    // An end left as before whose shape no style gives, beside one stopped where the rule before stopped as well:
    // all of it is as before, which stops the one and keeps the shape of the other.
    let unlike = planned.iter().zip(&ends).any(|(p, e)| p.chooses && p.style == EndStyle::AsBefore && !matches!(e.old_rule, OldRule::Is(_)));
    let stops_anyway = |p: &Planned, e: &BlendEnd| p.by_wall && e.old_rule == OldRule::Is(scx_blend::EndStyle::Square);
    if unlike && planned.iter().zip(&ends).all(|(p, e)| !p.chooses || p.style == EndStyle::AsBefore || stops_anyway(p, e)) {
        planned.iter_mut().for_each(|p| p.style = EndStyle::AsBefore);
    }
    if unasked && planned.iter().all(|p| !p.chooses || p.style == EndStyle::AsBefore) {
        opts.to_mut().end_at.clear();
        return Ok(Asked { opts, plan: None });
    }
    // The rule from before the choice and a style by name don't mix unless a style gives what that
    // rule did (scx's `blend_end_at_rule_before`): the nearest is built, and said.
    // An end without a choice is the same by every rule: it neither asks a style nor needs one.
    if planned.iter().any(|p| p.chooses && p.style != EndStyle::AsBefore) {
        for (p, end) in planned.iter_mut().zip(&ends).filter(|(p, _)| p.chooses && p.style == EndStyle::AsBefore) {
            let (built, read) = match end.old_rule {
                OldRule::Is(_) => continue,
                OldRule::NoEquivalent { nearest } => (style_of(nearest), true),
                _ => (EndStyle::Square, false),
            };
            // Only an end with a choice runs on.
            let built = if matches!(end.choice, EndChoice::Offered) { built } else { EndStyle::Square };
            p.style = built;
            p.note = Some(Note::Nearest { built, read });
        }
    }
    let end_at = planned
        .iter()
        .filter(|p| p.chooses && asked_style(p.style) != asked_style(all))
        .map(|p| EndAt { edge: p.edge, vertex: p.vertex, style: asked_style(p.style) })
        .collect();
    // A saved rule whose end the user has since picked for another: nothing is gone.
    let stood_for = rules
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            of.get(*i).is_some_and(Option::is_none)
                && places
                    .iter()
                    .enumerate()
                    .any(|(j, (p, _))| p.dist(r.at) <= reach && of.iter().zip(rules).any(|(x, by)| *x == Some(j) && by.picked))
        })
        .map(|(i, _)| i)
        .collect();
    let opts = BlendOptions { ends: asked_style(all), end_at, ..opts.into_owned() };
    Ok(Asked { opts: Cow::Owned(opts), plan: Some(Plan { held, ends: planned, stood_for }) })
}

/// The words for what is built at an end.
fn built_words(style: EndStyle) -> &'static str {
    match style {
        EndStyle::RunOn => "runs on past it",
        EndStyle::AsBefore | EndStyle::Square | EndStyle::StopAtWall => "stops there",
    }
}

/// The feature's words for `style`, as its window names it.
fn style_words(style: EndStyle) -> &'static str {
    match style {
        EndStyle::AsBefore => "Automatic",
        EndStyle::Square | EndStyle::StopAtWall => "Stop at Edge's End",
        EndStyle::RunOn => "Run On",
    }
}

fn place(p: Vec3) -> String {
    // A coordinate that shows as zero is shown without a sign.
    let [x, y, z] = [p.x, p.y, p.z].map(|v| if v.abs() < 5e-4 { 0.0 } else { v });
    crate::validation::warned_at(format!("({x:.3}, {y:.3}, {z:.3})"), Site::at([x, y, z]))
}

impl Asked<'_> {
    /// Says and records what was built at the ends of `done`, the blend of these options; `None`: a
    /// blend that names no ends of its own (corners left open), whose ends are as planned.
    pub(super) fn built(&self, what: &str, done: Option<&Blended>) {
        let Some(plan) = &self.plan else { return };
        for end in &plan.ends {
            let Some(note) = end.note else { continue };
            let at = place(end.point);
            let whose = if end.earlier { "an earlier blend's end" } else { "the end" };
            crate::validation::notice_once(
                match note {
                    Note::Nearest { built, read: true } => format!(
                        "the {what}: {whose} at {at} was set to {}, whose shape neither Stop at Edge's End nor Run On gives there; beside the end set to one of them it is now built with the nearer one, and {}",
                        style_words(EndStyle::AsBefore),
                        built_words(built)
                    ),
                    Note::Nearest { built, read: false } => format!(
                        "the {what}: {whose} at {at} was set to {}, and its shape could not be compared with Stop at Edge's End and Run On; beside the end set to one of them it now {}",
                        style_words(EndStyle::AsBefore),
                        built_words(built)
                    ),
                    Note::NoChoice => format!(
                        "the {what}: {whose} at {at} is set to {}, but there is nothing there to run on into, so it ends on the faces across it",
                        style_words(EndStyle::RunOn)
                    ),
                    Note::AtWall => format!(
                        "the {what}: {whose} at {at} is set to {}, but this version can't run on into the wall or the wider part that begins there, so it ends there; the setting is kept",
                        style_words(EndStyle::RunOn)
                    ),
                    Note::NotFollowed => format!(
                        "the {what}: {whose} at {at} is set to {}, but this blend can't follow the opening behind the wall there, so it stops there",
                        style_words(EndStyle::RunOn)
                    ),
                    Note::Unread => format!(
                        "the {what}: {whose} at {at} is set to {}, but what is past it could not be read, so it stops there",
                        style_words(EndStyle::RunOn)
                    ),
                },
                Vec::new(),
            );
        }
        let Some(held) = &plan.held else { return };
        let mut out = held.built.lock().unwrap_or_else(PoisonError::into_inner);
        for i in plan.ends.iter().filter_map(|e| e.rule).chain(plan.stood_for.iter().copied()) {
            if let Some(used) = out.used.get_mut(i) {
                *used = true;
            }
        }
        let as_planned = |e: &Planned| ((e.edge, e.vertex), EndRule { at: e.point, along: Some(e.along), style: e.style, picked: false });
        let recorded: Vec<_> = done.map_or_else(|| plan.ends.iter().map(as_planned).collect(), |done| records(done).collect());
        for ((edge, vertex), mut now) in recorded {
            let planned = plan.ends.iter().find(|e| e.edge == edge && e.vertex == vertex);
            if planned.is_some_and(|e| e.earlier) {
                continue;
            }
            let rule = planned.and_then(|e| e.rule).and_then(|i| held.rules.at.get(i));
            let note = planned.and_then(|e| e.note);
            if let Some(rule) = rule.filter(|r| r.picked) {
                // What the user picked is kept as picked, also where it could not be built there. Only
                // the rule from before the choice gives way beside a named one: said once, then saved.
                if !matches!(note, Some(Note::Nearest { .. })) {
                    now.style = rule.style;
                }
                now.picked = true;
            } else if let (Some(Note::AtWall), Some(rule)) = (note, rule) {
                // A build that ran on there recorded it: kept for the version that does so again.
                now.style = rule.style;
            } else if planned.is_some_and(|e| !e.chooses) {
                // Nothing was chosen between there: when the part goes on past it again (a feature
                // turned off and on), the end goes by the feature's own choice.
                continue;
            } else if planned.is_some_and(|e| e.by_wall) && !matches!(note, Some(Note::Nearest { .. })) {
                // The feature's own rule settles it again at each build, by what is there then.
                continue;
            } else if let (Some(Note::Unread | Note::NotFollowed), Some(rule)) = (note, rule) {
                // The next build may read it again, or follow it.
                now.style = rule.style;
            }
            out.ends.retain(|e| !same_end(e, &now));
            out.ends.push(now);
        }
    }
}

/// Whether two unit directions point the same way, within 60 degrees: their tips are nearer than their length.
fn same_way(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1.0
}

/// Whether two records are of one end.
fn same_end(a: &EndRule, b: &EndRule) -> bool {
    a.at.dist(b.at) <= 1e-6 && a.along.zip(b.along).is_some_and(|(a, b)| same_way(a, b))
}

/// The ends of `done` as the rules they were built by, each with its edge and vertex.
fn records(done: &Blended) -> impl Iterator<Item = ((EdgeId, VertexId), EndRule)> + '_ {
    done.ends.iter().map(|r| {
        let along = Vec3::new(r.direction.x, r.direction.y, r.direction.z);
        ((r.edge, r.vertex), EndRule { at: v3(r.station), along: Some(along), style: style_of(r.style), picked: false })
    })
}

/// The ends of `done` on `edges` that were built by a style asked by name, for a later round that
/// blends them again ([`crate::blend_corner::Rounds`]).
pub(super) fn named(done: &Blended, edges: &[EdgeId]) -> Vec<EndRule> {
    records(done).filter(|((e, _), r)| edges.contains(e) && r.style != EndStyle::AsBefore).map(|(_, r)| r).collect()
}

/// The ends of `earlier`, edges earlier rounds of a blend rounded, each with the style its own
/// feature built it by (`built`, the ends built by one asked by name; any other kept the rule from
/// before the choice): what a later round that blends them again passes. Empty where neither
/// they nor the later round ask a style.
pub(super) fn earlier_ends(
    brep: &Brep,
    asks: &[BlendAsk],
    opts: &BlendOptions,
    earlier: &[EdgeId],
    built: &[EndRule],
) -> std::result::Result<Vec<EndAt>, InsertError> {
    if built.is_empty() && held().is_none_or(|h| !h.rules.asks_a_style()) {
        return Ok(Vec::new());
    }
    let opts = super::scoped_options(opts);
    let unasked = built.is_empty() && held().is_none_or(|h| h.rules.all == EndStyle::StopAtWall && h.rules.at.is_empty());
    let ends = match crate::scx::with_cx(|cx| scx_blend::blend_ends(brep, asks, &opts, cx)) {
        // [`asked`] meets the same, and builds as before the choice.
        Err(e) if unasked && !matches!(e.kind(), ErrorKind::Exhausted | ErrorKind::Cancelled) => return Ok(Vec::new()),
        ends => ends?,
    };
    let ends: Vec<&BlendEnd> = ends.iter().filter(|e| earlier.contains(&e.edge)).collect();
    let places: Vec<(Vec3, Vec3)> = ends.iter().map(|e| (v3(e.point), Vec3::new(e.direction.x, e.direction.y, e.direction.z))).collect();
    let of = matched(built, &places, reach(brep));
    Ok(ends
        .iter()
        .enumerate()
        .map(|(j, end)| {
            let style = of.iter().position(|x| *x == Some(j)).and_then(|i| built.get(i)).map_or(EndStyle::AsBefore, |r| r.style);
            let style = if style == EndStyle::RunOn && !matches!(end.choice, EndChoice::Offered) { EndStyle::Square } else { style };
            EndAt { edge: end.edge, vertex: end.vertex, style: asked_style(style) }
        })
        .collect())
}

/// Says on the feature that `rules`, saved with the blend (`what`), are for ends it does not have.
pub fn end_rules_not_used(what: &str, rules: &[EndRule]) {
    for r in rules {
        let at = place(r.at);
        crate::validation::notice_once(
            format!(
                "the {what} has no end at {at}, which was set to {}, so that setting was not used: the shape is built without it",
                style_words(r.style)
            ),
            Vec::new(),
        );
    }
}

/// The ends of a blend of the edges nearest `edges` that have a choice ([`EndRules`]): where the
/// part goes on past them. Nothing is built.
///
/// # Errors
///
/// A pick near no edge, or a stop.
pub fn offered_ends(body: &Body, edges: &[Vec3], size: f64, chamfer: bool) -> Result<Vec<OfferedEnd>> {
    let what = if chamfer { "chamfer" } else { "fillet" };
    body.require_brep(what)?;
    let kind = if chamfer { super::Kind::Chamfer } else { super::Kind::Round(crate::FilletTurn::Mitre) };
    let picked = super::imp::resolve(body, edges)?;
    let asks = super::imp::asks(kind, &picked.ids, &vec![size; picked.ids.len()]);
    let brep = body.scx()?;
    let plain = BlendOptions::default();
    let opts = super::scoped_options(&plain);
    let ends = crate::scx::with_cx(|cx| scx_blend::blend_ends(brep, &asks, &opts, cx)).map_err(|e| super::imp::refusal(brep, what, false, &e))?;
    Ok(ends
        .into_iter()
        .filter(|e| matches!(e.choice, EndChoice::Offered))
        .map(|e| OfferedEnd {
            at: v3(e.point),
            along: Vec3::new(e.direction.x, e.direction.y, e.direction.z),
            at_wall: matches!(e.default, EndsNow::OnFace { .. }),
            before: match e.old_rule {
                OldRule::Is(style) => Some(style_of(style)),
                _ => None,
            },
        })
        .collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A wall 3 thick with an opening 30 wide in its front millimetre and 35 behind it, and the edge at the
    /// front of the opening's ceiling. A round whose radius goes from 2 there to 1 can't follow the opening, so an end set
    /// to Run On is passed to scx as stopped, not left to the rule from before the choice, is said, and stays
    /// set. A new blend stops there with nothing said or saved (behaviour decisions 216 and 263).
    #[test]
    fn an_end_that_cannot_be_followed_stops_and_keeps_run_on() {
        let block = |lo: [f64; 3], hi: [f64; 3]| crate::box_solid(Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2])).unwrap();
        let cut = |a: &Body, b: &Body| crate::boolean(a, b, crate::BoolOp::Cut).unwrap().unwrap();
        let wall = block([0.0, -40.0, 0.0], [3.0, 40.0, 60.0]);
        let wall = cut(&wall, &block([-1.0, -15.0, 15.0], [4.0, 15.0, 45.0]));
        let wall = cut(&wall, &block([1.0, 10.0, 15.0], [4.0, 20.0, 45.0]));
        let edge = super::super::imp::resolve(&wall, &[Vec3::new(0.0, 0.0, 45.0)]).unwrap().ids;
        let brep = wall.scx().unwrap();
        let mut asks = [super::super::imp::asks(super::super::Kind::Round(crate::FilletTurn::Mitre), &edge, &[2.0])].concat();
        let plain = BlendOptions::default();
        let ends = crate::scx::with_cx(|cx| scx_blend::blend_ends(brep, &asks, &plain, cx)).unwrap();
        let end = ends.iter().find(|e| e.point.y > 0.0).unwrap().clone();
        assert!(matches!(end.choice, EndChoice::Offered) && stops_at_wall(&end), "{end:?}");
        let other = ends.iter().find(|e| e.point.y < 0.0).unwrap();
        assert!(!chooses(&other.choice) && !stops_at_wall(other), "{other:?}");
        let radii = [2.0, 1.0].map(scx_num::units::Length::from_mm);
        let law =
            scx_blend::EdgeLaw::new(scx_surface::blend::Measure::Radius, scx_surface::blend::LawRound::RollingBall, &radii, end.vertex).unwrap();
        for ask in &mut asks {
            ask.size = scx_blend::Size::law(law.clone());
        }
        let far = Vec3::new(0.0, 15.0, 45.0);
        let own = EndRule { at: far, along: Some(Vec3::new(0.0, 1.0, 0.0)), style: EndStyle::RunOn, picked: true };
        for (rules, says) in [
            (EndRules { all: EndStyle::AsBefore, at: vec![own] }, Some(Note::NotFollowed)),
            (EndRules { all: EndStyle::StopAtWall, at: Vec::new() }, None),
        ] {
            let scope = end_rules_scope(rules.clone());
            let asked = asked(brep, &asks, &plain).unwrap();
            let built = asked.opts.end_at.iter().find(|x| x.vertex == end.vertex).map_or(asked.opts.ends, |x| x.style);
            assert_eq!(built, scx_blend::EndStyle::Square, "{rules:?}");
            let planned = asked.plan.as_ref().unwrap().ends.iter().find(|e| e.vertex == end.vertex).unwrap();
            assert_eq!(planned.note, says, "{rules:?}");
            asked.built("fillet", None);
            let kept: Vec<_> = scope.built().ends.iter().filter(|e| e.at.dist(far) < 1e-6).map(|e| (e.style, e.picked)).collect();
            assert_eq!(kept, if says.is_some() { vec![(EndStyle::RunOn, true)] } else { Vec::new() }, "{rules:?}");
        }
    }

    /// An end that can't be read stops there, says so, and keeps the rule saved for it: the next build may read
    /// it again. One without a choice keeps only what the user picked (scx PF9234, behaviour decision 206).
    #[test]
    fn an_end_that_cannot_be_read_keeps_its_saved_rule() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let brep = cube.scx().unwrap();
        let edge = brep.edges().next().unwrap().id();
        let asks = [super::super::imp::asks(super::super::Kind::Chamfer, &[edge], &[2.0])].concat();
        let ends = crate::scx::with_cx(|cx| scx_blend::blend_ends(brep, &asks, &BlendOptions::default(), cx)).unwrap();
        let end = ends.first().unwrap();
        assert!(matches!(end.choice, EndChoice::None(_)), "a box's edge ends with the box");
        let cause = scx_blend::PlanError::Read { edge, cause: scx_blend::TraceError::NoEdge { edge } };
        let mut unread = end.clone();
        unread.choice = EndChoice::Unread(Box::new(cause));
        let (at, along) = (v3(end.point), Vec3::new(end.direction.x, end.direction.y, end.direction.z));
        for (end, picked, says, kept) in [
            (&unread, false, Note::Unread, Some(EndStyle::RunOn)),
            (&unread, true, Note::Unread, Some(EndStyle::RunOn)),
            (end, false, Note::NoChoice, None),
            (end, true, Note::NoChoice, Some(EndStyle::RunOn)),
        ] {
            let (style, note) = style_at(end, Some((EndStyle::RunOn, true)), EndStyle::AsBefore);
            assert_eq!((style, note), (EndStyle::Square, Some(says)));
            let rule = EndRule { at, along: Some(along), style: EndStyle::RunOn, picked };
            let scope = end_rules_scope(EndRules { at: vec![rule], ..EndRules::default() });
            let planned = Planned {
                edge: end.edge,
                vertex: end.vertex,
                point: at,
                along,
                style,
                rule: Some(0),
                note,
                earlier: false,
                chooses: chooses(&end.choice),
                by_wall: false,
            };
            let plan = Plan { held: held(), ends: vec![planned], stood_for: Vec::new() };
            Asked { opts: Cow::Owned(BlendOptions::default()), plan: Some(plan) }.built("chamfer", None);
            let built = scope.built();
            assert_eq!(built.used, [true]);
            assert_eq!(built.ends.first().map(|e| e.style), kept, "{says:?}, picked {picked}");
        }
    }
}
