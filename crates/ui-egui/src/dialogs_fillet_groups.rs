//! Fillet edge groups (#30473): groups of edges, each at its own radius, rounded in one fillet.
//!
//! This is the window over `solid.fillet`'s `edge_radii`, which takes a constant radius for each
//! picked edge and nothing else: type constant, exact face limits, rolling corners, no setbacks,
//! mitred or auto turns and Tangent Chain off. A window with one group is the window it always was
//! and sends the plain `radius`; with two or more it sends `edge_radii`, one radius per picked edge
//! in pick order.
//!
//! The picks stay in the one input (`inputs[0]`, in pick order), so the list, Delete, the preview
//! and Tangent Chain work as they do without groups. Which group each pick belongs to is kept here
//! with them: the window's undo keeps both together, Clear and Apply take both away, and
//! [`FilletGroups::sync`] brings the two in line wherever a pick comes or goes (a click, a box, a
//! listed row's remove button): a new pick joins the active group, one that is gone leaves its
//! group. An edge in no group is never guessed at: OK refuses it. The first group's radius is the
//! window's Radius text; the others keep their own. The canvas value box and arrow are those of the
//! active group.
//!
//! An empty group is allowed: it is what a new group is until an edge is picked into it. It sends
//! nothing, and its radius is not looked at until it has an edge.

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind, sels};
use crate::tool_form::{Accessory, Field};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;

/// A radius as a saved fillet had it: the text the field shows, and the text that was saved. Sent
/// again while the field still says what it said, so opening a fillet and pressing OK saves it as
/// it was.
#[derive(Clone, Debug, PartialEq)]
struct Opened {
    shown: String,
    raw: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Group {
    /// This group's radius as typed. The first group's is the window's Radius text instead.
    radius: String,
    opened: Option<Opened>,
}

/// The groups of an open Fillet window. No groups listed is one group: the window as it was.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FilletGroups {
    groups: Vec<Group>,
    active: usize,
    /// The group of each pick (an item of the edge input), in the order they were assigned.
    assigned: Vec<(Sel, usize)>,
    /// The radius the opened fillet saved beside its per-edge ones, when it is not its first
    /// edge's, and the first group's text then.
    nominal: Option<Opened>,
    /// Whether Tangent Chain was on before the first group was added (it is switched off while
    /// groups are on), for going back to one group to give it back.
    chain_before: Option<bool>,
    /// The saved edges a fillet opened with that its feature no longer finds, each with the group
    /// its radius puts it in: a lost edge belongs to its group.
    lost: Vec<(Vec3, usize)>,
    /// The edges (points) of a saved fillet as it opened, each with the radius text it was saved
    /// with, in the saved order: while the window sends the same, the saved order goes back.
    saved: Vec<(Vec3, String)>,
}

impl FilletGroups {
    /// Whether the window shows groups (two or more).
    pub(crate) fn on(&self) -> bool {
        self.groups.len() >= 2
    }

    /// Whether Tangent Chain was on before groups switched it off, while they are on.
    pub(crate) fn chain_before(&self) -> Option<bool> {
        self.chain_before.filter(|_| self.on())
    }

    pub(crate) fn len(&self) -> usize {
        self.groups.len().max(1)
    }

    /// The group a lost saved edge at `at` belongs to.
    pub(crate) fn lost_group(&self, at: Vec3) -> Option<usize> {
        self.lost.iter().find(|(p, _)| p.dist(at) < 1e-9).map(|(_, g)| *g)
    }

    pub(crate) fn active(&self) -> usize {
        self.active.min(self.len() - 1)
    }

    /// The group `sel` is in.
    pub(crate) fn group_of(&self, sel: &Sel) -> Option<usize> {
        self.assigned.iter().find(|(x, _)| crate::selection::same_item(x, sel)).map(|(_, g)| *g)
    }

    /// How many edges group `g` has.
    pub(crate) fn count(&self, g: usize) -> usize {
        self.assigned.iter().filter(|(x, i)| *i == g && matches!(x, Sel::Edge { .. })).count()
    }

