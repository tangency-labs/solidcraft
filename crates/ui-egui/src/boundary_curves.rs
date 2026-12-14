//! The curves of a Boundary Surface network as the dialog lists them (#24168). An open list of
//! Curves or Cross curves shows one row per curve, not per pick, named as the command's messages
//! name it (U1, U2, … and V1, V2, …). A curve on a body's edges has its own continuity and tangent
//! strength inside its reference card. While a list is open each curve shows its name as a tag
//! at its middle in the view.
//!
//! What a curve's row sets is kept for each of its picks (its input, its body and the pick's
//! point), and a curve reads the setting of its earliest pick (in the order picked) that has
//! one. A pick that joins a curve is given the setting the curve reads ([`spread`]). So a curve
//! keeps its values when another edge joins it or one of its edges is taken out, the edge it
//! read them from too, and both halves of a curve split by a removed edge keep them. Two curves joined by a new
//! edge take the setting of the one picked first; when that one has none, the other's. Curves
//! are numbered in the order first picked too, so the merged curve takes the setting of the
//! lower-numbered curve that had one.
//!
//! The panel and viewport reuse curve groups until the selection or document revision changes.
//! Picks that make no curves (the command says why) list as picks, as every dialog lists them,
//! so each can still be removed.
//! Patch uses the same reference cards for the contour groups and their continuity settings.

use crate::SolveApp;
use crate::dialogs::tool_body::{PickLayout, ToolBody, picks_range, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::{Chain, Surf, Vec3};
use crate::selection::{SelInput, items};
use crate::tool_form::{Accessory, Field};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Continuity;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;

/// What a curve's row set, kept on one pick of a curve on a body's edges: `input` (0 Curves, 1
/// Cross curves), and the pick's `body` and `point` find the pick.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveSetting {
    pub input: usize,
    pub body: String,
    pub point: Vec3,
    /// The curve's own continuity; none: the Continuity row's.
    pub continuity: Option<Continuity>,
    /// The tangent strength as typed; empty: 1.
    pub strength: String,
}

impl CurveSetting {
    fn holds(&self, input: usize, sel: &Sel) -> bool {
        matches!(sel, Sel::Edge { body, point, .. } if self.input == input && *body == self.body && *point == self.point)
    }

    /// Nothing set: the Continuity row's continuity and an empty strength. A typed 1 stays as
    /// typed (the field would lose it while it is typed on towards 1.5), and is not sent.
    fn plain(&self) -> bool {
        self.continuity.is_none() && self.strength.is_empty()
    }
}

/// Whether a typed strength is the plain 1 (or nothing), which the command is not sent.
fn is_one(strength: &str) -> bool {
    let t = strength.trim();
    t.is_empty() || t.parse::<f64>() == Ok(1.0)
}

/// One curve of an input as the list shows it: its name, its chain and its picks (indices into
/// the input's items).
pub(crate) struct Listed {
    pub name: String,
    pub chain: Chain,
    pub picks: Vec<usize>,
}

type Grouping = Result<Vec<(Chain, Vec<usize>)>, String>;
type Memo = (u64, u64, Vec<Sel>, Grouping);
type GroupCache = std::sync::Arc<std::sync::Mutex<[Option<Memo>; 2]>>;

/// Viewport tags and panel references share the grouping for this revision and selection.
/// Only a dialog that actually presents a boundary network allocates the cache.
#[derive(Clone, Debug, Default)]
pub(crate) struct Groups(std::sync::OnceLock<GroupCache>);

impl Groups {
    fn grouped(&self, s: &Session, inputs: &[SelInput], i: usize) -> Grouping {
        let picks = items(inputs, i);
        let entries = self.0.get_or_init(Default::default);
        if let Ok(cache) = entries.lock()
            && let Some(Some((uid, revision, held, result))) = cache.get(i)
            && (*uid, *revision) == (s.uid, s.revision)
            && held == picks
        {
            return result.clone();
        }
        let result = crate::dialogs_surface::grouped(s, picks);
        if let Ok(mut cache) = entries.lock()
            && let Some(slot) = cache.get_mut(i)
        {
            *slot = Some((s.uid, s.revision, picks.to_vec(), result.clone()));
        }
        result
    }
}

