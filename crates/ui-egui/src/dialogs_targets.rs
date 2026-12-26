//! Target Bodies: the bodies a feature's Join, Cut or Intersect changes, in one pick input that
//! every window with an operation shares ([`operation`]).
//!
//! - The window works out the bodies OK stores as soon as they are known ([`sync`]): for a Join, the
//!   body the profiles come from, and for an Extrude's Join To Object the bodies its sides run
//!   to. Visible Bodies Only leaves hidden bodies out of new Extrude cuts and joins.
//! - A body picked or taken out by hand, or an edited feature's stored targets, are kept as
//!   chosen. Select Bodies requires a pick. All includes every body the feature meets at each
//!   rebuild (`all_bodies_touched`).
//! - OK sends what the box holds and nothing else ([`put`]): an edit drops the participants it
//!   was stored with.

use serde_json::{Value, json};
use solidcraft_engine::doc::{Feature, FeatureKind};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{Sel, Session};

use super::{Dialog, Kind, TO_OBJECT, TO_OBJECT2, feature_frame};
use crate::SolveApp;
use crate::dialogs_surface::Surf;
use crate::selection::{SelInput, SelectionExt as _};

/// The pick input for the bodies a Join joins, a Cut cuts or an Intersect keeps.
pub(crate) const TARGETS: &str = "Target Bodies";

/// The operation of a window whose feature takes Target Bodies, as an index into
/// [`super::OPS`]; `None` for every other window. Every window with New Body, Join, Cut and
/// Intersect has them, except Boundary Fill (its cells say what it changes) and Combine (its
/// Target Body and Tool Bodies).
pub(crate) fn operation(kind: &Kind) -> Option<usize> {
    match kind {
        Kind::Extrude { operation, .. }
        | Kind::Revolve { operation, .. }
        | Kind::Loft { operation, .. }
        | Kind::Sweep { operation, .. }
        | Kind::Primitive { operation, .. }
        | Kind::Pipe { operation, .. }
        | Kind::Surface(Surf::Thicken { operation, .. }) => Some(*operation),
        _ => None,
    }
}

/// Whether `operation` changes other bodies: Join, Cut or Intersect.
fn changes_bodies(operation: usize) -> bool {
    matches!(operation, 1..=3)
}

/// Whether the window's feature makes its material from profiles or faces, its first input, so
/// that the body they are on is the one it takes by default ([`profile_body`]), as the command
/// does. A primitive, a coil, a pipe or a thickened surface has no such body.
fn from_profiles(kind: &Kind) -> bool {
    matches!(kind, Kind::Extrude { .. } | Kind::Revolve { .. } | Kind::Loft { .. } | Kind::Sweep { .. })
}

/// The Target Bodies input while the window's operation is Join, Cut or Intersect; `None`
/// otherwise.
pub(crate) fn input(d: &Dialog) -> Option<&SelInput> {
    operation(&d.kind).filter(|op| changes_bodies(*op)).and(d.inputs.iter().find(|i| i.label == TARGETS))
}

/// Target Bodies as the window fills them in ([`sync`]): while the box holds only what the
/// window put there, it follows the bodies OK would store; once they are changed by hand, only
/// an Extrude's To body still follows its pick; cleared, it stays All.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct AutoTargets {
    /// The bodies in the box were changed by hand, or are an edited feature's stored targets.
    by_hand: bool,
    /// Select Bodies keeps the picker open even before the first pick and after clearing it.
    selecting: bool,
    /// The bodies the window put in the box, in order, while it follows the default.
    added: Vec<String>,
    /// What the default was last worked out from.
    key: Option<TargetsKey>,
    /// Once by hand, for each side's To pick ([`TO_PICKS`]): the pick, and whether the operation
    /// was Join, its To body was last worked out for.
    to_key: [Option<(Option<Sel>, bool)>; 2],
    /// For each side: the To body the window put in the box, and the pick it was put in for,
    /// taken out again when the pick moves or the operation stops being Join.
    to_added: [Option<(Sel, String)>; 2],
    /// For each side: a To body taken out by hand, and its pick. It stays out while the pick does.
    refused: [Option<(Sel, String)>; 2],
    /// The box was cleared (or an edited feature stored no targets): it stays empty, All, until
    /// a body is picked into it.
    cleared: bool,
    /// An edited feature's All when it was stored as a scope, not as bodies: every body (`*`,
    /// made where the active component had no body of its own), or every body of the part its
    /// sketch is on (`*component:<id>`, T-6296). OK keeps it, so an edit neither narrows nor
    /// widens it ([`put`]).
    kept_scope: Option<Vec<String>>,
}

