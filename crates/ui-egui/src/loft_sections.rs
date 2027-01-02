//! The sections of a Loft or Surface Loft as the dialog makes them from its picks, listed under
//! the picks so the grouping can be seen and changed without picking again (#34781).
//!
//! A Loft makes one section of profiles picked one after another in one sketch (#11720); a later
//! return to that sketch is a section of its own, so a loft can go there and back (#8221); a
//! sketch point and a flat body face are sections of their own. A Surface Loft makes a section of
//! each profile and of each chain of picked curves or edges, in the order of its first pick; the
//! profiles an edited one stores as one section (a whole sketch, #36436) stay one section. Both
//! dialogs build their sections from [`solid`] and [`surface`], the same grouping the list shows.
//!
//! With two or more sections the list shows one row a section, numbered in loft order, each with
//! Move Up, and Reverse Order under them. Moving a section moves its picks together, so its
//! profiles, curves or edges never part. A move that puts two sections of one sketch side by side
//! makes them one section, as picking them so would; the button says so beforehand. That is how
//! profiles picked in a mixed order (a ring of each sketch, then a disk of each) come together
//! without picking again. The connectors set on the canvas move with their sections, and an end's
//! continuity, leave and crown stay with its section while that section is still an end; a move
//! that joins sections leaves none of them, as they no longer have a section each.

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::{Chain, StoredSection, Surf};
use crate::tool_form::Field;
use solidcraft_engine::kernel::Continuity;
use solidcraft_engine::{Sel, Session};

/// The picks of each section of a Loft (indices into its Profiles picks), in loft order.
pub(crate) fn solid(picks: &[Sel]) -> Vec<Vec<usize>> {
    // (the sketch of a section of profiles, the section's picks)
    let mut out: Vec<(Option<u64>, Vec<usize>)> = Vec::new();
    for (i, x) in picks.iter().enumerate() {
        match x {
            Sel::Profile { sketch, .. } => match out.last_mut() {
                Some((Some(k), held)) if k == sketch => held.push(i),
                _ => out.push((Some(*sketch), vec![i])),
            },
            Sel::SketchPoint { id } if point_section(id).is_some() => out.push((None, vec![i])),
            Sel::Face { .. } => out.push((None, vec![i])),
            _ => {}
        }
    }
    out.into_iter().map(|(_, held)| held).collect()
}

/// A Loft's sketch point pick `"<sketch>:<point>"`: its sketch and point.
pub(crate) fn point_section(id: &str) -> Option<(u64, &str)> {
    id.split_once(':').and_then(|(sk, point)| Some((sk.parse::<u64>().ok()?, point)))
}

/// What a Surface Loft section is made of.
pub(crate) enum SurfaceSection<'a> {
    /// Profiles the edited feature stores as one section, all still picked one after another.
    Stored(&'a StoredSection),
    Profile {
        sketch: u64,
        index: usize,
    },
    Chain(Chain),
}