/// Whether input `i` uses cards for its Boundary Surface curves or Patch edges. The Boundary
/// Surface loop mode and picks that make no curves keep the ordinary pick list.
pub(crate) fn lists_curves(groups: &Groups, s: &Session, kind: &Kind, inputs: &[SelInput], i: usize) -> bool {
    match kind {
        Kind::Surface(Surf::Boundary { join, .. }) => {
            i < 2 && crate::dialogs_surface::boundary_loop(s, *join, inputs).is_none() && groups.grouped(s, inputs, i).is_ok()
        }
        Kind::Surface(Surf::Patch { .. }) => {
            let picks = items(inputs, i);
            i == 0 && !picks.is_empty() && picks.iter().all(|pick| matches!(pick, Sel::Edge { .. }))
        }
        _ => false,
    }
}

/// The curves of input `i`, in the order the command numbers them: none while its picks make no
/// curves (the command says why).
pub(crate) fn curves(groups: &Groups, s: &Session, inputs: &[SelInput], i: usize) -> Vec<Listed> {
    let prefix = if i == 0 { "U" } else { "V" };
    groups
        .grouped(s, inputs, i)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(k, (chain, picks))| Listed { name: format!("{prefix}{}", k + 1), chain, picks })
        .collect()
}

pub(crate) fn patch_numbers(picks: &[Sel], groups: &[(Vec3, u32)], splits: &[solidcraft_engine::doc::PatchSplit]) -> Vec<u32> {
    let mut next = groups.iter().map(|(_, n)| *n).chain(splits.iter().map(|p| p.group)).max().unwrap_or(0);
    picks
        .iter()
        .filter_map(|pick| {
            let Sel::Edge { point, .. } = pick else { return None };
            Some(groups.iter().find(|(p, _)| p == point).map_or_else(
                || {
                    next = next.saturating_add(1);
                    next
                },
                |(_, number)| *number,
            ))
        })
        .collect()
}

/// The number of active contour groups, including the second portion of a split.
pub(crate) fn patch_count(kind: &Kind, picks: &[Sel]) -> Option<usize> {
    let Kind::Surface(Surf::Patch { groups, splits, .. }) = kind else { return None };
    if picks.is_empty() || picks.iter().any(|pick| !matches!(pick, Sel::Edge { .. })) {
        return None;
    }
    let mut numbers: std::collections::BTreeSet<_> = patch_numbers(picks, groups, splits).into_iter().collect();
    numbers.extend(
        splits
            .iter()
            .filter(|split| picks.iter().any(|pick| matches!(pick, Sel::Edge { point, .. } if *point == split.edge.0)))
            .map(|split| split.group),
    );
    Some(numbers.len())
}

fn patch_edges(inputs: &[SelInput], groups: &[(Vec3, u32)], splits: &[solidcraft_engine::doc::PatchSplit]) -> Vec<Listed> {
    let picks = items(inputs, 0);
    let mut listed = std::collections::BTreeMap::new();
    let mut numbers = patch_numbers(picks, groups, splits).into_iter();
    for (i, pick) in picks.iter().enumerate() {
        let Sel::Edge { body, point, .. } = pick else { continue };
        let Some(number) = numbers.next() else { break };
        let row = listed.entry(number).or_insert_with(|| Listed {
            name: format!("E{number}"),
            chain: Chain::Edges { body: body.clone(), points: Vec::new() },
            picks: Vec::new(),
        });
        row.picks.push(i);
        if let Chain::Edges { points, .. } = &mut row.chain {
            points.push(*point);
        }
    }
    listed.into_values().collect()
}

pub(crate) fn edge_order(settings: &[CurveSetting], input: usize, pick: &Sel) -> Option<Continuity> {
    setting(settings, input, &[pick]).and_then(|s| s.continuity)
}

/// The setting a curve made of `picks` (of input `input`) reads: its first pick's that has one.
fn setting<'a>(settings: &'a [CurveSetting], input: usize, picks: &[&Sel]) -> Option<&'a CurveSetting> {
    picks.iter().find_map(|x| settings.iter().find(|s| s.holds(input, x)))
}

/// What the command is sent for a curve on a body's edges: its continuity, and its tangent
/// strength while it is tangent or curvature and not 1.
pub(crate) fn sent(settings: &[CurveSetting], global: Continuity, input: usize, picks: &[&Sel]) -> (Continuity, Option<String>) {
    let own = setting(settings, input, picks);
    let g = own.and_then(|s| s.continuity).unwrap_or(global);
    let strength = own.map(|s| s.strength.trim()).filter(|t| g != Continuity::G0 && !is_one(t)).map(str::to_string);
    (g, strength)
}