    /// Group `g`'s radius text, the window's Radius being the first group's.
    fn radius<'a>(&'a self, g: usize, first: &'a str) -> &'a str {
        if g == 0 { first } else { self.groups.get(g).map_or(first, |x| x.radius.as_str()) }
    }

    /// The text of the active group's radius, given the window's Radius text (the first group's).
    pub(crate) fn radius_slot<'a>(&'a mut self, first: &'a mut String) -> &'a mut String {
        let active = self.active();
        if self.on() && active > 0 { self.groups.get_mut(active).map_or(first, |g| &mut g.radius) } else { first }
    }

    /// Bring the groups in line with the picks: a pick that is gone leaves its group, one that
    /// is new joins the active group.
    pub(crate) fn sync(&mut self, items: &[Sel]) {
        if !self.on() {
            self.assigned.clear();
            return;
        }
        let same = crate::selection::same_item;
        self.assigned.retain(|(x, _)| items.iter().any(|y| same(x, y)));
        let active = self.active();
        for item in items {
            if !self.assigned.iter().any(|(x, _)| same(x, item)) {
                self.assigned.push((item.clone(), active));
            }
        }
    }

    /// Put `sel` in the active group.
    pub(crate) fn move_to_active(&mut self, sel: &Sel) {
        let active = self.active();
        for (x, g) in &mut self.assigned {
            if crate::selection::same_item(x, sel) {
                *g = active;
            }
        }
    }

    pub(crate) fn activate(&mut self, g: usize) {
        self.active = g.min(self.len() - 1);
    }
}

/// Why the window cannot have groups now, as a message id: one of the choices it also makes
/// is one `edge_radii` refuses. `None`: groups can be added.
pub(crate) fn blocker(d: &Dialog) -> Option<&'static str> {
    if !matches!(d.kind, Kind::Fillet { chamfer: false, .. }) {
        return Some("ui.fillet_groups_need_fillet");
    }
    blocker_of(&d.extra, &d.inputs)
}

/// [`blocker`] for a fillet window's choices and picks.
pub(crate) fn blocker_of(extra: &serde_json::Map<String, Value>, inputs: &[crate::selection::SelInput]) -> Option<&'static str> {
    let key = |k: &str| extra.get(k).and_then(Value::as_str);
    if key("type").is_some_and(|t| t != "constant") {
        Some("ui.fillet_groups_need_type")
    } else if key("fit").is_some_and(|f| f != "exact") {
        Some("ui.fillet_groups_need_fit")
    } else if key("corner") == Some("g2") {
        Some("ui.fillet_groups_need_corner")
    } else if key("turn") == Some("swept") {
        Some("ui.fillet_groups_need_turn")
    } else if crate::selection::items(inputs, 0).iter().any(|x| matches!(x, Sel::Face { .. })) {
        Some("ui.fillet_groups_need_edges")
    } else {
        None
    }
}

fn radius_mut(kind: &mut Kind) -> Option<&mut String> {
    match kind {
        Kind::Fillet { radius, chamfer: false, .. } => Some(radius),
        _ => None,
    }
}

/// Add a group and make it the active one. The first time, the picks so far are the first group's
/// and Tangent Chain is switched off: groups round the picked edges alone. False when the window
/// cannot have groups ([`blocker`]).
pub(crate) fn add_group(d: &mut Dialog, s: &Session) -> bool {
    if blocker(d).is_some() {
        return false;
    }
    let Kind::Fillet { radius, chain, .. } = &mut d.kind else { return false };
    let first = radius.clone();
    if !d.fillet_groups.on() {
        d.fillet_groups.chain_before = Some(*chain);
        *chain = false;
        d.sync_fillet_chain(s);
        d.extra.remove("tangent_chain");
        let items = sels(d, 0).to_vec();
        let groups = &mut d.fillet_groups;
        groups.groups = vec![Group::default(), Group { radius: first, opened: None }];
        groups.assigned = items.into_iter().map(|x| (x, 0)).collect();
        groups.active = 1;
    } else {
        let groups = &mut d.fillet_groups;
        let text = groups.radius(groups.active(), &first).to_string();
        groups.groups.push(Group { radius: text, opened: None });
        groups.active = groups.groups.len() - 1;
    }
    d.error = None;
    true
}