/// What the default targets depend on ([`default_targets`]).
#[derive(Clone, Debug, PartialEq)]
struct TargetsKey {
    operation: usize,
    /// Every pick of the first input: a Loft's sections all count ([`profile_body`]).
    profiles: Vec<Sel>,
    to: [Option<Sel>; 2],
    visible_only: bool,
    shown: Option<Vec<String>>,
    /// A face command names its source body. The separate sketch command has no face_body.
    cuts: Vec<(Option<String>, Vec<String>)>,
    revision: u64,
}

/// Extrude's To Object pick inputs: the first side's, then the second side's (Two Sides). Each is
/// there only while its side's extent is To Object.
const TO_PICKS: [&str; 2] = [TO_OBJECT, TO_OBJECT2];

/// Extrude's To Object picks, one per side ([`TO_PICKS`]). Other windows have none: a Revolve's
/// To Object joins no body of its own.
fn to_picks(d: &Dialog) -> [Option<Sel>; 2] {
    if !matches!(d.kind, Kind::Extrude { .. }) {
        return [None, None];
    }
    TO_PICKS.map(|label| d.inputs.iter().find(|i| i.label == label).and_then(|i| i.items.first()).cloned())
}

/// Extrude's To Object picks ([`to_picks`]) while the operation is Join; none otherwise.
fn join_to_picks(d: &Dialog) -> [Option<Sel>; 2] {
    if operation(&d.kind) == Some(crate::op_auto::JOIN) { to_picks(d) } else { [None, None] }
}

/// The body a To Object pick lies on (the second side's pick when `second`), when a Join may take
/// it by default ([`solidcraft_engine::joinable_body`]). An edited extrude's own To place carries
/// no body: the engine finds it as the extrude does.
fn to_pick_body(s: &Session, d: &Dialog, pick: &Sel, second: bool) -> Option<String> {
    match pick {
        Sel::Face { body, .. } | Sel::Vertex { body, .. } | Sel::Edge { body, .. } if !body.is_empty() => {
            solidcraft_engine::joinable_body(s, body).then(|| body.clone())
        }
        Sel::Vertex { point, .. } => {
            let (id, _) = d.editing?;
            let f = s.doc.feature(id)?;
            let FeatureKind::Extrude { extent, .. } = &f.kind else { return None };
            let stored = if second { extent.to2 } else { extent.to }?;
            let stored = solidcraft_engine::doc::apply_point(&feature_frame(s, f.component), stored.0);
            (stored.dist(*point) < 1e-9).then(|| solidcraft_engine::feature_to_object_target(s, id, second)).flatten()
        }
        _ => None,
    }
}

/// The body the profiles come from, even when hidden, and whether it came from a sketch.
/// A Loft uses the first section on a body's face, as for `solid.loft`.
fn profile_host(s: &Session, d: &Dialog) -> Option<(String, bool)> {
    if !from_profiles(&d.kind) {
        return None;
    }
    let items = &d.inputs.first()?.items;
    let picks = if matches!(d.kind, Kind::Loft { .. }) { items.as_slice() } else { items.get(..1)? };
    picks.iter().find_map(|pick| match pick {
        Sel::Face { body, .. } => Some((body.clone(), false)),
        Sel::Profile { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. } => {
            solidcraft_engine::sketch_join_target(s, *sketch).map(|body| (body, true))
        }
        _ => None,
    })
}