/// The sections of a Surface Loft, each with its picks (indices into its picks), in loft order:
/// each section of `stored` whose picks are there as they came back, then a section of each other
/// profile and of each chain of curves or edges, at its first pick.
pub(crate) fn surface<'a>(s: &Session, picks: &[Sel], stored: &'a [StoredSection]) -> Result<Vec<(SurfaceSection<'a>, Vec<usize>)>, String> {
    let lines: Vec<usize> = (0..picks.len()).filter(|&i| matches!(picks.get(i), Some(Sel::SketchCurve { .. } | Sel::Edge { .. }))).collect();
    let line_picks: Vec<Sel> = lines.iter().filter_map(|&i| picks.get(i).cloned()).collect();
    let mut chains: Vec<Option<(Chain, Vec<usize>)>> = crate::dialogs_surface::grouped(s, &line_picks)?
        .into_iter()
        .map(|(chain, held)| Some((chain, held.into_iter().filter_map(|k| lines.get(k).copied()).collect())))
        .collect();
    let mut stored: Vec<&StoredSection> = stored.iter().collect();
    let mut out = Vec::new();
    // The picks before this one are in a section already.
    let mut next = 0;
    for (i, x) in picks.iter().enumerate() {
        if i < next {
            continue;
        }
        if let Some(at) = stored.iter().position(|own| own.starts(picks.get(i..).unwrap_or_default())) {
            let own = stored.remove(at);
            next = i + own.picks.len();
            out.push((SurfaceSection::Stored(own), (i..next).collect()));
            continue;
        }
        match x {
            Sel::Profile { sketch, index } => out.push((SurfaceSection::Profile { sketch: *sketch, index: *index }, vec![i])),
            Sel::SketchCurve { .. } | Sel::Edge { .. } => {
                if let Some(Some((chain, held))) =
                    chains.iter_mut().find(|c| c.as_ref().is_some_and(|(_, held)| held.first() == Some(&i))).map(Option::take)
                {
                    out.push((SurfaceSection::Chain(chain), held));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// One section as the list shows it: its picks and what it is made of.
pub(crate) struct Listed {
    pub picks: Vec<usize>,
    pub what: String,
}

/// The sections of an open Loft or Surface Loft dialog, as the command will get them; none for
/// any other dialog, or while the picks make no sections (the command says why).
pub(crate) fn listed(s: &Session, kind: &Kind, picks: &[Sel]) -> Vec<Listed> {
    let sketch_name = |id: u64| s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    match kind {
        Kind::Loft { .. } => solid(picks)
            .into_iter()
            .map(|held| {
                let what = match held.first().and_then(|&i| picks.get(i)) {
                    Some(Sel::Profile { sketch, .. }) => {
                        let mut indices: Vec<_> = held.iter().filter_map(|&i| picks.get(i)).collect();
                        indices.dedup();
                        profiles(&sketch_name(*sketch), indices.len())
                    }
                    Some(Sel::SketchPoint { id }) => {
                        let sketch = point_section(id).map(|(sk, _)| sketch_name(sk)).unwrap_or_default();
                        tr!("ui.loft_section_point", sketch = &sketch)
                    }
                    Some(Sel::Face { body, .. }) => tr!("ui.loft_section_face", body = body),
                    _ => String::new(),
                };
                Listed { picks: held, what }
            })
            .collect(),
        Kind::Surface(Surf::Loft { stored, .. }) => surface(s, picks, stored)
            .unwrap_or_default()
            .into_iter()
            .map(|(section, held)| {
                let what = match &section {
                    SurfaceSection::Stored(own) => profiles(&sketch_name(own.sketch), own.picks.len()),
                    SurfaceSection::Profile { sketch, .. } => profiles(&sketch_name(*sketch), 1),
                    SurfaceSection::Chain(Chain::Sketch { sketch, ids }) => {
                        let (source, count) = (sketch_name(*sketch), ids.len().to_string());
                        if ids.len() == 1 {
                            tr!("ui.loft_section_curves_one", source = &source, count = &count)
                        } else {
                            tr!("ui.loft_section_curves_other", source = &source, count = &count)
                        }
                    }
                    SurfaceSection::Chain(Chain::Edges { body, points }) => {
                        let count = points.len().to_string();
                        if points.len() == 1 {
                            tr!("ui.loft_section_edges_one", source = body, count = &count)
                        } else {
                            tr!("ui.loft_section_edges_other", source = body, count = &count)
                        }
                    }
                };
                Listed { picks: held, what }
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `{source}: {count} profile(s)`, by the message for one or for more.
fn profiles(source: &str, count: usize) -> String {
    let n = count.to_string();
    if count == 1 {
        tr!("ui.loft_section_profiles_one", source = source, count = &n)
    } else {
        tr!("ui.loft_section_profiles_other", source = source, count = &n)
    }
}

/// The picks in the order of the sections `order` names (indices into `sections`): each
/// section's picks together, then any pick of no section, as it was.
pub(crate) fn arranged(picks: &[Sel], sections: &[Vec<usize>], order: &[usize]) -> Vec<Sel> {
    let mut out: Vec<Sel> = order.iter().filter_map(|&k| sections.get(k)).flatten().filter_map(|&i| picks.get(i).cloned()).collect();
    out.extend(picks.iter().enumerate().filter(|(i, _)| !sections.iter().any(|held| held.contains(i))).map(|(_, x)| x.clone()));
    out
}

/// The order that puts section `k` before the one above it (`k` > 0, of `n` sections).
fn moved_up(n: usize, k: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    if k > 0 && k < n {
        order.swap(k - 1, k);
    }
    order
}

/// Put the dialog's picks in the order `order` names, with the connectors and what is set for each
/// end carried along (or, when the order joins sections, dropped).
pub(crate) fn reorder(s: &Session, d: &mut Dialog, order: &[usize]) {
    let Some(input) = d.inputs.first_mut() else { return };
    let sections: Vec<Vec<usize>> = listed(s, &d.kind, &input.items).into_iter().map(|l| l.picks).collect();
    let next = arranged(&input.items, &sections, order);
    let joins = listed(s, &d.kind, &next).len() != sections.len();
    input.items = next;
    if let Kind::Loft { continuity, .. } | Kind::Surface(Surf::Loft { continuity, .. }) = &mut d.kind {
        *continuity = if joins { [Continuity::G0; 2] } else { crate::loft_handles::ends_reordered(*continuity, order, &Continuity::G0) };
    }
    if joins {
        crate::loft_handles::forget(&mut d.extra);
    } else {
        crate::loft_handles::reordered(&mut d.extra, order);
    }
    d.drag_undo.picked();
    d.error = None;
}

/// Whether putting the picks in `order` makes fewer sections (two of one sketch side by side).
fn joins(s: &Session, kind: &Kind, picks: &[Sel], sections: &[Vec<usize>], order: &[usize]) -> bool {
    listed(s, kind, &arranged(picks, sections, order)).len() != sections.len()
}

/// Whether the picks of a Surface Loft can close back onto the first section (#34056): three or
/// more sections, all of flat sketches, both ends at Position, nothing in the rail rows and the whole
/// loft kept (#36116).
fn can_close(s: &Session, d: &Dialog) -> bool {
    let Kind::Surface(Surf::Loft { continuity, keep_between: None, .. }) = &d.kind else { return false };
    let Some((sections, rails)) = d.inputs.split_first() else { return false };
    let picks = &sections.items;
    if picks.len() < 3 || *continuity != [Continuity::G0; 2] || rails.iter().any(|rail| !rail.items.is_empty()) {
        return false;
    }
    let world = crate::open_meshing::session_world(s);
    let flat = |x: &Sel| match x {
        Sel::Edge { .. } => false,
        Sel::SketchCurve { id, sketch } => {
            sketch.or(s.active_sketch).and_then(|k| world.sketch(k)).is_none_or(|made| made.sketch.wire_index(id).is_none())
        }
        _ => true,
    };
    picks.iter().all(flat) && listed(s, &d.kind, picks).len() >= 3
}

/// Surface Loft's Closed switch, under its other rows: shown while the picks can close, and while
/// it is on, so a saved one is always there to see and to turn off.
pub(crate) fn closed_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let can = can_close(&app.session, d);
    if let Kind::Surface(Surf::Loft { closed, .. }) = &mut d.kind
        && (can || *closed)
    {
        let row = Field::toggle("sl_closed", "ui.surface_loft_closed", closed).with_help(tr!("ui.surface_loft_closed_tip"));
        render(host, [Field::section("surface_loft_options", "Options", true, vec![row])]);
    }
}

/// The list of sections under the picks of a Loft or Surface Loft, while there are two or more.
pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let s = &app.session;
    let Some(input) = d.inputs.first() else { return };
    let listed = listed(s, &d.kind, &input.items);
    let n = listed.len();
    if n < 2 {
        return;
    }
    let sections: Vec<Vec<usize>> = listed.iter().map(|l| l.picks.clone()).collect();
    let joining: Vec<bool> = (0..n).map(|k| k > 0 && joins(s, &d.kind, &input.items, &sections, &moved_up(n, k))).collect();
    let labels: Vec<String> = listed.iter().enumerate().map(|(k, l)| format!("{}  {}", k + 1, l.what)).collect();
    let ids: Vec<String> = (0..n).map(|k| format!("loft_section_{}", k + 1)).collect();
    let targets: Vec<String> = (0..n).map(|k| format!("dialog:loft:section:{}:up", k + 1)).collect();
    let (up, joins_tip) = (tr!("ui.loft_section_move_up"), tr!("ui.loft_section_move_up_joins"));
    let (heading, reverse_label) = (tr!("ui.loft_sections"), tr!("ui.loft_sections_reverse"));
    let mut clicked = vec![false; n];
    let mut reverse = false;
    let mut children: Vec<Field> = Vec::with_capacity(n + 1);
    for (k, clicked) in clicked.iter_mut().enumerate() {
        let (Some(id), Some(label), Some(target)) = (ids.get(k), labels.get(k), targets.get(k)) else { continue };
        let mut row = Field::labeled_action(id, label, up, k > 0, clicked).target(target);
        if joining.get(k).copied().unwrap_or(false) {
            row = row.with_help(joins_tip);
        }
        children.push(row);
    }
    children.push(Field::action("loft_sections_reverse", reverse_label, true, &mut reverse).target("dialog:loft:sections:reverse"));
    render(host, [Field::section("loft_sections", heading, true, children)]);
    let order = if reverse { Some((0..n).rev().collect::<Vec<_>>()) } else { clicked.iter().position(|c| *c).map(|k| moved_up(n, k)) };
    if let Some(order) = order {
        reorder(s, d, &order);
        host.request_repaint();
    }
}