/// Go back to the window as it was before groups: Tangent Chain as it was before the first group
/// was added. The picks it brings come back on the window's next frame, from the edges picked by hand.
fn back_to_one(d: &mut Dialog) {
    let before = d.fillet_groups.chain_before;
    d.fillet_groups = FilletGroups::default();
    if let (Some(on), Kind::Fillet { chain, .. }) = (before, &mut d.kind) {
        *chain = on;
    }
}

/// Take away every group, the picks they hold staying where the caller leaves them: Clear and
/// Apply start the window over.
pub(crate) fn reset(d: &mut Dialog) {
    if d.fillet_groups != FilletGroups::default() {
        back_to_one(d);
    }
}

/// Take group `g` out with its edges. With one group left, the window is as it was, at that
/// group's radius.
pub(crate) fn remove_group(d: &mut Dialog, g: usize) {
    if !d.fillet_groups.on() || g >= d.fillet_groups.groups.len() {
        return;
    }
    let gone: Vec<Sel> = d.fillet_groups.assigned.iter().filter(|(_, i)| *i == g).map(|(x, _)| x.clone()).collect();
    let groups = &mut d.fillet_groups;
    groups.nominal = None;
    if g == 0
        && let Some(next) = groups.groups.get(1).map(|x| x.radius.clone())
        && let Some(radius) = radius_mut(&mut d.kind)
    {
        *radius = next;
    }
    groups.groups.remove(g);
    groups.assigned.retain(|(_, i)| *i != g);
    // Its lost edges go with it.
    let gone_lost: Vec<Vec3> = groups.lost.iter().filter(|(_, i)| *i == g).map(|(p, _)| *p).collect();
    groups.lost.retain(|(_, i)| *i != g);
    for (_, i) in &mut groups.lost {
        if *i > g {
            *i -= 1;
        }
    }
    d.missing_edges.retain(|p| !gone_lost.iter().any(|q| q.dist(*p) < 1e-9));
    let groups = &mut d.fillet_groups;
    for (_, i) in &mut groups.assigned {
        if *i > g {
            *i -= 1;
        }
    }
    groups.active = match groups.active.cmp(&g) {
        std::cmp::Ordering::Greater => groups.active - 1,
        std::cmp::Ordering::Equal => g.saturating_sub(1),
        std::cmp::Ordering::Less => groups.active,
    };
    if groups.groups.len() < 2 {
        back_to_one(d);
    } else {
        groups.active = groups.active.min(groups.groups.len() - 1);
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items.retain(|x| !gone.iter().any(|y| crate::selection::same_item(x, y)));
    }
    d.picked_edges.retain(|x| !gone.iter().any(|y| crate::selection::same_item(x, y)));
    d.list_hover = None;
    d.error = None;
}

/// A click in the view on `sel` with groups on: an edge that is in another group moves to the
/// active one, with all the pieces a seam splits it into, and the click is done (false: it is an
/// ordinary pick).
pub(crate) fn take_pick(d: &mut Dialog, s: &Session, sel: &Sel) -> bool {
    if !d.fillet_groups.on() || !matches!(d.kind, Kind::Fillet { chamfer: false, .. }) || d.active != 0 || !matches!(sel, Sel::Edge { .. }) {
        return false;
    }
    d.sync_fillet_groups();
    let mut pieces = if d.picks_whole() { crate::viewport::picked_selection(s, sel) } else { vec![sel.clone()] };
    if !pieces.iter().any(|x| crate::selection::same_item(x, sel)) {
        pieces.push(sel.clone());
    }
    let groups = &mut d.fillet_groups;
    let active = groups.active();
    if !pieces.iter().any(|x| groups.group_of(x).is_some_and(|g| g != active)) {
        return false;
    }
    for x in &pieces {
        groups.move_to_active(x);
    }
    d.error = None;
    d.focus = true;
    true
}