/// The profile's host while it can be joined.
fn profile_body(s: &Session, d: &Dialog) -> Option<String> {
    let (body, from_sketch) = profile_host(s, d)?;
    // A sketch's body may be in a component inside the active one, moved or turned: the command
    // joins it there (#32041), and [`solidcraft_engine::sketch_join_target`] has checked that.
    let inside = from_sketch && s.body_visible(&body) && s.model.state().body(&body).is_some_and(|b| !b.is_surface());
    (inside || solidcraft_engine::joinable_body(s, &body)).then_some(body)
}

/// The bodies Target Bodies fill in with when the operation is Join, or empty (All) when none
/// apply or the user cleared Target Bodies: used by automatic operation checks so New Body, Join
/// and Cut all probe the same target scope (#35310).
pub(crate) fn join_default_targets(s: &Session, d: &Dialog) -> Vec<String> {
    if d.auto_targets.cleared {
        return Vec::new();
    }
    default_targets(s, d, crate::op_auto::JOIN).0
}

fn offers_visible_targets(d: &Dialog) -> bool {
    d.editing.is_none() && matches!(d.kind, Kind::Extrude { operation: crate::op_auto::CUT | crate::op_auto::JOIN, .. })
}

/// A Join can start with the profile's host and To Object bodies. Show those picks
/// without marking them as manual, so they still follow the profile and extent.
fn show_picker(auto: &AutoTargets) -> bool {
    auto.by_hand || (!auto.added.is_empty() && auto.key.as_ref().is_some_and(|key| !key.visible_only))
}