/// The continuity a curve keeps when `g` is chosen in its row: none (the Continuity row's again)
/// when `g` is the Continuity row's value, else `g`.
pub(crate) fn chosen(g: Continuity, global: Continuity) -> Option<Continuity> {
    (g != global).then_some(g)
}

/// Set what a curve made of `picks` keeps: on each of its picks, or on none when it is plain.
pub(crate) fn set(settings: &mut Vec<CurveSetting>, input: usize, picks: &[&Sel], continuity: Option<Continuity>, strength: String) {
    settings.retain(|s| !picks.iter().any(|x| s.holds(input, x)));
    let kept = CurveSetting { input, body: String::new(), point: Vec3::ZERO, continuity, strength };
    if kept.plain() {
        return;
    }
    for x in picks {
        if let Sel::Edge { body, point, .. } = x {
            settings.push(CurveSetting { body: body.clone(), point: *point, ..kept.clone() });
        }
    }
}

/// A saved curve on a body's edges as the dialog keeps it (Edit Feature): on each of its edges,
/// its continuity where it differs from the Continuity row's `global`, and its tangent strength.
pub(crate) fn restored(input: usize, edges: &[Sel], continuity: Continuity, global: Continuity, strength: Option<String>) -> Vec<CurveSetting> {
    let mut out = Vec::new();
    set(&mut out, input, &edges.iter().collect::<Vec<_>>(), chosen(continuity, global), strength.unwrap_or_default());
    out
}

/// The selection inputs of a Boundary Surface or Patch, with reference cards in the open list.
/// Returns whether Enter was pressed in a strength field.
pub(crate) fn input_rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let mut enter = false;
    for i in 0..d.inputs.len() {
        picks_range(host, d, &app.session, i..i + 1, PickLayout::Inline);
        enter |= rows(app, d, host, i);
    }
    // A pick that joins a curve takes the setting the curve reads, so the curve keeps it when
    // the pick it was read from is taken out. Then a pick that is gone takes what was set on it
    // along.
    let s = &app.session;
    let has_settings = matches!(&d.kind, Kind::Surface(Surf::Boundary { curves, .. }) if !curves.is_empty());
    let joined: Vec<(usize, Vec<Sel>)> = if has_settings {
        (0..d.inputs.len().min(2))
            .filter(|&i| lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i))
            .flat_map(|i| {
                let picks = items(&d.inputs, i);
                curves(&d.boundary_groups, s, &d.inputs, i)
                    .into_iter()
                    .map(|c| (i, c.picks.iter().filter_map(|k| picks.get(*k).cloned()).collect()))
                    .collect::<Vec<_>>()
            })
            .collect()
    } else {
        Vec::new()
    };
    let inputs = &d.inputs;
    if let Kind::Surface(Surf::Boundary { curves, .. }) = &mut d.kind {
        for (i, picks) in &joined {
            spread(curves, *i, &picks.iter().collect::<Vec<_>>());
        }
        curves.retain(|s| items(inputs, s.input).iter().any(|x| s.holds(s.input, x)));
    }
    if let Kind::Surface(Surf::Patch { edges, groups, splits, .. }) = &mut d.kind {
        let picks = items(inputs, 0);
        let numbers = patch_numbers(picks, groups, splits);
        *groups = picks
            .iter()
            .filter_map(|p| match p {
                Sel::Edge { point, .. } => Some(*point),
                _ => None,
            })
            .zip(numbers)
            .collect();
        edges.retain(|s| picks.iter().any(|x| s.holds(0, x)));
        splits.retain(|s| picks.iter().any(|x| matches!(x, Sel::Edge { point, .. } if *point == s.edge.0)));
        if d.patch_tag.as_ref().is_some_and(|tag| !picks.iter().any(|x| crate::selection::same_item(x, tag))) {
            d.patch_tag = None;
        }
    }
    enter
}

/// The setting a curve made of `picks` (of input `input`) reads, put on each of its edge picks
/// that has none: a pick that joined it keeps it when the others are taken out. A curve with no
/// setting, and every pick that has one, is left as it is, so what the curve reads does not
/// change.
pub(crate) fn spread(settings: &mut Vec<CurveSetting>, input: usize, picks: &[&Sel]) {
    let Some(own) = setting(settings, input, picks).cloned() else { return };
    for x in picks {
        if let Sel::Edge { body, point, .. } = x
            && !settings.iter().any(|s| s.holds(input, x))
        {
            settings.push(CurveSetting { body: body.clone(), point: *point, ..own.clone() });
        }
    }
}