/// What a refusal names of the edge that failed.
enum Named {
    /// One of the picks, by its point: "[pick #2/4 at (x, y, z)]" or "(failing edge: pick #2/4 at
    /// (x, y, z))", as the engine's hint to the failing edge puts it.
    Pick(Vec3),
    /// A point on the edge: "at the edge at (x, y, z)", as the kernel's refusal puts it.
    OnEdge(Vec3),
}

/// The three numbers in the brackets after `marker` in `error`.
fn point_after(error: &str, marker: &str) -> Option<Vec3> {
    let rest = error.get(error.find(marker)? + marker.len()..)?;
    let mut numbers = rest.get(..rest.find(')')?)?.split(',').map(|n| n.trim().parse::<f64>().ok());
    let at = Vec3::new(numbers.next()??, numbers.next()??, numbers.next()??);
    (numbers.next().is_none() && at.x.is_finite() && at.y.is_finite() && at.z.is_finite()).then_some(at)
}

/// The edge a refusal names, in whichever form the engine gives it.
fn named_edge(error: &str) -> Option<Named> {
    if let Some(hint) = error.find("pick #")
        && let Some(at) = point_after(error.get(hint..)?, " at (")
    {
        return Some(Named::Pick(at));
    }
    point_after(error, "at the edge at (").map(Named::OnEdge)
}

/// The distance from `at` to the picked edge `sel`, along its polyline.
fn distance_to_edge(s: &Session, sel: &Sel, at: Vec3) -> Option<f64> {
    let Sel::Edge { body, index, .. } = sel else { return None };
    let world = crate::open_meshing::session_world(s);
    let line = world.body(body)?.mesh().edges.get(*index)?.clone();
    let near = |a: Vec3, b: Vec3| {
        let ab = b - a;
        let t = if ab.dot(ab) < 1e-18 { 0.0 } else { ((at - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0) };
        (a + ab * t).dist(at)
    };
    match line.as_slice() {
        [] => None,
        [one] => Some(one.dist(at)),
        many => many.windows(2).map(|w| near(w[0], w[1])).min_by(f64::total_cmp),
    }
}

/// The group a refusal that names the largest size that fits (`fit_mm`) is about: the group of the
/// edge it names. Where it names none, the one group whose radius is past that size, or the active
/// group if none is. `None` where it cannot be told: no edge is named and several groups are past
/// the size. Nothing then offers to change a group's radius, which could be the wrong one.
pub(crate) fn refused_group(d: &Dialog, s: &Session, error: &str, fit_mm: Option<f64>) -> Option<usize> {
    let groups = &d.fillet_groups;
    if !groups.on() {
        return Some(0);
    }
    let items = sels(d, 0);
    match named_edge(error) {
        Some(Named::Pick(at)) => {
            if let Some(g) = items.iter().find(|x| matches!(x, Sel::Edge { point, .. } if point.dist(at) < 2e-3)).and_then(|x| groups.group_of(x)) {
                return Some(g);
            }
        }
        Some(Named::OnEdge(at)) => {
            let mut near: Vec<(f64, usize)> =
                items.iter().filter_map(|x| Some((distance_to_edge(s, x, at)?, groups.group_of(x)?))).filter(|(dist, _)| *dist < 0.05).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, g)) = near.first() {
                return Some(*g);
            }
        }
        None => {}
    }
    let Kind::Fillet { radius: first, .. } = &d.kind else { return Some(groups.active()) };
    let size = |g: usize| crate::length_input::eval(&s.doc, groups.radius(g, first), ValueKind::Length).ok().filter(|v| v.is_finite());
    let over: Vec<usize> =
        (0..groups.groups.len()).filter(|g| groups.count(*g) > 0 && size(*g).is_some_and(|v| fit_mm.is_some_and(|f| v > f))).collect();
    match over.as_slice() {
        [] => Some(groups.active()),
        [one] => Some(*one),
        _ => None,
    }
}