/// Keep the input's identity for picking and command construction.
pub(super) fn pick_label(d: &Dialog, label: &'static str) -> Option<&'static str> {
    if label == TARGETS && offers_visible_targets(d) { show_picker(&d.auto_targets).then_some("Bodies") } else { Some(label) }
}

/// Remember the automatic choice across extrusions. A set of picked bodies belongs to one feature.
pub(super) fn extrude_row(app: &mut SolveApp, d: &mut Dialog, host: &mut impl super::tool_body::ToolBody) {
    if !offers_visible_targets(d) {
        return;
    }
    const ALL: usize = 0;
    const VISIBLE: usize = 1;
    const SELECT: usize = 2;
    let before = if show_picker(&d.auto_targets) {
        SELECT
    } else if d.auto_targets.cleared || !app.preferences.extrude_visible_targets {
        ALL
    } else {
        VISIBLE
    };
    let mut mode = before;
    let options = [tr!("ui.all"), tr!("dialog.extrude_visible_targets"), tr!("dialog.extrude_select_targets")];
    host.show([crate::tool_form::Field::choice("ex_targets", TARGETS, &mut mode, &options)
        .target("dialog:Target Bodies")
        .with_help(tr!("dialog.extrude_visible_targets_tip"))
        .reveals(&["Bodies"])]);
    if mode == before {
        return;
    }
    let Some(at) = d.inputs.iter().position(|i| i.label == TARGETS) else { return };
    clear(d);
    if d.listed == Some(at) {
        d.listed = None;
    }
    d.auto_targets = AutoTargets::default();
    if mode == SELECT {
        d.auto_targets.selecting = true;
        d.auto_targets.by_hand = true;
        d.active = at;
    } else {
        app.preferences.extrude_visible_targets = mode == VISIBLE;
        // An explicit All clears even the host of a face Join for this feature.
        d.auto_targets.cleared = mode == ALL;
        if d.active == at {
            d.active = 0;
        }
    }
    if let Kind::Extrude { auto_op, .. } = &mut d.kind {
        *auto_op = false;
    }
    d.op_auto.manual = true;
    sync(&app.session, d, app.preferences.extrude_visible_targets);
    host.request_repaint();
}

/// Show the union of targets in the model but keep each command within its own part. In a mixed
/// selection the sketch command follows the faces, regardless of pick order.
fn cut_scopes(s: &Session, picks: &[Sel]) -> Vec<(Option<String>, Vec<String>)> {
    let mut sources = Vec::new();
    let mut sketch = None;
    for pick in picks {
        match pick {
            Sel::Face { body, .. } if !sources.contains(&Some(body.clone())) => sources.push(Some(body.clone())),
            Sel::Profile { sketch: id, .. } | Sel::SketchCurve { sketch: Some(id), .. } if sketch.is_none() => sketch = Some(*id),
            _ => {}
        }
    }
    let host = sketch.and_then(|id| solidcraft_engine::sketch_join_target(s, id));
    if sketch.is_some() {
        sources.push(None);
    }
    let hosts: Vec<_> = sources.iter().map(|body| body.as_deref().or(host.as_deref())).collect();
    let Some(targets) = s.shown_extrude_cut_targets(&hosts) else { return Vec::new() };
    sources.into_iter().zip(targets).collect()
}

/// A feature without a profile waits for one. Named participants take precedence
/// over both the profile's host and a visibility filter.
fn uses_default_targets(s: &Session, d: &Dialog) -> bool {
    let edited = d.editing.and_then(|(id, _)| s.doc.feature(id));
    d.inputs.first().is_some_and(|i| !i.items.is_empty())
        && edited.is_none_or(|f| f.participants.is_empty())
        && d.extra.get("participants").and_then(Value::as_array).is_none_or(Vec::is_empty)
}

/// A Join from a face or a sketch on a shown body's face takes its host. An Extrude
/// also takes the bodies its sides run to, each once (#6424, #24929). Otherwise
/// start at All. [`sync`] applies the optional visibility filter to that scope.
fn default_targets(s: &Session, d: &Dialog, operation: usize) -> (Vec<String>, [Option<String>; 2]) {
    if !uses_default_targets(s, d) {
        return (Vec::new(), [None, None]);
    }
    if operation == crate::op_auto::JOIN
        && let Some(body) = profile_body(s, d)
    {
        let mut wanted = vec![body];
        let mut to = [None, None];
        for (side, pick) in to_picks(d).iter().enumerate() {
            if let Some(body) = pick.as_ref().and_then(|pick| to_pick_body(s, d, pick, side == 1))
                && !wanted.contains(&body)
                && let Some(slot) = to.get_mut(side)
            {
                wanted.push(body.clone());
                *slot = Some(body);
            }
        }
        return (wanted, to);
    }
    (Vec::new(), [None, None])
}

/// Target Bodies show the bodies OK stores, as soon as they are known. The box is there while
/// the operation is Join, Cut or Intersect ([`set_input`]). While it holds only what the window
/// put there, it follows [`default_targets`] as the profiles, the To picks, the operation and the
/// shown bodies change. A body picked or taken out by hand (or an edited feature's stored
/// targets) ends that; each side's To body then still follows its pick, put in when the pick
/// lands on a body and taken out when it moves (#6424, #24929). In Select Bodies, the user
/// controls the entire list, even when it is empty.
pub(crate) fn sync(s: &Session, d: &mut Dialog, visible_only: bool) {
    let Some(operation) = operation(&d.kind) else { return };
    set_input(&mut d.inputs, &mut d.active, &mut d.extra, operation);
    let Some(at) = d.inputs.iter().position(|i| i.label == TARGETS).filter(|_| changes_bodies(operation)) else {
        // No Target Bodies (New Body): its picks went with it.
        d.auto_targets = AutoTargets::default();
        return;
    };
    if d.auto_targets.selecting {
        if offers_visible_targets(d) {
            return;
        }
        d.auto_targets.selecting = false;
    }
    let items = d.inputs.get(at).map(|i| i.items.body_names()).unwrap_or_default();
    let has_features = d.inputs.get(at).is_some_and(|i| i.items.iter().any(|sel| matches!(sel, Sel::Feature { .. })));
    let picks = to_picks(d);
    let join = operation == crate::op_auto::JOIN;
    let auto = &mut d.auto_targets;
    if items.is_empty() && !has_features {
        // Cleared (or stored empty): All, and the window puts nothing back in.
        if auto.by_hand || !auto.added.is_empty() {
            auto.cleared = true;
        }
        auto.by_hand = false;
        auto.added.clear();
        auto.to_added = [None, None];
        if auto.cleared {
            auto.key = None;
            return;
        }
    } else if !auto.by_hand && (has_features || items != auto.added) {
        auto.by_hand = true;
        auto.cleared = false;
        auto.to_key = picks.clone().map(|pick| Some((pick, join)));
    }
    if !auto.by_hand {
        let visible_only = offers_visible_targets(d) && visible_only;
        let profiles = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
        let mut cuts = Vec::new();
        let shown = if visible_only && operation == crate::op_auto::CUT {
            cuts = cut_scopes(s, &profiles);
            if cuts.iter().any(|(_, names)| names.is_empty()) {
                Some(Vec::new())
            } else if cuts.is_empty() {
                None
            } else {
                let mut seen = std::collections::BTreeSet::new();
                Some(cuts.iter().flat_map(|(_, names)| names).filter(|name| seen.insert(*name)).cloned().collect())
            }
        } else {
            solidcraft_engine::shown_scope(s)
        };
        let key = TargetsKey { operation, profiles, to: join_to_picks(d), visible_only, shown, cuts, revision: s.revision };
        if d.auto_targets.key.as_ref() == Some(&key) && items == d.auto_targets.added {
            return;
        }
        let (mut wanted, to) = default_targets(s, d, operation);
        // Only narrow All. A Join with a profile host keeps its automatic picks.
        if visible_only
            && wanted.is_empty()
            && uses_default_targets(s, d)
            && let Some(shown) = &key.shown
        {
            wanted.clone_from(shown);
        }
        if let Some(input) = d.inputs.get_mut(at) {
            input.items = wanted.iter().map(|name| Sel::Body { name: name.clone() }).collect();
        }
        let auto = &mut d.auto_targets;
        auto.added = wanted;
        let [to1, to2] = to;
        let [pick1, pick2] = picks;
        auto.to_added = [to1.zip(pick1).map(|(body, pick)| (pick, body)), to2.zip(pick2).map(|(body, pick)| (pick, body))];
        auto.key = Some(key);
        return;
    }
    // By hand: a To body the window put in and that was taken out stays out for its pick.
    for (added, refused) in auto.to_added.iter_mut().zip(auto.refused.iter_mut()) {
        if let Some((pick, body)) = added.take() {
            if items.contains(&body) {
                *added = Some((pick, body));
            } else {
                *refused = Some((pick, body));
            }
        }
    }
    for side in 0..2 {
        let pick = picks.get(side).cloned().flatten();
        let key = (pick.clone(), join);
        if d.auto_targets.to_key.get(side).is_some_and(|k| k.as_ref() == Some(&key)) {
            continue;
        }
        let other = 1 - side;
        let old = d.auto_targets.to_added.get_mut(side).and_then(Option::take);
        if let Some(slot) = d.auto_targets.to_key.get_mut(side) {
            *slot = Some(key);
        }
        let body = pick.as_ref().filter(|_| join).and_then(|pick| to_pick_body(s, d, pick, side == 1));
        let refused = d.auto_targets.refused.get(side).cloned().flatten();
        // The other side's pick on the same body keeps it in: that side owns it from now on.
        let other_pick = picks.get(other).cloned().flatten().filter(|_| join);
        let kept_by_other = match (&old, &other_pick) {
            (Some((_, old)), Some(other_pick))
                if d.auto_targets.to_added.get(other).is_some_and(Option::is_none)
                    && to_pick_body(s, d, other_pick, other == 1).as_ref() == Some(old) =>
            {
                Some((other_pick.clone(), old.clone()))
            }
            _ => None,
        };
        let Some(input) = d.inputs.get_mut(at) else { return };
        match (&old, kept_by_other) {
            (_, Some(owned)) => {
                if let Some(slot) = d.auto_targets.to_added.get_mut(other) {
                    *slot = Some(owned);
                }
            }
            (Some((_, old)), None) => input.items.retain(|x| !matches!(x, Sel::Body { name } if name == old)),
            (None, None) => {}
        }
        if let (Some(body), Some(pick)) = (body, pick)
            && refused.as_ref() != Some(&(pick.clone(), body.clone()))
            && !input.items.iter().any(|x| matches!(x, Sel::Body { name } if *name == body))
            && let Some(slot) = d.auto_targets.to_added.get_mut(side)
        {
            input.items.push(Sel::Body { name: body.clone() });
            *slot = Some((pick, body));
        }
    }
}

/// An empty automatic selection must never turn into All when the last visible body is hidden.
fn no_visible_target(d: &Dialog) -> bool {
    offers_visible_targets(d)
        && input(d).is_some_and(|i| i.items.is_empty())
        && d.auto_targets.key.as_ref().filter(|k| k.visible_only).and_then(|k| k.shown.as_ref()).is_some_and(Vec::is_empty)
}

/// Preview and OK may run in the same frame as an operation change, before the next sync.
/// Reuse the window's selection when it has already been filled for this operation.
pub(crate) fn prepare_extrude(app: &SolveApp, d: &mut Dialog) -> Result<(), String> {
    if offers_visible_targets(d) {
        let current = d.auto_targets.key.as_ref().is_some_and(|k| {
            Some(k.operation) == operation(&d.kind)
                && k.visible_only == app.preferences.extrude_visible_targets
                && d.inputs.first().is_some_and(|input| input.items == k.profiles)
        });
        if !d.auto_targets.by_hand && !d.auto_targets.cleared && !current {
            sync(&app.session, d, app.preferences.extrude_visible_targets);
        }
        if d.auto_targets.selecting && input(d).is_none_or(|i| i.items.is_empty()) {
            return Err(tr!("dialog.extrude_need_targets").to_owned());
        }
        if no_visible_target(d) {
            return Err(tr!("dialog.no_shown_body_show_one").to_owned());
        }
    }
    Ok(())
}

/// What an empty Target Bodies says instead of Select. `None` for any other input.
pub(crate) fn empty_prompt(d: &Dialog, inp: &SelInput) -> Option<&'static str> {
    (inp.label == TARGETS && !d.auto_targets.selecting && operation(&d.kind).is_some())
        .then(|| if no_visible_target(d) { tr!("dialog.no_shown_body_show_one") } else { tr!("dialog.targets_all") })
}