/// Input `i`'s open list, with continuity for each picked Patch edge or Boundary Surface curve.
/// Returns whether Enter was pressed in a Boundary Surface strength field.
fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody, i: usize) -> bool {
    let s = &app.session;
    if d.listed != Some(i) || !lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i) {
        return false;
    }
    let patch = matches!(&d.kind, Kind::Surface(Surf::Patch { .. }));
    let listed = if let Kind::Surface(Surf::Patch { groups, splits, .. }) = &d.kind {
        patch_edges(&d.inputs, groups, splits)
    } else {
        curves(&d.boundary_groups, s, &d.inputs, i)
    };
    let picks: Vec<Sel> = items(&d.inputs, i).to_vec();
    let label = d.inputs.get(i).map_or("", |inp| inp.label);
    let (global, settings, mut groups, mut splits) = match &mut d.kind {
        Kind::Surface(Surf::Boundary { continuity, curves, .. }) => (continuity, curves, None, None),
        Kind::Surface(Surf::Patch { continuity, edges, groups, splits, .. }) => (continuity, edges, Some(groups), Some(splits)),
        _ => return false,
    };
    let orders = if patch { crate::dialogs_surface::patch_orders() } else { crate::dialogs_surface::boundary_orders() };
    let tip = if patch {
        crate::dialogs_surface::patch_continuity_tip()
    } else {
        crate::dialogs_surface::continuity_help(crate::dialogs_surface::levels(&orders), None)
    };
    let mut labels: Vec<_> = orders.iter().map(|g| g.label_id()).collect();
    if patch {
        labels.insert(0, "app_bar.default");
    }
    let (min, max) = (solidcraft_engine::kernel::MIN_TANGENT_STRENGTH, solidcraft_engine::kernel::MAX_TANGENT_STRENGTH);
    let strength_tip = tr!("ui.boundary_strength_tip", min = &min.to_string(), max = &max.to_string());
    let mut next_group = groups
        .as_ref()
        .into_iter()
        .flat_map(|groups| groups.iter().map(|(_, n)| *n))
        .chain(splits.as_ref().into_iter().flat_map(|splits| splits.iter().map(|p| p.group)))
        .max()
        .unwrap_or(0);
    let split_orders = &orders[..orders.len().min(3)];
    let split_labels: Vec<_> = split_orders.iter().map(|g| g.label_id()).collect();
    let mut drafts: Vec<_> = listed
        .iter()
        .map(|curve| {
            let sels: Vec<_> = curve.picks.iter().filter_map(|k| picks.get(*k)).collect();
            let own = setting(settings, i, &sels).cloned();
            let before = own.as_ref().and_then(|own| own.continuity).unwrap_or(*global);
            let strength = own.as_ref().map(|own| own.strength.clone()).unwrap_or_default();
            let invalid = !strength.trim().is_empty() && !s.doc.eval(&strength, ValueKind::Unitless).is_ok_and(|v| (min..=max).contains(&v));
            let name = &curve.name;
            CurveDraft {
                id: format!("{label}:{name}"),
                key: format!("boundary:{i}:{:?}", sels.first()),
                delete_target: format!("dialog:list:{label}:{name}:remove"),
                summary: format!("{name}  {}", describe(s, &curve.chain)),
                continuity_id: format!("bo_cont_{name}"),
                continuity_label: tr!("ui.boundary_curve_continuity", curve = name),
                strength_id: format!("bo_strength_{name}"),
                strength_label: tr!("ui.boundary_curve_strength", curve = name),
                warning: invalid.then(|| tr!("ui.boundary_strength_out_of_range", curve = name, min = &min.to_string(), max = &max.to_string())),
                selected: if patch {
                    own.as_ref().and_then(|v| v.continuity).and_then(|g| orders.iter().position(|v| *v == g)).map_or(0, |j| j + 1)
                } else {
                    orders.iter().position(|g| *g == before).unwrap_or_default()
                },
                before,
                own,
                strength,
                group_numbers: if patch {
                    sels.iter()
                        .enumerate()
                        .filter_map(|(i, pick)| {
                            let Sel::Edge { point, .. } = pick else { return None };
                            let current = splits.as_ref().and_then(|list| list.iter().find(|split| split.edge.0 == *point));
                            next_group = next_group.saturating_add(1);
                            let g = current.map_or(before, |p| p.g);
                            Some(PartDraft {
                                id: format!("bo_group_{name}_{i}"),
                                number: name.trim_start_matches('E').to_owned(),
                                fraction: current.map_or_else(String::new, |p| p.fraction.to_string()),
                                split: current.is_some(),
                                second_number: current.map_or(next_group, |p| p.group).to_string(),
                                second_order: split_orders.iter().position(|&order| order == g).unwrap_or(0),
                                second_strength: current.and_then(|p| p.strength.as_ref()).map_or_else(String::new, ToString::to_string),
                                split_id: format!("bo_split_{name}_{i}"),
                                fraction_id: format!("bo_fraction_{name}_{i}"),
                                second_number_id: format!("bo_second_group_{name}_{i}"),
                                second_order_id: format!("bo_second_order_{name}_{i}"),
                                second_strength_id: format!("bo_second_strength_{name}_{i}"),
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                },
                removed: false,
                hovered: false,
                focused: false,
                activated: false,
                order_picked: false,
            }
        })
        .collect();
    let mut fields = Vec::new();
    for (draft, curve) in drafts.iter_mut().zip(&listed) {
        if matches!(curve.chain, Chain::Edges { .. }) {
            let order = if patch {
                Field::pick_choice(&draft.continuity_id, &draft.continuity_label, &mut draft.selected, &labels, &mut draft.order_picked)
            } else {
                Field::choice(&draft.continuity_id, &draft.continuity_label, &mut draft.selected, &labels)
            };
            let mut children = vec![order.with_help(&tip)];
            for part in &mut draft.group_numbers {
                let show_split = part.split;
                let show_strength = part.second_order != 0;
                children.push(Field::text(&part.id, tr!("ui.patch_group"), &mut part.number, ""));
                children.push(Field::toggle(&part.split_id, tr!("ui.patch_split_edge"), &mut part.split));
                if show_split {
                    children.push(Field::step(
                        &part.fraction_id,
                        tr!("ui.patch_split_fraction"),
                        &mut part.fraction,
                        "0.5",
                        "0.01",
                        &step_split_fraction,
                    ));
                    children.push(Field::text(&part.second_number_id, tr!("ui.patch_second_group"), &mut part.second_number, ""));
                    children.push(Field::choice(&part.second_order_id, tr!("ui.patch_second_continuity"), &mut part.second_order, &split_labels));
                    if show_strength {
                        children.push(Field::expr(&part.second_strength_id, tr!("ui.patch_second_strength"), &mut part.second_strength, "1"));
                    }
                }
            }
            if draft.before != Continuity::G0 {
                children.push(
                    Field::accessory(
                        &draft.strength_id,
                        Accessory::ValidatedExpression {
                            label: &draft.strength_label,
                            value: &mut draft.strength,
                            placeholder: "1",
                            warning: draft.warning.as_deref(),
                            focused: &mut draft.focused,
                        },
                    )
                    .with_help(&strength_tip),
                );
            }
            fields.push(
                Field::reference_card(&draft.key, &draft.summary, if patch { "surface_patch" } else { "surface_boundary" }, true, children)
                    .with_card_hover(&mut draft.hovered)
                    .with_card_activation(&mut draft.activated)
                    .with_card_delete(solidcraft_ui_intent::form::CardDelete {
                        tooltip: solidcraft_ui_text::tr_label("Remove"),
                        target: &draft.delete_target,
                        clicked: &mut draft.removed,
                    }),
            );
        } else {
            fields.push(Field::accessory(
                &draft.id,
                Accessory::Removable { label: "", summary: &draft.summary, tip: "Remove", remove: &mut draft.removed },
            ));
        }
    }
    let enter = render(host, [Field::accessory(&format!("boundary_curves_{i}"), Accessory::Scroll { visible_rows: 10, children: fields })]);
    let mut hovered = None;
    let mut remove = None;
    let mut activated = None;
    let mut focused = None;
    let mut changed_groups = Vec::new();
    for (draft, curve) in drafts.into_iter().zip(&listed) {
        let sels: Vec<_> = curve.picks.iter().filter_map(|k| picks.get(*k)).collect();
        if let (Some(groups), Some(splits)) = (groups.as_deref_mut(), splits.as_deref_mut()) {
            for (part, pick) in draft.group_numbers.iter().zip(&sels) {
                let Sel::Edge { point, .. } = pick else { continue };
                if let Ok(number) = part.number.parse::<u32>()
                    && (1..=10_000).contains(&number)
                    && let Some(old) = groups.iter_mut().find(|(p, _)| *p == *point)
                {
                    old.1 = number;
                }
                if !part.split {
                    splits.retain(|s| s.edge.0 != *point);
                    continue;
                }
                let fraction = if part.fraction.is_empty() { Some(0.5) } else { part.fraction.parse::<f64>().ok() };
                let (Some(fraction), Ok(group), Some(&g)) = (fraction, part.second_number.parse::<u32>(), split_orders.get(part.second_order)) else {
                    continue;
                };
                if !(0.0 < fraction && fraction < 1.0 && (1..=10_000).contains(&group)) {
                    continue;
                }
                let strength =
                    (g != Continuity::G0 && !is_one(&part.second_strength)).then(|| solidcraft_engine::doc::Expr::from(part.second_strength.trim()));
                let split = solidcraft_engine::doc::PatchSplit { edge: solidcraft_engine::doc::Position(*point), fraction, group, g, strength };
                if let Some(previous) = splits.iter_mut().find(|p| p.edge.0 == *point) {
                    if previous.group == split.group && (previous.g != split.g || previous.strength != split.strength) {
                        changed_groups.push((split.group, Some(split.g), split.strength.as_ref().map(ToString::to_string).unwrap_or_default()));
                    }
                    *previous = split;
                } else {
                    splits.push(split);
                }
            }
        }
        let patch_order = draft.selected.checked_sub(1).and_then(|j| orders.get(j)).copied();
        let own_order = draft.own.as_ref().and_then(|v| v.continuity);
        if patch && (draft.activated || draft.order_picked || patch_order != own_order) {
            activated = sels.first().map(|x| (*x).clone());
        } else if patch && draft.focused {
            focused = sels.first().map(|x| (*x).clone());
        }
        if !patch && (draft.hovered || solidcraft_ui_registry::count_of(&format!("dialog:list:{}:hovered", draft.id)) == Some(1.0)) {
            hovered = sels.first().map(|x| (*x).clone());
        }
        if draft.removed {
            remove = Some(sels.iter().map(|x| (*x).clone()).collect::<Vec<_>>());
        }
        if patch {
            // Giving an inherited edge a scale makes its effective order a local setting.
            let patch_order =
                patch_order.or_else(|| (own_order.is_none() && !draft.strength.trim().is_empty() && *global != Continuity::G0).then_some(*global));
            if patch_order != own_order || draft.own.as_ref().map_or("", |v| v.strength.as_str()) != draft.strength {
                let strength = if patch_order.is_some_and(|g| g != Continuity::G0) { draft.strength } else { String::new() };
                if let Some(number) = curve.name.strip_prefix('E').and_then(|n| n.parse::<u32>().ok()) {
                    changed_groups.push((number, patch_order, strength.clone()));
                }
                set(settings, i, &sels, patch_order, strength);
            }
        } else {
            let g = orders.get(draft.selected).copied().unwrap_or(draft.before);
            if matches!(curve.chain, Chain::Edges { .. })
                && (g != draft.before || draft.own.as_ref().map_or("", |v| v.strength.as_str()) != draft.strength)
            {
                let continuity = if g == draft.before { draft.own.and_then(|v| v.continuity) } else { chosen(g, *global) };
                set(settings, i, &sels, continuity, draft.strength);
            }
        }
    }
    if let (Some(groups), Some(splits)) = (groups, splits) {
        for (number, order, strength) in changed_groups {
            let group_picks: Vec<_> = picks
                .iter()
                .filter(|pick| matches!(pick, Sel::Edge { point, .. } if groups.iter().any(|(p, n)| *p == *point && *n == number)))
                .collect();
            set(settings, i, &group_picks, order, strength.clone());
            for split in splits.iter_mut().filter(|split| split.group == number) {
                split.g = order.unwrap_or(*global);
                split.strength = (!is_one(&strength) && split.g != Continuity::G0).then(|| solidcraft_engine::doc::Expr::from(strength.trim()));
            }
        }
    }
    if let Some(edge) = activated.or(focused)
        && d.patch_tag.as_ref().is_none_or(|tag| !crate::selection::same_item(tag, &edge))
    {
        d.patch_tag = Some(edge);
        host.request_repaint();
    }
    // The row under the pointer lights its curve's first pick in the view, as an item row does.
    if hovered.is_some() || d.list_hover.as_ref().is_some_and(|(j, _)| *j == i) {
        let hover = hovered.map(|x| (i, x));
        if d.list_hover != hover {
            host.request_repaint();
        }
        d.list_hover = hover;
    }
    // A curve's remove button takes all its picks out.
    for x in remove.unwrap_or_default() {
        d.remove_listed(s, i, 0, &x);
    }
    enter
}

/// What a curve's row says after its name: its body and how many edges, or its sketch and curves.
fn describe(s: &Session, chain: &Chain) -> String {
    match chain {
        Chain::Edges { body, points } if points.len() == 1 => tr!("ui.boundary_curve_edges_one", body = body, count = "1"),
        Chain::Edges { body, points } => tr!("ui.boundary_curve_edges_other", body = body, count = &points.len().to_string()),
        Chain::Sketch { sketch, ids } => {
            let name = s.doc.feature(*sketch).map(|f| f.name.clone()).unwrap_or_default();
            format!("{name} {}", ids.join(" "))
        }
    }
}

/// Independently bound per-curve edits, assembled before the shared list is rendered.
fn step_split_fraction(value: &str, delta: i64) -> Option<String> {
    let fraction = value.parse::<f64>().unwrap_or(0.5) + delta as f64 * 0.01;
    fraction.is_finite().then(|| format!("{:.3}", fraction.clamp(0.001, 0.999)))
}

struct PartDraft {
    id: String,
    number: String,
    split: bool,
    fraction: String,
    second_number: String,
    second_order: usize,
    second_strength: String,
    split_id: String,
    fraction_id: String,
    second_number_id: String,
    second_order_id: String,
    second_strength_id: String,
}

struct CurveDraft {
    id: String,
    key: String,
    delete_target: String,
    summary: String,
    continuity_id: String,
    continuity_label: String,
    strength_id: String,
    strength_label: String,
    warning: Option<String>,
    selected: usize,
    before: Continuity,
    own: Option<CurveSetting>,
    strength: String,
    group_numbers: Vec<PartDraft>,
    removed: bool,
    hovered: bool,
    focused: bool,
    activated: bool,
    order_picked: bool,
}

/// While a list of a network's curves is open, each curve's name as a tag at its middle in the
/// view, so a row (and a message that names a curve) can be told on the model. Tags follow the
/// camera through `proj`; the snap badges' look.
pub(crate) fn draw_tags(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let s = &app.session;
    let patch = matches!(&d.kind, Kind::Surface(Surf::Patch { .. }));
    let listed_open = d.listed.is_some_and(|i| lists_curves(&d.boundary_groups, s, &d.kind, &d.inputs, i));
    if !(listed_open || patch && d.patch_tag.is_some()) {
        return;
    }
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_small);
    for i in 0..d.inputs.len().min(2) {
        let picks = items(&d.inputs, i);
        let listed = if let Kind::Surface(Surf::Patch { groups, splits, .. }) = &d.kind {
            if i == 0 { patch_edges(&d.inputs, groups, splits) } else { Vec::new() }
        } else {
            curves(&d.boundary_groups, s, &d.inputs, i)
        };
        let is_active = |c: &Listed| {
            d.patch_tag.as_ref().is_some_and(|tag| c.picks.iter().filter_map(|k| picks.get(*k)).any(|pick| crate::selection::same_item(pick, tag)))
        };
        let mut tags = Vec::new();
        for c in listed {
            let active = is_active(&c);
            if !listed_open && !active {
                continue;
            }
            let sels: Vec<&Sel> = c.picks.iter().filter_map(|k| picks.get(*k)).collect();
            let Kind::Surface(Surf::Patch { splits, .. }) = &d.kind else {
                tags.push((c.name, active, middle(s, &sels)));
                continue;
            };
            if !sels.iter().any(|sel| matches!(sel, Sel::Edge { point, .. } if splits.iter().any(|split| split.edge.0 == *point))) {
                tags.push((c.name, active, middle(s, &sels)));
                continue;
            }
            let world = crate::open_meshing::session_world(s);
            for &sel in &sels {
                let split = match sel {
                    Sel::Edge { body, index, point, .. } => {
                        splits.iter().find(|split| split.edge.0 == *point).and_then(|split| Some((world.body(body)?.body.edge_curve(*index)?, split)))
                    }
                    _ => None,
                };
                if let Some((curve, split)) = split {
                    let [a, z] = curve.interval();
                    let at = a + (z - a) * split.fraction;
                    tags.push((c.name.clone(), active, curve.point((a + at) * 0.5)));
                    tags.push((format!("E{}", split.group), active, curve.point((at + z) * 0.5)));
                } else {
                    tags.push((c.name.clone(), active, middle(s, &[sel])));
                }
            }
        }
        // A split portion can share a number with another portion or a whole edge.
        // Prefer a visible active tag when a number has more than one candidate.
        let mut visible: Vec<_> = tags.into_iter().filter_map(|(name, active, point)| Some((name, active, proj.to_screen(point?)?))).collect();
        if patch {
            visible.sort_by_key(|(_, active, _)| !active);
            let mut drawn = std::collections::BTreeSet::new();
            visible.retain(|(name, _, _)| drawn.insert(name.clone()));
            visible.sort_by_key(|(_, active, _)| *active);
        }
        for (name, active, at) in visible {
            let face = if active { crate::ui_kit::type_face::bold(t.font_small) } else { font.clone() };
            let (ink, fill) = if active { (t.on_accent, t.accent) } else { (t.accent, t.glyph_bg) };
            let galley = painter.layout_no_wrap(name.clone(), face, ink);
            let rect = egui::Rect::from_center_size(at, galley.size() + egui::vec2(t.space_8, t.space_4));
            painter.rect_filled(rect, t.radius_sm, fill);
            painter.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
            crate::scenario::publish_rect(&format!("viewport:curve_tag:{name}"), rect);
        }
    }
}

/// The point halfway along a curve made of `picks`, on the lines the view draws (where its tag
/// goes): its pieces joined end to end, then the middle by length.
pub(crate) fn middle(s: &Session, picks: &[&Sel]) -> Option<Vec3> {
    let st = crate::open_meshing::session_world(s);
    let mut pieces: Vec<Vec<Vec3>> = Vec::with_capacity(picks.len());
    for x in picks {
        match x {
            Sel::Edge { body, index, .. } => pieces.push(st.body(body)?.mesh().edges.get(*index)?.clone()),
            Sel::SketchCurve { id, .. } => {
                let ss = st.sketch(crate::dialogs::picks_sketch_in(s, std::slice::from_ref(*x), None)?)?;
                match ss.sketch.curve_index(id) {
                    Some(ci) => {
                        let steps = 8;
                        let segs = ss.sketch.segs(ci);
                        let pts = segs.iter().flat_map(|g| (0..=steps).map(move |k| g.point_at(f64::from(k) / f64::from(steps))));
                        pieces.push(pts.map(|p| ss.plane.to_world(p)).collect());
                    }
                    None => pieces.push(ss.sketch.wire_index(id).and_then(|wi| ss.sketch.wires.get(wi))?.pts.clone()),
                }
            }
            _ => {}
        }
    }
    let line = joined(pieces);
    (!line.is_empty()).then(|| crate::selection::polyline_mid(&line))
}

/// Polylines that meet end to end as one, each turned as it runs on; one that meets none of the
/// others is left out.
pub(crate) fn joined(mut pieces: Vec<Vec<Vec3>>) -> Vec<Vec3> {
    if pieces.is_empty() {
        return Vec::new();
    }
    let mut line = pieces.remove(0);
    let near = |p: Vec3, q: Vec3| p.dist(q) <= 1e-6 * (1.0 + p.len());
    let ends = |p: &[Vec3]| p.first().copied().zip(p.last().copied());
    while let Some((a, z)) = ends(&line) {
        let Some(k) = pieces.iter().position(|p| ends(p).is_some_and(|(s, e)| near(s, z) || near(e, z) || near(s, a) || near(e, a))) else { break };
        let mut p = pieces.remove(k);
        let Some((s, e)) = ends(&p) else { continue };
        if near(s, z) {
            line.extend(p);
        } else if near(e, z) {
            p.reverse();
            line.extend(p);
        } else {
            if near(s, a) {
                p.reverse();
            }
            p.extend(line);
            line = p;
        }
    }
    line
}