/// "Use the size that fits": the refused group's radius becomes `text`, if it can be told which.
pub(crate) fn use_fit_size(d: &mut Dialog, s: &Session, error: &str, fit_mm: Option<f64>, text: String) {
    let Some(g) = refused_group(d, s, error, fit_mm) else { return };
    if g == 0 {
        if let Some(radius) = radius_mut(&mut d.kind) {
            *radius = text;
        }
    } else if let Some(x) = d.fillet_groups.groups.get_mut(g) {
        x.radius = text;
        x.opened = None;
    }
}

/// The groups of a saved fillet's per-edge radii: each edge with the text of its radius as saved,
/// grouped by that text (not by value: two expressions that differ stay two groups), numbered by
/// the first appearance of the text in the saved radii (an edge the feature no longer finds counts
/// there too, and belongs to its group). Nothing for fewer than two groups: that is the window as
/// it was. `saved` is every saved edge in the saved order: its point, its pick (none if lost) and
/// its radius text.
pub(crate) fn from_saved(d: &mut Dialog, saved: &[(Vec3, Option<Sel>, String)], saved_radius: &str) {
    let mut texts: Vec<&str> = Vec::new();
    for (_, _, r) in saved {
        if !texts.contains(&r.as_str()) {
            texts.push(r);
        }
    }
    if texts.len() < 2 || blocker(d).is_some() {
        return;
    }
    let shown = |t: &str| crate::dialogs::shown_expr(t, ValueKind::Length);
    let at = |r: &str| texts.iter().position(|t| *t == r);
    let groups = texts.iter().map(|t| Group { radius: shown(t), opened: Some(Opened { shown: shown(t), raw: (*t).to_string() }) }).collect();
    let assigned = saved.iter().filter_map(|(_, x, r)| Some((x.clone()?, at(r)?))).collect();
    let lost = saved.iter().filter(|(_, x, _)| x.is_none()).filter_map(|(p, _, r)| Some((*p, at(r)?))).collect();
    let kept = saved.iter().filter(|(_, x, _)| x.is_some()).map(|(p, _, r)| (*p, r.clone())).collect();
    let nominal = (saved_radius != texts[0]).then(|| Opened { shown: shown(texts[0]), raw: saved_radius.to_string() });
    if let Some(radius) = radius_mut(&mut d.kind) {
        *radius = shown(texts[0]);
    }
    d.fillet_groups = FilletGroups { groups, active: 0, assigned, nominal, chain_before: None, lost, saved: kept };
}

/// What each group's radius is sent as: the text as typed, made a length of the design's unit; the
/// text as a saved fillet had it only while the field still says what it said (a field typed into
/// is sent as typed, even where its value is the same).
fn sent(s: &Session, g: &Group, text: &str, normalized: bool) -> String {
    let now = if normalized { text.to_string() } else { crate::length_input::expression(&s.doc, text, ValueKind::Length) };
    match &g.opened {
        Some(o) if crate::length_input::expression(&s.doc, &o.shown, ValueKind::Length) == now => o.raw.clone(),
        _ => now,
    }
}