/// The hidden bodies the previewed Join takes in, said under Target Bodies: All joins them too, and
/// nothing in the view tells which bodies were hidden (#28150). The Join is evaluated ahead of OK
/// for a new feature ([`crate::op_auto`]); `None` until it is in, and for a preview that shows only
/// the feature's own material (a Cut, an edit). Nor while the preview shown is of other inputs
/// (one still computes, or failed): its bodies may not be the ones OK would join.
pub(crate) fn hidden_joined_note(app: &crate::SolveApp, operation: usize) -> Option<String> {
    if operation != crate::op_auto::JOIN || app.preview.answer() != Some(Ok(())) {
        return None;
    }
    let hidden: Vec<&str> = app.preview.effective_replaced().iter().map(String::as_str).filter(|b| !app.session.body_visible(b)).collect();
    (!hidden.is_empty()).then(|| tr!(app, "dialog.targets_hidden_joined", bodies = &hidden.join(", ")))
}

/// Whether Target Bodies hold bodies chosen by hand, not what the window put there by itself
/// ([`sync`]): the window then stops choosing its operation.
pub(crate) fn picked_by_hand(inputs: &[SelInput], auto: &AutoTargets) -> bool {
    auto.by_hand && inputs.iter().any(|i| i.label == TARGETS && !i.items.is_empty())
}