/// Put the groups into the fillet command's parameters `p`, whose `edges` are those of `body` (any
/// body: `None`) and whose `radius` is the window's Radius. One group with edges sends its radius
/// as `radius` and no radii per edge; two or more send `edge_radii`, one per edge in the order of
/// `edges`. Tangent Chain is off either way: groups round the picked edges alone.
pub(crate) fn apply(d: &Dialog, s: &Session, p: &mut Value, body: Option<&str>) -> Result<(), String> {
    let Kind::Fillet { radius: first, chamfer: false, .. } = &d.kind else { return Ok(()) };
    let groups = &d.fillet_groups;
    if !groups.on() {
        return Ok(());
    }
    if p.get("faces").is_some() {
        return Err(tr!("ui.fillet_groups_need_edges").to_string());
    }
    let point = |v: &Value| Some(Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?));
    let edges: Vec<Vec3> = p.get("edges").and_then(Value::as_array).map(|a| a.iter().filter_map(point).collect()).unwrap_or_default();
    let items = sels(d, 0);
    // The group of each edge `edges` names: the pick at that point (on that body). An edge in no
    // group is refused: which one it is in is not for the window to guess.
    let of = |at: Vec3| {
        items
            .iter()
            .find(|x| matches!(x, Sel::Edge { body: b, point, .. } if point.dist(at) < 1e-9 && body.is_none_or(|n| n == b)))
            .and_then(|x| groups.group_of(x))
            .filter(|g| *g < groups.groups.len())
    };
    let mut per_edge: Vec<usize> = Vec::new();
    for at in &edges {
        per_edge.push(of(*at).ok_or_else(|| tr!("ui.fillet_group_unassigned").to_string())?);
    }
    let mut used: Vec<usize> = Vec::new();
    for g in &per_edge {
        if !used.contains(g) {
            used.push(*g);
        }
    }
    let Some(&lead) = per_edge.first() else { return Ok(()) };
    // A group with edges needs a radius that is a positive length.
    for &g in &used {
        let text = groups.radius(g, first);
        let ok = crate::length_input::eval(&s.doc, text, ValueKind::Length).ok().is_some_and(|v| v.is_finite() && v > 0.0);
        if !ok {
            return Err(tr!("ui.fillet_group_radius_needed", group = &(g + 1).to_string()).to_string());
        }
    }
    let text_of = |g: usize| sent(s, &groups.groups[g], groups.radius(g, first), g == 0);
    p["tangent_chain"] = json!(false);
    if let Some(m) = p.as_object_mut() {
        m.remove("edge_radii");
    }
    if used.len() == 1 {
        p["radius"] = json!(text_of(lead));
        return Ok(());
    }
    // Edges go in group order, the first group's first, so that a saved fillet reopens with the
    // groups numbered as they were; but a fillet that opened with other radii per edge and has not
    // changed any keeps the order it was saved in.
    let texts: Vec<String> = per_edge.iter().map(|g| text_of(*g)).collect();
    let unchanged =
        !groups.saved.is_empty() && edges.iter().zip(&texts).all(|(at, t)| groups.saved.iter().any(|(q, r)| q.dist(*at) < 1e-9 && r == t));
    let mut order: Vec<usize> = (0..per_edge.len()).collect();
    if !unchanged {
        order.sort_by_key(|i| per_edge[*i]);
        if let Some(list) = p.get("edges").and_then(Value::as_array)
            && list.len() == order.len()
        {
            p["edges"] = Value::Array(order.iter().map(|i| list[*i].clone()).collect());
        }
    }
    p["edge_radii"] = Value::Array(order.iter().map(|i| json!(texts[*i])).collect());
    let lead = order.first().map_or(lead, |i| per_edge[*i]);
    let lead_text = text_of(lead);
    // The radius a saved fillet kept beside its per-edge ones goes back while its group's is untouched.
    p["radius"] = match &groups.nominal {
        Some(n) if crate::length_input::expression(&s.doc, &n.shown, ValueKind::Length) == groups_text(groups, first, lead, s) => json!(n.raw),
        _ => json!(lead_text),
    };
    Ok(())
}

/// Group `g`'s radius text as the dialog's fields send it (before a saved fillet's own text goes back).
fn groups_text(groups: &FilletGroups, first: &str, g: usize, s: &Session) -> String {
    if g == 0 { first.to_string() } else { crate::length_input::expression(&s.doc, groups.radius(g, first), ValueKind::Length) }
}

/// The edges of the groups other than the active one, each with the colour of its group: the view
/// draws them so, and the active group's as picked edges are drawn.
pub(crate) fn coloured_picks(app: &SolveApp) -> Vec<(Sel, egui::Color32)> {
    let Some(d) = app.dialog.as_ref().filter(|d| d.fillet_groups.on() && matches!(d.kind, Kind::Fillet { chamfer: false, .. })) else {
        return Vec::new();
    };
    let t = Tokens::get();
    let palette = [t.bend_down, t.bend_up, t.warning, t.surface_accent];
    let groups = &d.fillet_groups;
    sels(d, 0)
        .iter()
        .filter(|x| matches!(x, Sel::Edge { .. }))
        .filter_map(|x| groups.group_of(x).filter(|g| *g != groups.active()).map(|g| (x.clone(), palette[g % palette.len()])))
        .collect()
}

/// What one group's card draws and answers.
struct Card {
    key: String,
    title: String,
    radius_id: String,
    radius_label: String,
    remove_tip: String,
    pick_id: String,
    pick_target: String,
    delete_target: String,
    radius: String,
    warning: Option<String>,
    active: bool,
    focused: bool,
    activate: bool,
    removed: bool,
}

/// What the groups rows were asked to do, for [`finish`] once the window's rows are done.
#[derive(Default)]
pub(crate) struct Asked {
    add: bool,
    remove: Option<usize>,
    activate: Option<usize>,
}

/// The Fillet window's groups rows, under its Radius row: the Add Group button while there is one
/// group (disabled, with why, when the window's other choices do not allow groups), and with
/// several a card for each group with its edge count and its own radius field. `first` is the
/// window's Radius text, the first group's. Whether Enter was pressed in a field, and what was asked.
/// How many rows of cards show before the list scrolls.
const CARD_ROWS: usize = 8;

pub(crate) fn rows(
    session: &Session,
    host: &mut impl ToolBody,
    groups: &mut FilletGroups,
    first: &mut String,
    blocked: Option<&'static str>,
) -> (bool, Asked) {
    let on = groups.on();
    let mut add = false;
    let tip = tr!("ui.fillet_groups_tip");
    let mut cards: Vec<Card> = Vec::new();
    let active = groups.active();
    let positive = |text: &str| crate::length_input::eval(&session.doc, text, ValueKind::Length).ok().is_some_and(|v| v.is_finite() && v > 0.0);
    if on {
        for g in 0..groups.groups.len() {
            let count = groups.count(g);
            let edges = if count == 1 {
                tr!("ui.fillet_group_edges_one").to_string()
            } else {
                tr!("ui.fillet_group_edges_other", count = &count.to_string()).to_string()
            };
            let n = (g + 1).to_string();
            let text = groups.radius(g, first).to_string();
            let invalid = count > 0 && !positive(&text);
            cards.push(Card {
                key: format!("fillet_group_{n}"),
                title: if g == active {
                    tr!("ui.fillet_group_title_active", group = &n, edges = &edges).to_string()
                } else {
                    tr!("ui.fillet_group_title", group = &n, edges = &edges).to_string()
                },
                radius_id: format!("fillet_group_radius_{n}"),
                radius_label: tr!("ui.fillet_group_radius_label", group = &n).to_string(),
                remove_tip: tr!("ui.fillet_group_remove", group = &n).to_string(),
                pick_id: format!("fillet_group_pick_{n}"),
                pick_target: format!("dialog:fillet_group_pick_{n}"),
                delete_target: format!("dialog:fillet_group:{n}:remove"),
                radius: text,
                warning: invalid.then(|| tr!("ui.fillet_group_radius_needed", group = &n).to_string()),
                active: g == active,
                focused: false,
                activate: false,
                removed: false,
            });
        }
    }
    let note = on.then(|| tr!("ui.fillet_groups_note"));
    // With one group the window is the one it always was: why Add Group is disabled is that
    // button's help, not a line of the window.
    let help = blocked.filter(|_| !on).map_or_else(|| tip.to_string(), |id| solidcraft_ui_text::tr_by_id(id).to_string());
    let mut card_fields = Vec::new();
    for card in &mut cards {
        let children = vec![
            Field::accessory(
                &card.radius_id,
                Accessory::ValidatedExpression {
                    label: &card.radius_label,
                    value: &mut card.radius,
                    placeholder: "",
                    warning: card.warning.as_deref(),
                    focused: &mut card.focused,
                },
            ),
            Field::action(&card.pick_id, tr!("ui.fillet_group_pick_here"), !card.active, &mut card.activate).target(&card.pick_target),
        ];
        card_fields.push(Field::reference_card(&card.key, &card.title, "fillet", true, children).with_card_delete(
            solidcraft_ui_intent::form::CardDelete { tooltip: &card.remove_tip, target: &card.delete_target, clicked: &mut card.removed },
        ));
    }
    // The cards scroll past a few: many groups do not push what follows the window (the note, the
    // Add Group button, a refusal or the lost-edge message) out of the screen.
    let mut fields = Vec::new();
    if !card_fields.is_empty() {
        fields.push(Field::accessory("fillet_group_cards", Accessory::Scroll { visible_rows: CARD_ROWS, children: card_fields }));
    }
    if let Some(note) = &note {
        fields.push(Field::hint("fillet_groups_note", note));
    }
    fields.push(
        Field::action("fillet_add_group", tr!("ui.fillet_group_add"), blocked.is_none(), &mut add).with_help(&help).target("dialog:fillet_add_group"),
    );
    let enter = render(host, fields);
    let mut asked = Asked { add, ..Asked::default() };
    // A group's radius typed into, or its button, makes it the active one; its remove button takes
    // it out with its edges.
    for (g, card) in cards.into_iter().enumerate() {
        if card.removed {
            asked.remove = Some(g);
        }
        if card.activate || (card.focused && !card.active) {
            asked.activate = Some(g);
        }
        if g == 0 {
            *first = card.radius;
        } else if let Some(x) = groups.groups.get_mut(g) {
            x.radius = card.radius;
        }
    }
    (enter, asked)
}