/// A body picked into Target Bodies is a choice by hand: the window stops choosing its operation
/// now, before a check (at once on the web) can turn the operation and the pick away. Nothing
/// happens while another input is the active one.
pub(crate) fn stop_choosing(d: &mut Dialog) {
    if !d.inputs.get(d.active).is_some_and(|i| i.label == TARGETS) {
        return;
    }
    if let Kind::Extrude { auto_op, .. } = &mut d.kind {
        *auto_op = false;
    }
    d.op_auto.manual = true;
}

/// Where a window's own pick inputs end: at Target Bodies, which stays last, or at the end.
pub(crate) fn own_inputs_end(inputs: &[SelInput]) -> usize {
    inputs.iter().position(|i| i.label == TARGETS).unwrap_or(inputs.len())
}

/// Run `f` on a window's own pick inputs without Target Bodies, then put it back last, the
/// active input kept on it when it was: rows that grow and shrink at the end (a Loft's rails)
/// stay before it.
pub(crate) fn without_input(d: &mut Dialog, f: impl FnOnce(&mut Dialog)) {
    let at = d.inputs.iter().position(|i| i.label == TARGETS);
    let taken = at.map(|at| d.inputs.remove(at));
    let was_active = at == Some(d.active);
    f(d);
    if let Some(input) = taken {
        d.inputs.push(input);
        if was_active {
            d.active = d.inputs.len() - 1;
        }
    }
}

/// Let go of the bodies Target Bodies hold: the feature became a New Body.
pub(crate) fn clear(d: &mut Dialog) {
    for input in d.inputs.iter_mut().filter(|i| i.label == TARGETS) {
        input.items.clear();
    }
}

/// Show Target Bodies for Join, Cut and Intersect, and remove it (with its picks) otherwise.
/// Showing it leaves the active input where it is, so the profiles stay the next pick. The
/// Operation row reveals it, so it stands right under that row ([`crate::op_auto::op_row`]); a
/// Hole's Target Bodies, which it always cuts, stay among its picks.
pub(crate) fn set_input(inputs: &mut Vec<SelInput>, active: &mut usize, extra: &mut serde_json::Map<String, Value>, operation: usize) {
    let tip = match operation {
        1 => Some("dialog.targets_join_tip"),
        2 => Some("dialog.targets_cut_tip"),
        3 => Some("dialog.targets_intersect_tip"),
        _ => None,
    };
    let accept = crate::selection::BODY_OR_FEATURE;
    let at = inputs.iter().position(|i| i.label == TARGETS);
    match (at, tip) {
        (None, Some(tip)) => {
            let mut input = SelInput::new(TARGETS, accept, true).tip(tip).follows_control();
            // Stored targets kept aside while the operation had no Target Bodies move into the
            // input, which now owns the selection.
            if let Some(Value::Array(targets)) = extra.remove("targets") {
                input.items.extend(targets.iter().filter_map(Value::as_str).map(|name| Sel::Body { name: name.into() }));
            }
            if let Some(Value::Array(features)) = extra.remove("target_features") {
                input.items.extend(features.iter().filter_map(Value::as_u64).map(|id| Sel::Feature { id }));
            }
            inputs.push(input);
        }
        (Some(at), Some(tip)) => {
            if let Some(input) = inputs.get_mut(at) {
                input.accept = accept;
                input.tip = Some(tip);
            }
        }
        (Some(at), None) => {
            inputs.remove(at);
            if *active > at {
                *active -= 1;
            } else if *active == at {
                *active = 0;
            }
        }
        _ => {}
    }
}

/// An edited feature's stored bodies in Target Bodies, so they can be changed there: its
/// `targets`, or with none its participants (the bodies shown when it was made, #2464), which
/// are what it changes. Every body (`*`) is All. They are kept as chosen; `to_body_apart` says
/// whether an Extrude's To bodies are among them already, and an older Join To Object, which
/// joined them whatever its targets said, gets them put in ([`sync`]).
pub(crate) fn seed_edit(d: &mut Dialog, f: &Feature) {
    let Some(operation) = operation(&d.kind) else { return };
    let (targets, to_body_apart) = stored_targets(&f.kind);
    let target_features = f.all_target_features();
    let targets: Vec<String> = targets.iter().map(|name| name.0.clone()).collect();
    let participants = &f.participants;
    // Every body, or every body of one part: All in the box, kept as stored.
    let scope = participants.iter().any(|b| b == "*") || f.part_scope().is_some();
    let names =
        if targets.is_empty() && !scope && (!f.participant_features.is_empty() || target_features.is_empty()) { participants } else { &targets };
    if !changes_bodies(operation) {
        if !names.is_empty() {
            d.extra.insert("targets".into(), json!(names));
        }
        if !target_features.is_empty() {
            d.extra.insert("target_features".into(), json!(target_features));
        }
        return;
    }
    set_input(&mut d.inputs, &mut d.active, &mut d.extra, operation);
    if let Some(input) = d.inputs.iter_mut().find(|i| i.label == TARGETS) {
        input.items = names
            .iter()
            .filter(|b| *b != "*")
            .map(|name| Sel::Body { name: name.clone() })
            .chain(target_features.iter().map(|id| Sel::Feature { id: id.0 }))
            .collect();
    }
    d.auto_targets.by_hand = true;
    d.auto_targets.kept_scope = (targets.is_empty() && target_features.is_empty() && scope).then(|| participants.clone());
    if to_body_apart {
        let join = operation == crate::op_auto::JOIN;
        d.auto_targets.to_key = to_picks(d).map(|pick| Some((pick, join)));
    }
}