/// Do what the groups rows asked, once the window's rows are done with its fields.
pub(crate) fn finish(d: &mut Dialog, s: &Session, asked: Asked) {
    if asked.add {
        add_group(d, s);
    } else if let Some(g) = asked.remove {
        remove_group(d, g);
    } else if let Some(g) = asked.activate {
        d.fillet_groups.activate(g);
    }
    // A pick gives the keyboard to the active group's Radius, never another one's: a field
    // that has it is the group being picked into. (With that card folded away there is no field
    // to give it to, and no other group's gets it.)
    d.value_field_hint = d.fillet_groups.on().then(|| d.fillet_groups.active());
}

/// The kit's value fields of a pass, by the id the form gave each ("fillet_group_radius_2"): how a
/// group's own Radius field is found among those the pass drew.
fn field_names() -> egui::Id {
    egui::Id::unique("fillet_group_radius_fields")
}

/// Forget the fields of the last pass, before the form draws the next one.
pub(crate) fn forget_fields(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Vec<(String, egui::Id)>>(field_names()));
}

/// The form drew the value field `field` for the row `name`.
pub(crate) fn note_field(ctx: &egui::Context, name: &str, field: egui::Id) {
    if name.contains("fillet_group_radius_") {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<Vec<(String, egui::Id)>>(field_names()).push((name.to_string(), field)));
    }
}

/// Group `g`'s Radius field, if its card drew one this pass (a folded card draws none).
pub(crate) fn radius_field(ctx: &egui::Context, g: usize) -> Option<egui::Id> {
    let name = format!("fillet_group_radius_{}", g + 1);
    ctx.data(|data| data.get_temp::<Vec<(String, egui::Id)>>(field_names()))
        .and_then(|all| all.into_iter().find(|(n, _)| n.ends_with(&name)).map(|(_, id)| id))
}

/// Group `g`'s radius text, as the window shows it, for tests.
#[cfg(test)]
pub(crate) fn radius_text(d: &Dialog, g: usize) -> String {
    match &d.kind {
        Kind::Fillet { radius, .. } => d.fillet_groups.radius(g, radius).to_string(),
        _ => String::new(),
    }
}

/// Type `text` into group `g`'s radius field, for tests.
#[cfg(test)]
pub(crate) fn set_radius(d: &mut Dialog, g: usize, text: &str) {
    if g == 0 {
        if let Some(radius) = radius_mut(&mut d.kind) {
            *radius = text.to_string();
        }
    } else if let Some(x) = d.fillet_groups.groups.get_mut(g) {
        x.radius = text.to_string();
    }
}