/// A feature's stored `targets`, and whether an Extrude's To bodies are among them already
/// (`to_body_apart`). A primitive stores none of its own: the bodies it names are its
/// participants.
fn stored_targets(kind: &FeatureKind) -> (&[solidcraft_engine::doc::BodyName], bool) {
    match kind {
        FeatureKind::Extrude { targets, extent, .. } => (targets, extent.to_body_apart),
        FeatureKind::Revolve { targets, .. }
        | FeatureKind::Loft { targets, .. }
        | FeatureKind::Sweep { targets, .. }
        | FeatureKind::Pipe { targets, .. }
        | FeatureKind::Coil { targets, .. }
        | FeatureKind::Thicken { targets, .. } => (targets, false),
        _ => (&[], false),
    }
}

/// What OK sends for Target Bodies: the bodies in the box as `targets`, or with none
/// `all_bodies_touched`, every body the feature meets. Either way `participants` is empty:
/// Target Bodies alone say which bodies take part, so an edit drops the participants stored
/// before (the bodies shown when it was made, #2464). The one exception: an edited feature that
/// took part in every body (`*`) or every body of a part (`*component:<id>`) and is left at All
/// keeps that. Nothing while the window has no
/// Target Bodies (New Body, or a window without them).
pub(crate) fn put(d: &Dialog, params: &mut Value) {
    let Some(input) = input(d) else { return };
    let Some(map) = params.as_object_mut() else { return };
    let kept = d.auto_targets.kept_scope.as_ref().filter(|_| input.items.is_empty());
    map.insert("participants".into(), kept.map_or_else(|| json!([]), |scope| json!(scope)));
    map.remove("targets");
    map.remove("target_features");
    if input.items.is_empty() {
        map.insert("all_bodies_touched".into(), json!(true));
    } else if !d.auto_targets.by_hand
        && !d.auto_targets.cleared
        && let Some(key) = &d.auto_targets.key
        && !key.cuts.is_empty()
        && input.items.len() == d.auto_targets.added.len()
        && input.items.body_names() == d.auto_targets.added
        && let Some((_, names)) = key.cuts.iter().find(|(source, _)| source.as_deref() == map.get("face_body").and_then(Value::as_str))
    {
        map.insert("targets".into(), json!(names));
    } else {
        super::put_bodies_and_features(params, &input.items, "targets", "target_features", None);
    }
}

/// The bodies Target Bodies hold; `None` while the window has no Target Bodies.
#[cfg(test)]
pub(crate) fn bodies(d: &Dialog) -> Option<Vec<String>> {
    d.inputs.iter().find(|i| i.label == TARGETS).map(|i| i.items.body_names())
}

/// Pick `names` into Target Bodies, as clicks on those bodies with the box active do.
#[cfg(test)]
pub(crate) fn pick(d: &mut Dialog, s: &Session, names: &[&str]) {
    if let Some(at) = d.inputs.iter().position(|i| i.label == TARGETS) {
        d.active = at;
    }
    for name in names {
        d.pick(s, Sel::Body { name: (*name).into() });
    }
}
